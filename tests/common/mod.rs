//! Helpers shared by the integration tests. Each test file is its own crate,
//! so any one of them uses only part of this.
#![allow(dead_code)]

use std::convert::Infallible;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::{Request, Response};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto;
use krout::config::{Config, ServiceState, parse_namespace};
use krout::paths::Paths;
use krout::proxy::Proxy;
use krout::router::RouteTable;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A private pair of config and state directories for the `krout` binary.
pub struct Sandbox {
    directory: tempfile::TempDir,
}

impl Sandbox {
    pub fn new() -> Sandbox {
        Sandbox {
            directory: tempfile::tempdir().unwrap(),
        }
    }

    pub fn paths(&self) -> Paths {
        Paths {
            config_dir: self.directory.path().join("config"),
            state_dir: self.directory.path().join("state"),
        }
    }

    pub fn namespace_file(&self, namespace: &str) -> PathBuf {
        self.paths().namespace_file(namespace)
    }

    pub fn write_namespace(&self, namespace: &str, text: &str) {
        let path = self.namespace_file(namespace);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub fn read_namespace(&self, namespace: &str) -> String {
        std::fs::read_to_string(self.namespace_file(namespace)).unwrap()
    }

    pub fn command(&self, arguments: &[&str]) -> Command {
        let paths = self.paths();
        let mut command = Command::new(env!("CARGO_BIN_EXE_krout"));
        command
            .args(arguments)
            .env("KROUT_CONFIG_DIR", paths.config_dir)
            .env("KROUT_STATE_DIR", paths.state_dir)
            .env_remove("KROUT_LOG")
            .env_remove("KROUT_ACCESS_LOG")
            .stdin(Stdio::null());
        command
    }

    pub fn run(&self, arguments: &[&str]) -> Output {
        self.command(arguments).output().unwrap()
    }

    /// Runs a command that must succeed and returns what it printed.
    pub fn ok(&self, arguments: &[&str]) -> String {
        let output = self.run(arguments);
        assert!(
            output.status.success(),
            "`krout {}` failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    /// Runs a command that must fail and returns its error output.
    pub fn fail(&self, arguments: &[&str]) -> String {
        let output = self.run(arguments);
        assert!(
            !output.status.success(),
            "`krout {}` was expected to fail but printed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stdout)
        );
        String::from_utf8(output.stderr).unwrap()
    }

    pub fn json(&self, arguments: &[&str]) -> serde_json::Value {
        serde_json::from_str(&self.ok(arguments)).unwrap()
    }
}

/// A `krout daemon run` process on ports picked by the system. It is killed
/// when dropped.
pub struct Daemon {
    child: Child,
    pub http: SocketAddr,
    pub dns: SocketAddr,
    pub tunnel: SocketAddr,
}

impl Daemon {
    pub fn start(sandbox: &Sandbox) -> Daemon {
        // Kept out of the directories the daemon watches.
        let log = sandbox.directory.path().join("daemon.stderr");
        let mut child = sandbox
            .command(&[
                "daemon",
                "run",
                "--http",
                "127.0.0.1:0",
                "--dns",
                "127.0.0.1:0",
                "--tunnel",
                "127.0.0.1:0",
            ])
            .stdout(Stdio::null())
            .stderr(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap();
        let file = sandbox.paths().daemon_file();
        let deadline = Instant::now() + Duration::from_secs(10);
        let description = loop {
            if let Some(description) = read_daemon_file(&file) {
                break description;
            }
            // Says why straight away, rather than waiting for a daemon that
            // is already gone.
            let exited = child.try_wait().unwrap();
            if exited.is_some() || Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                let outcome = match exited {
                    Some(status) => format!("exited at startup ({status})"),
                    None => "did not start".to_string(),
                };
                let log = std::fs::read_to_string(&log).unwrap_or_default();
                panic!("the daemon {outcome}; it printed:\n{log}");
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let address = |value: &serde_json::Value| value.as_str().unwrap().parse().unwrap();
        Daemon {
            child,
            http: address(&description["http"][0]),
            dns: address(&description["dns"]),
            tunnel: address(&description["tunnel"]),
        }
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn read_daemon_file(file: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(file).ok()?;
    serde_json::from_str(&text).ok()
}

/// Waits for a daemon to announce the addresses it is serving on.
pub fn wait_for_daemon_file(sandbox: &Sandbox) -> serde_json::Value {
    let file = sandbox.paths().daemon_file();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(description) = read_daemon_file(&file) {
            return description;
        }
        assert!(Instant::now() < deadline, "the daemon did not start");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Polls until `check` passes, for behaviour that follows a file change.
pub async fn eventually<F, Fut>(description: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if check().await {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {description}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// An HTTP server that answers every request with
/// `<label> <path> host=<host> for=<x-forwarded-for>`.
pub async fn spawn_upstream(label: &'static str) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let service = service_fn(move |request: Request<Incoming>| async move {
                    let header = |name: &str| {
                        request
                            .headers()
                            .get(name)
                            .and_then(|value| value.to_str().ok())
                            .unwrap_or("-")
                            .to_string()
                    };
                    let body = format!(
                        "{label} {} host={} for={}",
                        request.uri().path(),
                        header("host"),
                        header("x-forwarded-for"),
                    );
                    Ok::<_, Infallible>(Response::new(Full::new(Bytes::from(body))))
                });
                let _ = auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    address
}

/// An address nothing is listening on.
pub async fn closed_address() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    listener.local_addr().unwrap()
}

/// Sends one raw HTTP/1.1 request and returns the whole response.
pub async fn raw_request(address: SocketAddr, request: &str) -> String {
    let mut stream = TcpStream::connect(address).await.unwrap();
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    response
}

/// A GET request for `host`, returning the status and body.
pub async fn get(address: SocketAddr, host: &str, path: &str) -> (u16, String) {
    let request = format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n");
    let response = raw_request(address, &request).await;
    let status = response[9..12].parse().unwrap();
    let body = response.split_once("\r\n\r\n").unwrap().1.to_string();
    (status, body)
}

/// Builds a route table from one namespace file, optionally with a service
/// switched to another endpoint.
pub fn table(text: &str, switched: Option<(&str, &str)>) -> RouteTable {
    let mut config = Config::default();
    config
        .namespaces
        .insert("default".to_string(), parse_namespace(text).unwrap());
    if let Some((service, endpoint)) = switched {
        config.state.services.insert(
            service.to_string(),
            ServiceState {
                endpoint: endpoint.to_string(),
            },
        );
    }
    RouteTable::build(&config)
}

/// Serves `proxy` on a local port.
pub async fn spawn_proxy(proxy: Arc<Proxy>) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, peer) = listener.accept().await.unwrap();
            tokio::spawn(proxy.clone().serve_connection(stream, peer.ip()));
        }
    });
    address
}

pub mod dns {
    //! Building queries and reading replies, independent of the server.

    pub const A: u16 = 1;
    pub const MX: u16 = 15;
    pub const AAAA: u16 = 28;
    pub const HTTPS: u16 = 65;

    pub const NOERROR: u16 = 0;
    pub const FORMERR: u16 = 1;
    pub const SERVFAIL: u16 = 2;
    pub const REFUSED: u16 = 5;

    pub fn query(id: u16, name: &str, qtype: u16) -> Vec<u8> {
        let mut packet = Vec::new();
        packet.extend_from_slice(&id.to_be_bytes());
        // A standard query with recursion desired, and one question.
        packet.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
        for label in name.split('.') {
            packet.push(label.len() as u8);
            packet.extend_from_slice(label.as_bytes());
        }
        packet.push(0);
        packet.extend_from_slice(&qtype.to_be_bytes());
        packet.extend_from_slice(&1u16.to_be_bytes());
        packet
    }

    pub struct Reply {
        pub id: u16,
        pub authoritative: bool,
        pub rcode: u16,
        pub answers: u16,
        pub bytes: Vec<u8>,
    }

    impl Reply {
        pub fn parse(bytes: &[u8]) -> Reply {
            let word = |offset: usize| u16::from_be_bytes([bytes[offset], bytes[offset + 1]]);
            let flags = word(2);
            assert!(flags & 0x8000 != 0, "not a response");
            Reply {
                id: word(0),
                authoritative: flags & 0x0400 != 0,
                rcode: flags & 0xF,
                answers: word(6),
                bytes: bytes.to_vec(),
            }
        }

        /// The data of the last record, which is the address in an A or AAAA answer.
        pub fn last_data(&self, length: usize) -> &[u8] {
            &self.bytes[self.bytes.len() - length..]
        }
    }
}
