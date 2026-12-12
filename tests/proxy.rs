//! The proxy, driven through real connections.

mod common;

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use common::{closed_address, eventually, get, raw_request, spawn_proxy, spawn_upstream, table};
use http::header::{self, HeaderMap, HeaderValue};
use http::{Request, Response, Version};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::client::legacy::Client;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto;
use krout::proxy::Proxy;
use krout::tunnel::{self, Link};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

fn proxy_for(text: &str, link: Arc<Link>) -> Arc<Proxy> {
    Proxy::new(table(text, None), link, "krout.test".to_string())
}

/// Accepts the agent's connections for `proxy`, as the daemon does, and
/// returns the tunnel address.
async fn serve_tunnel(proxy: &Arc<Proxy>, daemon_link: &Arc<Link>) -> SocketAddr {
    let tunnel_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tunnel_address = tunnel_listener.local_addr().unwrap();
    let proxy = proxy.clone();
    tokio::spawn(tunnel::serve(
        tunnel_listener,
        daemon_link.clone(),
        move |stream, client| {
            tokio::spawn(proxy.clone().serve_connection(stream, client));
        },
    ));
    tunnel_address
}

/// Runs an agent against the tunnel and returns the address of its HTTP relay.
async fn run_agent(tunnel_address: SocketAddr, daemon_link: &Arc<Link>) -> SocketAddr {
    let relay_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let relay = relay_listener.local_addr().unwrap();
    tokio::spawn(tunnel::connect(
        tunnel_address.to_string(),
        tunnel::AgentInfo {
            dns: "172.17.0.1:53".parse().unwrap(),
            http: relay,
        },
    ));
    let daemon: Arc<str> = tunnel_address.to_string().into();
    tokio::spawn(async move {
        loop {
            let (stream, peer) = relay_listener.accept().await.unwrap();
            tokio::spawn(tunnel::relay_http(stream, peer.ip(), daemon.clone()));
        }
    });
    eventually("the agent to connect", || async {
        daemon_link.is_connected()
    })
    .await;
    relay
}

/// Starts an agent connected to the proxy over a tunnel and returns the
/// address of its HTTP relay.
async fn connect_agent(proxy: &Arc<Proxy>, daemon_link: &Arc<Link>) -> SocketAddr {
    let tunnel_address = serve_tunnel(proxy, daemon_link).await;
    run_agent(tunnel_address, daemon_link).await
}

type TestBody = BoxBody<Bytes, Infallible>;

/// A body fed frame by frame through a channel.
fn channel_body() -> (
    tokio::sync::mpsc::Sender<hyper::body::Frame<Bytes>>,
    TestBody,
) {
    let (sender, receiver) = tokio::sync::mpsc::channel(8);
    let frames = futures_util::stream::unfold(receiver, |mut receiver| async move {
        let frame = receiver.recv().await?;
        Some((Ok::<_, Infallible>(frame), receiver))
    });
    (
        sender,
        BoxBody::new(http_body_util::StreamBody::new(frames)),
    )
}

/// Behaves like a bidirectional gRPC method: answers each request message
/// as it arrives and finishes with trailers.
async fn spawn_grpc_upstream() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let service = service_fn(|request: Request<Incoming>| async move {
                    assert_eq!(request.version(), Version::HTTP_2);
                    assert_eq!(request.headers()[header::TE], "trailers");
                    let (sender, body) = channel_body();
                    tokio::spawn(async move {
                        let mut messages = request.into_body();
                        let mut received = 0;
                        while let Some(Ok(frame)) = messages.frame().await {
                            let Ok(data) = frame.into_data() else {
                                continue;
                            };
                            // The end of the request can arrive as an empty frame.
                            if data.is_empty() {
                                continue;
                            }
                            received += data.len();
                            let reply = format!("echo:{}", String::from_utf8_lossy(&data));
                            let _ = sender.send(hyper::body::Frame::data(reply.into())).await;
                        }
                        let mut trailers = HeaderMap::new();
                        trailers.insert("grpc-status", HeaderValue::from_static("0"));
                        trailers.insert("x-received", HeaderValue::from(received));
                        let _ = sender.send(hyper::body::Frame::trailers(trailers)).await;
                    });
                    let mut response = Response::new(body);
                    response.headers_mut().insert(
                        header::CONTENT_TYPE,
                        HeaderValue::from_static("application/grpc"),
                    );
                    Ok::<_, Infallible>(response)
                });
                let _ = auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    address
}

/// Runs one bidirectional call through `proxy` and checks that messages
/// flow both ways before the request ends and that trailers arrive.
async fn bidirectional_call(proxy: SocketAddr, host: &str) {
    let client = Client::builder(TokioExecutor::new())
        .http2_only(true)
        .build_http::<TestBody>();
    let (sender, body) = channel_body();
    let request = Request::post(format!("http://{proxy}/pkg.Service/Method"))
        .header(header::HOST, host)
        .header(header::CONTENT_TYPE, "application/grpc")
        .header(header::TE, "trailers")
        .body(body)
        .unwrap();
    let response = client.request(request).await.unwrap();
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/grpc");
    let mut replies = response.into_body();

    for message in ["first", "second"] {
        sender
            .send(hyper::body::Frame::data(Bytes::from(message)))
            .await
            .unwrap();
        let reply = replies.frame().await.unwrap().unwrap().into_data().unwrap();
        assert_eq!(reply, format!("echo:{message}"));
    }
    drop(sender);
    let trailers = replies
        .frame()
        .await
        .unwrap()
        .unwrap()
        .into_trailers()
        .unwrap();
    assert_eq!(trailers["grpc-status"], "0");
    assert_eq!(trailers["x-received"], "11");
    assert!(replies.frame().await.is_none());
}

#[tokio::test]
async fn streams_grpc_both_ways_with_trailers() {
    let upstream = spawn_grpc_upstream().await;
    let text = format!(
        r#"
        [services.direct.endpoints]
        grpc = "h2c://{upstream}"

        [services.container.endpoints]
        grpc = "container+h2c://{upstream}"

        [routes.direct]
        host = "direct.test"
        service = "direct"

        [routes.container]
        host = "container.test"
        service = "container"
        "#
    );
    let daemon_link = Link::new();
    let proxy = Proxy::new(
        table(&text, None),
        daemon_link.clone(),
        "krout.test".to_string(),
    );
    let direct = spawn_proxy(proxy.clone()).await;
    let relay = connect_agent(&proxy, &daemon_link).await;

    bidirectional_call(direct, "direct.test").await;
    bidirectional_call(direct, "container.test").await;
    bidirectional_call(relay, "container.test").await;
}

#[tokio::test]
async fn routes_requests_and_switches_endpoints() {
    let a = spawn_upstream("a").await;
    let b = spawn_upstream("b").await;
    let closed = closed_address().await;
    let text = format!(
        r#"
        [services.api]
        default_endpoint = "a"
        [services.api.endpoints]
        a = "http://{a}"
        b = "http://{b}/base"
        closed = "http://{closed}"
        rewritten = {{ url = "http://{a}", preserve_host = false }}

        [routes.api]
        host = "api.test"
        service = "api"

        [routes.tenants]
        host = "*.api.test"
        service = "api"
        endpoint = "b"

        [routes.rewritten]
        host = "rewritten.test"
        service = "api"
        endpoint = "rewritten"

        [routes.closed]
        host = "closed.test"
        service = "api"
        endpoint = "closed"

        [routes.broken]
        host = "broken.test"
        service = "missing"
        "#
    );
    let proxy = Proxy::new(table(&text, None), Link::new(), "krout.test".to_string());
    let address = spawn_proxy(proxy.clone()).await;

    assert_eq!(
        get(address, "api.test", "/x").await,
        (200, "a /x host=api.test for=127.0.0.1".to_string())
    );
    assert_eq!(
        get(address, "acme.api.test", "/x").await,
        (
            200,
            "b /base/x host=acme.api.test for=127.0.0.1".to_string()
        )
    );
    let (status, body) = get(address, "rewritten.test", "/").await;
    assert_eq!((status, body), (200, format!("a / host={a} for=127.0.0.1")));

    assert_eq!(get(address, "unknown.test", "/").await.0, 404);
    assert_eq!(get(address, "closed.test", "/").await.0, 502);
    let (status, body) = get(address, "broken.test", "/").await;
    assert_eq!(status, 503);
    assert!(body.contains("is not defined"), "{body}");

    let (status, body) = get(address, "krout.test", "/").await;
    assert_eq!(status, 200);
    assert!(body.contains("\"agent_connected\": false"), "{body}");

    proxy.set_table(table(&text, Some(("default/api", "b"))));
    assert_eq!(
        get(address, "api.test", "/x").await,
        (200, "b /base/x host=api.test for=127.0.0.1".to_string())
    );
}

#[tokio::test]
async fn relays_container_traffic_through_the_agent() {
    let upstream = spawn_upstream("container").await;
    let text = format!(
        r#"
        [services.web.endpoints]
        container = "container://{upstream}"

        [routes.web]
        host = "web.test"
        service = "web"
        "#
    );
    let daemon_link = Link::new();
    let proxy = Proxy::new(
        table(&text, None),
        daemon_link.clone(),
        "krout.test".to_string(),
    );
    let direct = spawn_proxy(proxy.clone()).await;

    let (status, body) = get(direct, "web.test", "/").await;
    assert_eq!(status, 502);
    assert!(body.contains("agent is not connected"), "{body}");

    let relay = connect_agent(&proxy, &daemon_link).await;
    assert_eq!(
        daemon_link.agent(),
        Some(tunnel::AgentInfo {
            dns: "172.17.0.1:53".parse().unwrap(),
            http: relay,
        })
    );

    // Both directions cross the tunnel: the relayed client connection
    // and the connection the agent opens to the container endpoint.
    assert_eq!(
        get(relay, "web.test", "/x").await,
        (200, "container /x host=web.test for=127.0.0.1".to_string())
    );
    assert_eq!(get(direct, "web.test", "/y").await.0, 200);
}

#[tokio::test]
async fn reports_why_the_agent_could_not_reach_a_container() {
    let closed = closed_address().await;
    let text = format!(
        r#"
        [services.web.endpoints]
        container = "container://{closed}"

        [routes.web]
        host = "web.test"
        service = "web"
        "#
    );
    let daemon_link = Link::new();
    let proxy = proxy_for(&text, daemon_link.clone());
    let direct = spawn_proxy(proxy.clone()).await;
    connect_agent(&proxy, &daemon_link).await;

    let (status, body) = get(direct, "web.test", "/").await;
    assert_eq!(status, 502);
    assert!(
        body.contains(&format!("agent could not connect to {closed}: ")),
        "{body}"
    );
}

#[tokio::test]
async fn fails_requests_while_the_agent_is_gone_and_recovers() {
    let upstream = spawn_upstream("container").await;
    let text = format!(
        r#"
        [services.web.endpoints]
        container = "container://{upstream}"

        [routes.web]
        host = "web.test"
        service = "web"
        "#
    );
    let daemon_link = Link::new();
    let proxy = proxy_for(&text, daemon_link.clone());
    let direct = spawn_proxy(proxy.clone()).await;
    let tunnel_address = serve_tunnel(&proxy, &daemon_link).await;

    // An agent that is asked for a connection and leaves without answering.
    let mut agent = TcpStream::connect(tunnel_address).await.unwrap();
    agent
        .write_all(b"CONTROL 172.17.0.1:53 172.17.0.1:80\n")
        .await
        .unwrap();
    eventually("the agent to connect", || async {
        daemon_link.is_connected()
    })
    .await;
    let request = tokio::spawn(async move { get(direct, "web.test", "/").await });
    let mut messages = BufReader::new(&mut agent).lines();
    loop {
        let message = messages.next_line().await.unwrap().unwrap();
        if message != "PING" {
            assert!(message.ends_with(&format!(" {upstream}")), "{message}");
            assert!(message.starts_with("DIAL "), "{message}");
            break;
        }
    }
    drop(agent);

    let (status, body) = timeout(Duration::from_secs(2), request)
        .await
        .expect("a request that was waiting for the agent")
        .unwrap();
    assert_eq!(status, 502);
    assert!(body.contains("agent disconnected"), "{body}");

    eventually("the agent to be forgotten", || async {
        !daemon_link.is_connected()
    })
    .await;
    let (status, body) = get(direct, "web.test", "/").await;
    assert_eq!(status, 502);
    assert!(body.contains("agent is not connected"), "{body}");

    run_agent(tunnel_address, &daemon_link).await;
    assert_eq!(get(direct, "web.test", "/").await.0, 200);
}

/// An HTTP server that answers every request with `size` bytes.
async fn spawn_large_upstream(size: usize) -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let body = Bytes::from(vec![b'x'; size]);
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let body = body.clone();
            tokio::spawn(async move {
                let service = service_fn(move |_: Request<Incoming>| {
                    let body = body.clone();
                    async move { Ok::<_, Infallible>(Response::new(Full::new(body))) }
                });
                let _ = auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    address
}

#[tokio::test]
async fn a_client_that_stops_reading_does_not_hold_up_others() {
    let large = spawn_large_upstream(64 << 20).await;
    let small = spawn_upstream("small").await;
    let text = format!(
        r#"
        [services.large.endpoints]
        container = "container://{large}"

        [services.small.endpoints]
        container = "container://{small}"

        [routes.large]
        host = "large.test"
        service = "large"

        [routes.small]
        host = "small.test"
        service = "small"
        "#
    );
    let daemon_link = Link::new();
    let proxy = proxy_for(&text, daemon_link.clone());
    let relay = connect_agent(&proxy, &daemon_link).await;

    let mut stalled = TcpStream::connect(relay).await.unwrap();
    stalled
        .write_all(b"GET / HTTP/1.1\r\nHost: large.test\r\n\r\n")
        .await
        .unwrap();
    let mut start = [0; 12];
    stalled.read_exact(&mut start).await.unwrap();
    assert_eq!(&start, b"HTTP/1.1 200");
    // Long enough for the unread response to back up through every buffer.
    tokio::time::sleep(Duration::from_millis(500)).await;

    let answer = timeout(Duration::from_secs(5), get(relay, "small.test", "/"))
        .await
        .expect("a request made while another client is not reading");
    assert_eq!(answer.0, 200);
}

/// An HTTP server that answers with the request headers it received, one
/// `name: value` per line.
async fn spawn_header_echo() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let service = service_fn(|request: Request<Incoming>| async move {
                    let mut lines: Vec<String> = request
                        .headers()
                        .iter()
                        .map(|(name, value)| format!("{name}: {}", value.to_str().unwrap()))
                        .collect();
                    lines.sort();
                    Ok::<_, Infallible>(Response::new(Full::new(Bytes::from(lines.join("\n")))))
                });
                let _ = auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    address
}

#[tokio::test]
async fn drops_connection_headers_and_records_the_client() {
    let upstream = spawn_header_echo().await;
    let text = format!(
        r#"
        [services.echo.endpoints]
        only = "http://{upstream}"

        [routes.echo]
        host = "headers.test"
        service = "echo"
        "#
    );
    let address = spawn_proxy(proxy_for(&text, Link::new())).await;

    let request = "GET / HTTP/1.1\r\n\
                   Host: headers.test\r\n\
                   Connection: close, X-Private\r\n\
                   X-Private: secret\r\n\
                   Keep-Alive: timeout=5\r\n\
                   Proxy-Authorization: Basic abc\r\n\
                   X-Forwarded-For: 9.9.9.9\r\n\
                   Accept: */*\r\n\
                   \r\n";
    let response = raw_request(address, request).await;
    let received = response.split_once("\r\n\r\n").unwrap().1;

    assert_eq!(
        received.lines().collect::<Vec<_>>(),
        [
            "accept: */*",
            "host: headers.test",
            "x-forwarded-for: 9.9.9.9, 127.0.0.1",
            "x-forwarded-host: headers.test",
            "x-forwarded-proto: http",
        ]
    );
}

/// A server that accepts an upgrade to the made-up `echo` protocol and then
/// sends back whatever it receives.
async fn spawn_upgrade_echo() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut stream, _) = listener.accept().await.unwrap();
            tokio::spawn(async move {
                let request = read_head(&mut stream).await.to_ascii_lowercase();
                assert!(request.contains("upgrade: echo"), "{request}");
                assert!(request.contains("connection: upgrade"), "{request}");
                stream
                    .write_all(
                        b"HTTP/1.1 101 Switching Protocols\r\nConnection: Upgrade\r\nUpgrade: echo\r\n\r\n",
                    )
                    .await
                    .unwrap();
                let (mut reader, mut writer) = stream.split();
                let _ = tokio::io::copy(&mut reader, &mut writer).await;
            });
        }
    });
    address
}

/// Reads up to and including the blank line that ends a message head.
async fn read_head(stream: &mut TcpStream) -> String {
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    String::from_utf8(head).unwrap()
}

#[tokio::test]
async fn passes_protocol_upgrades_through() {
    let upstream = spawn_upgrade_echo().await;
    let text = format!(
        r#"
        [services.socket.endpoints]
        only = "http://{upstream}"

        [routes.socket]
        host = "upgrade.test"
        service = "socket"
        "#
    );
    let address = spawn_proxy(proxy_for(&text, Link::new())).await;

    let mut stream = TcpStream::connect(address).await.unwrap();
    stream
        .write_all(
            b"GET /socket HTTP/1.1\r\nHost: upgrade.test\r\nConnection: Upgrade\r\nUpgrade: echo\r\n\r\n",
        )
        .await
        .unwrap();
    let response = read_head(&mut stream).await;
    assert!(response.starts_with("HTTP/1.1 101"), "{response}");
    assert!(
        response.to_ascii_lowercase().contains("upgrade: echo"),
        "{response}"
    );

    for message in ["first message", "second"] {
        stream.write_all(message.as_bytes()).await.unwrap();
        let mut echoed = vec![0u8; message.len()];
        stream.read_exact(&mut echoed).await.unwrap();
        assert_eq!(echoed, message.as_bytes());
    }
}
