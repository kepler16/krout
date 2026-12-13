//! The DNS server, queried over real sockets.

mod common;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use common::dns::{self, Reply};
use krout::dns::{DnsServer, Responder, parse_upstream, resolv_conf_upstreams};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;

const LOCAL_ANSWER: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 1);
const UPSTREAM_ANSWER: Ipv4Addr = Ipv4Addr::new(10, 9, 8, 7);

fn responder(tld: &str, answer: Ipv4Addr, upstreams: Vec<SocketAddr>) -> Responder {
    Responder {
        tlds: vec![tld.to_string()],
        v4: Some(answer),
        v6: None,
        upstreams,
    }
}

async fn serve(responder: Responder) -> SocketAddr {
    let server = DnsServer::bind("127.0.0.1:0".parse().unwrap(), responder)
        .await
        .unwrap();
    let address = server.local_addr();
    tokio::spawn(server.run());
    address
}

/// A server for `.test` with no upstream.
async fn serve_test() -> SocketAddr {
    serve(responder("test", LOCAL_ANSWER, Vec::new())).await
}

/// Stands in for a real resolver: it answers every `.com` name.
async fn serve_upstream() -> SocketAddr {
    serve(responder("com", UPSTREAM_ANSWER, Vec::new())).await
}

async fn ask_udp(server: SocketAddr, packet: &[u8]) -> Option<Reply> {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket.send_to(packet, server).await.unwrap();
    let mut buffer = vec![0u8; 4096];
    let received = timeout(Duration::from_secs(5), socket.recv(&mut buffer)).await;
    match received {
        Ok(length) => Some(Reply::parse(&buffer[..length.unwrap()])),
        Err(_) => None,
    }
}

/// Like `ask_udp`, for packets the server is expected to ignore.
async fn is_ignored(server: SocketAddr, packet: &[u8]) -> bool {
    let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    socket.send_to(packet, server).await.unwrap();
    let mut buffer = vec![0u8; 4096];
    timeout(Duration::from_millis(300), socket.recv(&mut buffer))
        .await
        .is_err()
}

async fn ask_tcp(server: SocketAddr, packet: &[u8]) -> Reply {
    let mut stream = TcpStream::connect(server).await.unwrap();
    stream
        .write_all(&(packet.len() as u16).to_be_bytes())
        .await
        .unwrap();
    stream.write_all(packet).await.unwrap();
    let length = stream.read_u16().await.unwrap();
    let mut reply = vec![0u8; length as usize];
    stream.read_exact(&mut reply).await.unwrap();
    Reply::parse(&reply)
}

#[tokio::test]
async fn answers_every_name_under_the_tld() {
    let server = serve_test().await;
    for name in ["api.test", "a.b.c.test", "API.Test", "test"] {
        let reply = ask_udp(server, &dns::query(7, name, dns::A)).await.unwrap();
        assert_eq!(reply.id, 7);
        assert_eq!(reply.rcode, dns::NOERROR, "{name}");
        assert!(reply.authoritative);
        assert_eq!(reply.answers, 1, "{name}");
        assert_eq!(reply.last_data(4), LOCAL_ANSWER.octets());
    }
}

#[tokio::test]
async fn answers_over_tcp() {
    let server = serve_test().await;
    let reply = ask_tcp(server, &dns::query(9, "api.test", dns::A)).await;
    assert_eq!((reply.id, reply.answers), (9, 1));
    assert_eq!(reply.last_data(4), LOCAL_ANSWER.octets());
}

#[tokio::test]
async fn picks_a_port_that_is_free_for_both_udp_and_tcp() {
    // The system hands out UDP and TCP ports separately, so with enough TCP
    // ports taken it soon picks one of them for UDP.
    let mut taken = Vec::new();
    for _ in 0..150 {
        taken.push(TcpListener::bind("127.0.0.1:0").await.unwrap());
    }
    for _ in 0..1000 {
        let server = DnsServer::bind(
            "127.0.0.1:0".parse().unwrap(),
            responder("test", LOCAL_ANSWER, Vec::new()),
        )
        .await
        .unwrap();
        assert_ne!(server.local_addr().port(), 0);
    }

    let port = taken[0].local_addr().unwrap().port();
    let error = DnsServer::bind(
        SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        responder("test", LOCAL_ANSWER, Vec::new()),
    )
    .await
    .err()
    .expect("a port that was asked for is not replaced by another");
    assert!(
        format!("{error:#}").contains(&port.to_string()),
        "{error:#}"
    );
}

#[tokio::test]
async fn has_no_records_of_other_types() {
    let server = serve_test().await;
    for record_type in [dns::AAAA, dns::HTTPS, dns::MX] {
        let reply = ask_udp(server, &dns::query(1, "api.test", record_type))
            .await
            .unwrap();
        assert_eq!(reply.rcode, dns::NOERROR);
        assert_eq!(reply.answers, 0);
    }
}

#[tokio::test]
async fn answers_with_an_ipv6_address_when_given_one() {
    let server = serve(Responder {
        tlds: vec!["test".to_string()],
        v4: None,
        v6: Some(Ipv6Addr::LOCALHOST),
        upstreams: Vec::new(),
    })
    .await;
    let reply = ask_udp(server, &dns::query(1, "api.test", dns::AAAA))
        .await
        .unwrap();
    assert_eq!(reply.answers, 1);
    assert_eq!(reply.last_data(16), Ipv6Addr::LOCALHOST.octets());

    let reply = ask_udp(server, &dns::query(1, "api.test", dns::A))
        .await
        .unwrap();
    assert_eq!(reply.answers, 0);
}

#[tokio::test]
async fn refuses_other_names_without_an_upstream() {
    let server = serve_test().await;
    for name in ["example.com", "contest", "test.com"] {
        let reply = ask_udp(server, &dns::query(1, name, dns::A)).await.unwrap();
        assert_eq!(reply.rcode, dns::REFUSED, "{name}");
        assert_eq!(reply.answers, 0);
    }
}

#[tokio::test]
async fn forwards_other_names_to_the_upstream() {
    let upstream = serve_upstream().await;
    let server = serve(responder("test", LOCAL_ANSWER, vec![upstream])).await;

    let reply = ask_udp(server, &dns::query(3, "example.com", dns::A))
        .await
        .unwrap();
    assert_eq!((reply.id, reply.answers), (3, 1));
    assert_eq!(reply.last_data(4), UPSTREAM_ANSWER.octets());

    let reply = ask_tcp(server, &dns::query(4, "example.com", dns::A)).await;
    assert_eq!((reply.id, reply.answers), (4, 1));
    assert_eq!(reply.last_data(4), UPSTREAM_ANSWER.octets());

    let reply = ask_udp(server, &dns::query(5, "api.test", dns::A))
        .await
        .unwrap();
    assert_eq!(
        reply.last_data(4),
        LOCAL_ANSWER.octets(),
        "its own names are never forwarded"
    );
}

#[tokio::test]
async fn tries_the_next_upstream_when_one_is_down() {
    let down = {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.local_addr().unwrap()
    };
    let upstream = serve_upstream().await;
    let server = serve(responder("test", LOCAL_ANSWER, vec![down, upstream])).await;

    let reply = ask_udp(server, &dns::query(1, "example.com", dns::A))
        .await
        .unwrap();
    assert_eq!(reply.last_data(4), UPSTREAM_ANSWER.octets());
}

#[tokio::test]
async fn reports_a_failure_when_no_upstream_answers() {
    let down = {
        let socket = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        socket.local_addr().unwrap()
    };
    let server = serve(responder("test", LOCAL_ANSWER, vec![down])).await;

    let reply = ask_udp(server, &dns::query(6, "example.com", dns::A))
        .await
        .unwrap();
    assert_eq!((reply.id, reply.rcode), (6, dns::SERVFAIL));
}

#[tokio::test]
async fn rejects_malformed_questions() {
    let server = serve_test().await;

    let mut truncated = dns::query(1, "api.test", dns::A);
    truncated.truncate(truncated.len() - 3);
    let reply = ask_udp(server, &truncated).await.unwrap();
    assert_eq!(reply.rcode, dns::FORMERR);

    // A compression pointer where the first label should be.
    let mut compressed = dns::query(1, "api.test", dns::A);
    compressed[12] = 0xC0;
    let reply = ask_udp(server, &compressed).await.unwrap();
    assert_eq!(reply.rcode, dns::FORMERR);
}

#[tokio::test]
async fn ignores_packets_that_are_not_queries() {
    let server = serve_test().await;
    assert!(
        is_ignored(server, &[0; 5]).await,
        "too short to be a message"
    );

    let mut response = dns::query(1, "api.test", dns::A);
    response[2] |= 0x80;
    assert!(
        is_ignored(server, &response).await,
        "a response, not a query"
    );

    assert!(
        ask_udp(server, &dns::query(1, "api.test", dns::A))
            .await
            .is_some()
    );
}

#[test]
fn reads_upstreams_from_resolv_conf_without_itself() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("resolv.conf");
    std::fs::write(
        &path,
        "# comment\nnameserver 172.17.0.1\nnameserver 10.0.0.1\nnameserver fe80::1%eth0\nsearch lan\n",
    )
    .unwrap();

    let itself: IpAddr = "172.17.0.1".parse().unwrap();
    assert_eq!(
        resolv_conf_upstreams(path.to_str().unwrap(), itself),
        vec!["10.0.0.1:53".parse::<SocketAddr>().unwrap()]
    );
    assert!(resolv_conf_upstreams("/nonexistent/resolv.conf", itself).is_empty());
}

#[test]
fn parses_upstream_arguments() {
    assert_eq!(
        parse_upstream("10.0.0.1").unwrap(),
        "10.0.0.1:53".parse().unwrap()
    );
    assert_eq!(
        parse_upstream("10.0.0.1:5353").unwrap(),
        "10.0.0.1:5353".parse().unwrap()
    );
    assert_eq!(
        parse_upstream("[::1]:53").unwrap(),
        "[::1]:53".parse().unwrap()
    );
    assert!(parse_upstream("dns.example.com").is_err());
}
