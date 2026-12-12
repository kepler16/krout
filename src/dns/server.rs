use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use tokio::net::{TcpListener, TcpStream, UdpSocket};
use tokio::time::timeout;
use tracing::{debug, warn};

use super::forward::{forward_tcp, forward_udp, read_framed, write_framed};
use super::responder::{Outcome, Responder};
use super::wire::servfail;

const TCP_IDLE_TIMEOUT: Duration = Duration::from_secs(10);

async fn resolve_udp(responder: &Responder, packet: &[u8]) -> Option<Vec<u8>> {
    match responder.handle(packet) {
        Outcome::Reply(reply) => Some(reply),
        Outcome::Drop => None,
        Outcome::Forward => Some(match forward_udp(packet, &responder.upstreams).await {
            Some(reply) => reply,
            None => servfail(packet),
        }),
    }
}

async fn resolve_tcp(responder: &Responder, packet: &[u8]) -> Option<Vec<u8>> {
    match responder.handle(packet) {
        Outcome::Reply(reply) => Some(reply),
        Outcome::Drop => None,
        Outcome::Forward => Some(match forward_tcp(packet, &responder.upstreams).await {
            Some(reply) => reply,
            None => servfail(packet),
        }),
    }
}

pub struct DnsServer {
    address: SocketAddr,
    udp: Arc<UdpSocket>,
    tcp: TcpListener,
    responder: Arc<Responder>,
}

impl DnsServer {
    pub async fn bind(address: SocketAddr, responder: Responder) -> Result<DnsServer> {
        let udp = UdpSocket::bind(address)
            .await
            .with_context(|| format!("binding dns udp socket on {address}"))?;
        // Port 0 lets the system pick, and TCP must then follow UDP's choice.
        let address = udp
            .local_addr()
            .with_context(|| format!("reading the dns address bound for {address}"))?;
        let tcp = TcpListener::bind(address)
            .await
            .with_context(|| format!("binding dns tcp listener on {address}"))?;
        Ok(DnsServer {
            address,
            udp: Arc::new(udp),
            tcp,
            responder: Arc::new(responder),
        })
    }

    /// The address the server is listening on, for both UDP and TCP.
    pub fn local_addr(&self) -> SocketAddr {
        self.address
    }

    pub async fn run(self) {
        let responder = self.responder.clone();
        let tcp = self.tcp;
        tokio::spawn(async move {
            loop {
                match tcp.accept().await {
                    Ok((stream, _)) => {
                        tokio::spawn(serve_tcp(stream, responder.clone()));
                    }
                    Err(error) => {
                        warn!(%error, "dns tcp accept failed");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        });

        let mut buffer = vec![0u8; 4096];
        loop {
            let (length, peer) = match self.udp.recv_from(&mut buffer).await {
                Ok(received) => received,
                Err(error) => {
                    warn!(%error, "dns udp receive failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            let packet = buffer[..length].to_vec();
            let socket = self.udp.clone();
            let responder = self.responder.clone();
            tokio::spawn(async move {
                if let Some(reply) = resolve_udp(&responder, &packet).await
                    && let Err(error) = socket.send_to(&reply, peer).await
                {
                    debug!(%error, "dns udp send failed");
                }
            });
        }
    }
}

async fn serve_tcp(mut stream: TcpStream, responder: Arc<Responder>) {
    loop {
        let message = match timeout(TCP_IDLE_TIMEOUT, read_framed(&mut stream)).await {
            Ok(Ok(Some(message))) => message,
            _ => {
                return;
            }
        };
        let Some(reply) = resolve_tcp(&responder, &message).await else {
            return;
        };
        if write_framed(&mut stream, &reply).await.is_err() {
            return;
        }
    }
}
