use std::io;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpStream, UdpSocket};
use tokio::time::timeout;
use tracing::debug;

const UPSTREAM_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) async fn forward_udp(packet: &[u8], upstreams: &[SocketAddr]) -> Option<Vec<u8>> {
    for upstream in upstreams {
        let attempt = async {
            let local: SocketAddr = if upstream.is_ipv4() {
                (Ipv4Addr::UNSPECIFIED, 0).into()
            } else {
                (Ipv6Addr::UNSPECIFIED, 0).into()
            };
            let socket = UdpSocket::bind(local).await?;
            socket.connect(upstream).await?;
            socket.send(packet).await?;
            let mut buffer = vec![0u8; 65535];
            loop {
                let length = socket.recv(&mut buffer).await?;
                if length >= 2 && buffer[..2] == packet[..2] {
                    buffer.truncate(length);
                    return io::Result::Ok(buffer);
                }
            }
        };
        match timeout(UPSTREAM_TIMEOUT, attempt).await {
            Ok(Ok(reply)) => {
                return Some(reply);
            }
            Ok(Err(error)) => {
                debug!(%upstream, %error, "dns upstream failed");
            }
            Err(_) => {
                debug!(%upstream, "dns upstream timed out");
            }
        }
    }
    None
}

pub(super) async fn forward_tcp(packet: &[u8], upstreams: &[SocketAddr]) -> Option<Vec<u8>> {
    for upstream in upstreams {
        let attempt = async {
            let mut stream = TcpStream::connect(upstream).await?;
            write_framed(&mut stream, packet).await?;
            read_framed(&mut stream).await
        };
        match timeout(UPSTREAM_TIMEOUT, attempt).await {
            Ok(Ok(Some(reply))) => {
                return Some(reply);
            }
            Ok(Ok(None)) => {}
            Ok(Err(error)) => {
                debug!(%upstream, %error, "dns upstream failed");
            }
            Err(_) => {
                debug!(%upstream, "dns upstream timed out");
            }
        }
    }
    None
}

pub(super) async fn read_framed(stream: &mut TcpStream) -> io::Result<Option<Vec<u8>>> {
    let mut length = [0u8; 2];
    match stream.read_exact(&mut length).await {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
            return Ok(None);
        }
        Err(error) => {
            return Err(error);
        }
    }
    let mut message = vec![0u8; u16::from_be_bytes(length) as usize];
    stream.read_exact(&mut message).await?;
    Ok(Some(message))
}

pub(super) async fn write_framed(stream: &mut TcpStream, message: &[u8]) -> io::Result<()> {
    let mut framed = Vec::with_capacity(message.len() + 2);
    framed.extend_from_slice(&(message.len() as u16).to_be_bytes());
    framed.extend_from_slice(message);
    stream.write_all(&framed).await
}
