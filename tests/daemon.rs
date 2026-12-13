//! A running `krout daemon`, started from the binary on ports the system picks.

mod common;

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use common::dns::{self, Reply};
use common::{Daemon, Sandbox, eventually, get, spawn_upstream, wait_for_daemon_file};
use krout::tunnel::{self, AgentInfo};
use serde_json::json;
use tokio::net::{TcpListener, UdpSocket};
use tokio::time::timeout;

async fn body(address: SocketAddr, host: &str) -> String {
    get(address, host, "/").await.1
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_routes_and_follows_changes_made_by_the_command_line() {
    let krout = Sandbox::new();
    let a = spawn_upstream("a").await;
    let b = spawn_upstream("b").await;
    krout.ok(&[
        "service",
        "add",
        "api",
        "-e",
        &format!("a=http://{a}"),
        "-e",
        &format!("b=http://{b}"),
    ]);
    krout.ok(&["route", "add", "api.test", "-s", "api"]);
    krout.ok(&[
        "service",
        "add",
        "api",
        "-n",
        "shop",
        "-e",
        &format!("a=http://{a}"),
    ]);
    krout.ok(&["route", "add", "shop.test", "-s", "api", "-n", "shop"]);

    let daemon = Daemon::start(&krout);
    assert_eq!(
        get(daemon.http, "api.test", "/x").await,
        (200, "a /x host=api.test for=127.0.0.1".to_string())
    );
    assert_eq!(get(daemon.http, "other.test", "/").await.0, 404);

    krout.ok(&["service", "use", "api", "b"]);
    eventually("the switch to b", || async {
        body(daemon.http, "api.test").await.starts_with("b ")
    })
    .await;

    krout.ok(&["service", "reset", "api"]);
    eventually("the switch back to a", || async {
        body(daemon.http, "api.test").await.starts_with("a ")
    })
    .await;

    krout.ok(&["route", "add", "*.api.test", "-s", "api", "-e", "b"]);
    eventually("the new route", || async {
        body(daemon.http, "tenant.api.test").await.starts_with("b ")
    })
    .await;

    krout.ok(&["route", "rm", "api-test"]);
    eventually("the removed route", || async {
        get(daemon.http, "api.test", "/").await.0 == 404
    })
    .await;

    krout.ok(&["endpoint", "rm", "api", "b"]);
    eventually("the route pinned to the removed endpoint", || async {
        get(daemon.http, "tenant.api.test", "/").await.0 == 404
    })
    .await;

    assert!(body(daemon.http, "shop.test").await.starts_with("a "));
    krout.ok(&["namespace", "rm", "shop"]);
    eventually("the route of the removed namespace", || async {
        get(daemon.http, "shop.test", "/").await.0 == 404
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn keeps_serving_a_namespace_whose_file_breaks() {
    let krout = Sandbox::new();
    let a = spawn_upstream("a").await;
    let b = spawn_upstream("b").await;
    let namespace = |upstream: SocketAddr| {
        format!(
            "[services.api.endpoints]\nonly = \"http://{upstream}\"\n\n\
             [routes.api]\nhost = \"api.test\"\nservice = \"api\"\n"
        )
    };
    krout.write_namespace("default", &namespace(a));
    let daemon = Daemon::start(&krout);
    assert!(body(daemon.http, "api.test").await.starts_with("a "));

    krout.write_namespace("default", "[services.api.endpoints\n");
    krout.write_namespace(
        "other",
        "[services.x.endpoints]\nonly = \"http://localhost:1\"\n",
    );
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        body(daemon.http, "api.test").await.starts_with("a "),
        "the last good version is still served"
    );

    krout.write_namespace("default", &namespace(b));
    eventually("the repaired file", || async {
        body(daemon.http, "api.test").await.starts_with("b ")
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn answers_dns_for_the_test_domain() {
    let krout = Sandbox::new();
    let daemon = Daemon::start(&krout);
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let ask = |name: &'static str, record_type: u16| {
        let socket = &socket;
        async move {
            socket
                .send_to(&dns::query(1, name, record_type), daemon.dns)
                .await
                .unwrap();
            let mut buffer = vec![0u8; 512];
            let length = timeout(Duration::from_secs(5), socket.recv(&mut buffer))
                .await
                .unwrap()
                .unwrap();
            Reply::parse(&buffer[..length])
        }
    };

    let reply = ask("anything.at.all.test", dns::A).await;
    assert_eq!(reply.answers, 1);
    assert_eq!(reply.last_data(4), [127, 0, 0, 1]);

    assert_eq!(ask("api.test", dns::AAAA).await.answers, 0);
    assert_eq!(ask("example.com", dns::A).await.rcode, dns::REFUSED);
}

#[tokio::test(flavor = "multi_thread")]
async fn describes_itself_through_status() {
    let krout = Sandbox::new();
    assert_eq!(
        krout.json(&["status", "--json"])["daemon"],
        json!({ "state": "stopped" })
    );

    let daemon = Daemon::start(&krout);
    let status = krout.json(&["status", "--json"]);
    assert_eq!(
        status["daemon"],
        json!({
            "state": "running",
            "pid": daemon.pid(),
            "http": [daemon.http.to_string()],
            "dns": daemon.dns.to_string(),
            "tunnel": daemon.tunnel.to_string(),
            "tld": "test",
        })
    );
    assert_eq!(
        status["agent"],
        json!({ "connected": false, "dns": null, "http": null })
    );
    let text = krout.ok(&["status"]);
    assert!(
        text.contains(&format!("running (pid {})", daemon.pid())),
        "{text}"
    );
    assert!(text.contains("agent    not connected"), "{text}");

    let live = get(daemon.http, "krout.test", "/").await.1;
    let live: serde_json::Value = serde_json::from_str(&live).unwrap();
    assert_eq!(live["version"], krout::VERSION);

    drop(daemon);
    assert_eq!(
        krout.json(&["status", "--json"])["daemon"],
        json!({ "state": "unresponsive" }),
        "a daemon that was killed leaves its file behind"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn serves_containers_through_a_connected_agent() {
    let krout = Sandbox::new();
    let upstream = spawn_upstream("container").await;
    krout.ok(&[
        "service",
        "add",
        "web",
        "-e",
        &format!("c=container://{upstream}"),
    ]);
    krout.ok(&["route", "add", "web.test", "-s", "web"]);
    let daemon = Daemon::start(&krout);

    let (status, error) = get(daemon.http, "web.test", "/").await;
    assert_eq!(status, 502);
    assert!(error.contains("agent is not connected"), "{error}");

    // The agent's two jobs, run here instead of in a container: keeping a
    // control connection open, and relaying client connections to the daemon.
    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = relay_listener.local_addr().unwrap();
    let agent = AgentInfo {
        dns: "172.17.0.1:53".parse().unwrap(),
        http: relay,
    };
    tokio::spawn(tunnel::connect(daemon.tunnel.to_string(), agent));
    let tunnel_address: Arc<str> = daemon.tunnel.to_string().into();
    tokio::spawn(async move {
        loop {
            let (stream, peer) = relay_listener.accept().await.unwrap();
            tokio::spawn(tunnel::relay_http(
                stream,
                peer.ip(),
                tunnel_address.clone(),
            ));
        }
    });

    eventually("the agent to be reported", || async {
        krout.json(&["status", "--json"])["agent"]
            == json!({ "connected": true, "dns": "172.17.0.1:53", "http": relay.to_string() })
    })
    .await;
    assert!(
        krout
            .ok(&["status"])
            .contains("agent    connected, dns 172.17.0.1:53")
    );

    assert_eq!(
        get(daemon.http, "web.test", "/x").await,
        (200, "container /x host=web.test for=127.0.0.1".to_string()),
        "the daemon reaches the endpoint through the agent"
    );
    assert_eq!(
        get(relay, "web.test", "/y").await,
        (200, "container /y host=web.test for=127.0.0.1".to_string()),
        "a client of the agent reaches the daemon's routes"
    );
}

/// Stops a daemon started with `krout daemon start` even when a test fails.
struct Background<'a>(&'a Sandbox);

impl Drop for Background<'_> {
    fn drop(&mut self) {
        let _ = self.0.run(&["daemon", "stop"]);
    }
}

const SYSTEM_PORTS: [&str; 6] = [
    "--http",
    "127.0.0.1:0",
    "--dns",
    "127.0.0.1:0",
    "--tunnel",
    "127.0.0.1:0",
];

fn daemon_log(sandbox: &Sandbox) -> String {
    std::fs::read_to_string(sandbox.paths().daemon_log()).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn starts_and_stops_in_the_background() {
    let krout = Sandbox::new();
    let upstream = spawn_upstream("a").await;
    krout.ok(&[
        "service",
        "add",
        "api",
        "-e",
        &format!("a=http://{upstream}"),
    ]);
    krout.ok(&["route", "add", "api.test", "-s", "api"]);

    let mut start = vec!["daemon", "start"];
    start.extend(SYSTEM_PORTS);
    let started = krout.ok(&start);
    let _stop = Background(&krout);
    assert!(started.contains("started the daemon (pid "), "{started}");

    let http: SocketAddr = wait_for_daemon_file(&krout)["http"][0]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!(body(http, "api.test").await.starts_with("a "));
    assert_eq!(
        krout.json(&["status", "--json"])["daemon"]["state"],
        "running"
    );
    assert!(krout.fail(&start).contains("already running"));

    let stopped = krout.ok(&["daemon", "stop"]);
    assert!(stopped.contains("stopped the daemon"), "{stopped}");
    assert_eq!(
        krout.json(&["status", "--json"])["daemon"],
        json!({ "state": "stopped" })
    );
    assert!(krout.paths().daemon_log().exists());
    assert!(
        !daemon_log(&krout).contains("krout::access"),
        "requests are not logged unless asked for"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn logs_requests_when_asked() {
    let krout = Sandbox::new();
    let upstream = spawn_upstream("a").await;
    krout.ok(&[
        "service",
        "add",
        "api",
        "-e",
        &format!("a=http://{upstream}"),
    ]);
    krout.ok(&["route", "add", "api.test", "-s", "api"]);

    let mut start = vec!["daemon", "start", "--access-log"];
    start.extend(SYSTEM_PORTS);
    krout.ok(&start);
    let _stop = Background(&krout);

    let http: SocketAddr = wait_for_daemon_file(&krout)["http"][0]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(get(http, "api.test", "/x").await.0, 200);
    assert_eq!(get(http, "other.test", "/").await.0, 404);
    krout.ok(&["status"]);

    let log = daemon_log(&krout);
    let requests: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("krout::access"))
        .collect();
    assert_eq!(requests.len(), 2, "status probes are left out: {log}");
    assert!(requests[0].contains("path=\"/x\""), "{log}");
    assert!(requests[0].contains("status=200"), "{log}");
    assert!(requests[1].contains("status=404"), "{log}");
}

#[tokio::test(flavor = "multi_thread")]
async fn explains_why_a_background_start_failed() {
    let krout = Sandbox::new();
    let taken = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = taken.local_addr().unwrap().to_string();

    let error = krout.fail(&[
        "daemon",
        "start",
        "--http",
        &address,
        "--dns",
        "127.0.0.1:0",
        "--tunnel",
        "127.0.0.1:0",
    ]);
    let _stop = Background(&krout);
    assert!(error.contains("exited at startup"), "{error}");
    assert!(
        error.contains(&format!("binding the http proxy on {address}")),
        "{error}"
    );
    assert_eq!(
        krout.json(&["status", "--json"])["daemon"]["state"],
        "stopped"
    );
}
