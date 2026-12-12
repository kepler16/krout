use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use tracing::{debug, info, warn};

use super::link::Link;
use super::protocol::{AgentInfo, Header, Message, read_header, read_messages, write_messages};

const HEADER_TIMEOUT: Duration = Duration::from_secs(5);
/// How long a connection that makes no sense is kept open, which paces an
/// agent that reconnects as soon as it is dropped.
const REJECTED_LINGER: Duration = Duration::from_secs(30);

/// Daemon side: accepts the agent's connections. Client connections it relays
/// are handed to `on_http` together with the address of the client.
pub async fn serve<F>(listener: TcpListener, link: Arc<Link>, on_http: F)
where
    F: Fn(TcpStream, IpAddr) + Clone + Send + 'static,
{
    loop {
        let (tcp, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(error) => {
                warn!(%error, "tunnel accept failed");
                sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let _ = tcp.set_nodelay(true);
        tokio::spawn(serve_connection(tcp, peer, link.clone(), on_http.clone()));
    }
}

async fn serve_connection<F>(mut tcp: TcpStream, peer: SocketAddr, link: Arc<Link>, on_http: F)
where
    F: Fn(TcpStream, IpAddr) + Send + 'static,
{
    let header = match timeout(HEADER_TIMEOUT, read_header(&mut tcp)).await {
        Ok(Ok(line)) => Header::parse(&line),
        Ok(Err(error)) => {
            debug!(%peer, %error, "tunnel connection closed before its header");
            return;
        }
        Err(_) => None,
    };
    match header {
        Some(Header::Http(client)) => on_http(tcp, client),
        Some(Header::Dialed(id)) => {
            if !link.dialed(id, tcp) {
                debug!(id, "dropping a connection nothing is waiting for");
            }
        }
        Some(Header::Control(agent)) => control(tcp, peer, agent, &link).await,
        None => {
            warn!(
                %peer,
                "dropping a tunnel connection that did not say what it is; \
                 the docker agent may be another version of krout (see `krout docker enable`)"
            );
            sleep(REJECTED_LINGER).await;
        }
    }
}

async fn control(tcp: TcpStream, peer: SocketAddr, agent: AgentInfo, link: &Link) {
    let (messages, outgoing) = mpsc::unbounded_channel();
    let id = link.attach(agent, messages);
    info!(%peer, "docker agent connected");
    let (reader, writer) = tcp.into_split();
    let incoming = read_messages(reader, |message| {
        if let Message::Fail { id, reason } = message {
            link.failed(id, reason);
        }
    });
    tokio::select! {
        _ = incoming => {}
        _ = write_messages(writer, outgoing) => {}
    }
    link.detach(id);
    info!(%peer, "docker agent disconnected");
}
