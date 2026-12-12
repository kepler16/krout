use std::io;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use tokio::net::{TcpStream, ToSocketAddrs};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};
use tracing::{debug, info, warn};

use super::protocol::{AgentInfo, Header, Message, read_messages, write_line, write_messages};

const DIAL_TIMEOUT: Duration = Duration::from_secs(5);
const RECONNECT_DELAY: Duration = Duration::from_secs(1);

/// Opens a connection to the daemon that carries what `header` says.
async fn open(daemon: impl ToSocketAddrs, header: Header) -> io::Result<TcpStream> {
    let mut tcp = TcpStream::connect(daemon).await?;
    let _ = tcp.set_nodelay(true);
    write_line(&mut tcp, &header.line()).await?;
    Ok(tcp)
}

/// Agent side: keeps a control connection to the daemon open and connects to
/// the containers it asks for.
pub async fn connect(daemon: String, agent: AgentInfo) {
    let mut announced_failure = false;
    loop {
        match open(&daemon, Header::Control(agent)).await {
            Ok(tcp) => {
                announced_failure = false;
                info!(%daemon, "connected to the krout daemon");
                control(tcp).await;
                info!(%daemon, "lost the connection to the krout daemon");
            }
            Err(error) => {
                if !announced_failure {
                    warn!(%daemon, %error, "cannot reach the krout daemon; retrying");
                    announced_failure = true;
                }
            }
        }
        sleep(RECONNECT_DELAY).await;
    }
}

async fn control(tcp: TcpStream) {
    // Connections for the daemon go back to the address this one reached.
    let Ok(daemon) = tcp.peer_addr() else {
        return;
    };
    let (messages, outgoing) = mpsc::unbounded_channel();
    let (reader, writer) = tcp.into_split();
    let incoming = read_messages(reader, |message| {
        if let Message::Dial { id, address } = message {
            tokio::spawn(serve_dial(daemon, id, address, messages.clone()));
        }
    });
    tokio::select! {
        _ = incoming => {}
        _ = write_messages(writer, outgoing) => {}
    }
}

async fn serve_dial(
    daemon: SocketAddr,
    id: u64,
    address: SocketAddr,
    messages: mpsc::UnboundedSender<Message>,
) {
    let fail = |reason: String| {
        let _ = messages.send(Message::Fail { id, reason });
    };
    let mut container = match timeout(DIAL_TIMEOUT, TcpStream::connect(address)).await {
        Ok(Ok(container)) => container,
        Ok(Err(error)) => {
            return fail(error.to_string());
        }
        Err(_) => {
            return fail("connection timed out".to_string());
        }
    };
    let _ = container.set_nodelay(true);
    let mut tunnel = match open(daemon, Header::Dialed(id)).await {
        Ok(tunnel) => tunnel,
        Err(error) => {
            return fail(format!("could not connect back to the daemon: {error}"));
        }
    };
    let _ = tokio::io::copy_bidirectional(&mut tunnel, &mut container).await;
}

/// Agent side: forwards a client connection to the daemon's proxy.
pub async fn relay_http(mut client: TcpStream, peer: IpAddr, daemon: Arc<str>) {
    let mut tunnel = match open(&*daemon, Header::Http(peer)).await {
        Ok(tunnel) => tunnel,
        Err(error) => {
            debug!(%error, "dropping connection");
            return;
        }
    };
    let _ = tokio::io::copy_bidirectional(&mut client, &mut tunnel).await;
}
