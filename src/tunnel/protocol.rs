use std::io;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::sync::mpsc;
use tokio::time::{interval, timeout};

// The docker agent opens every connection to the daemon, and each one starts
// with a header line saying what it carries:
//
//   `CONTROL <dns> <http>`  the addresses the agent serves on, then messages
//   `HTTP <client ip>`      then the raw client connection
//   `DIALED <id>`           then the raw connection to a container
//
// The control connection carries one message per line:
//
//   daemon -> agent   `DIAL <id> <ip:port>`  answered with a `DIALED`
//                                            connection, or with `FAIL`
//   agent -> daemon   `FAIL <id> <reason>`
//   both ways         `PING`

const MAX_LINE: usize = 512;
const PING_INTERVAL: Duration = Duration::from_secs(10);
/// A control connection that stays quiet this long is taken to be dead.
const SILENCE_LIMIT: Duration = Duration::from_secs(30);
const PING: &str = "PING";

/// The addresses an agent serves containers on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentInfo {
    pub dns: SocketAddr,
    pub http: SocketAddr,
}

/// What a connection from the agent carries.
pub(super) enum Header {
    Control(AgentInfo),
    Http(IpAddr),
    Dialed(u64),
}

impl Header {
    pub(super) fn parse(line: &str) -> Option<Header> {
        let (kind, rest) = line.split_once(' ')?;
        match kind {
            "CONTROL" => {
                let (dns, http) = rest.split_once(' ')?;
                Some(Header::Control(AgentInfo {
                    dns: dns.parse().ok()?,
                    http: http.parse().ok()?,
                }))
            }
            "HTTP" => Some(Header::Http(rest.parse().ok()?)),
            "DIALED" => Some(Header::Dialed(rest.parse().ok()?)),
            _ => None,
        }
    }

    pub(super) fn line(&self) -> String {
        match self {
            Header::Control(agent) => format!("CONTROL {} {}", agent.dns, agent.http),
            Header::Http(client) => format!("HTTP {client}"),
            Header::Dialed(id) => format!("DIALED {id}"),
        }
    }
}

/// A message on the control connection.
pub(super) enum Message {
    Dial { id: u64, address: SocketAddr },
    Fail { id: u64, reason: String },
}

impl Message {
    pub(super) fn parse(line: &str) -> Option<Message> {
        let mut parts = line.splitn(3, ' ');
        let kind = parts.next()?;
        let id = parts.next()?.parse().ok()?;
        let rest = parts.next()?;
        match kind {
            "DIAL" => Some(Message::Dial {
                id,
                address: rest.parse().ok()?,
            }),
            "FAIL" => Some(Message::Fail {
                id,
                reason: rest.to_string(),
            }),
            _ => None,
        }
    }

    pub(super) fn line(&self) -> String {
        match self {
            Message::Dial { id, address } => format!("DIAL {id} {address}"),
            Message::Fail { id, reason } => {
                format!("FAIL {id} {}", reason.replace(['\r', '\n'], " "))
            }
        }
    }
}

pub(super) async fn write_line<W: AsyncWrite + Unpin>(
    writer: &mut W,
    line: &str,
) -> io::Result<()> {
    let mut bytes = Vec::with_capacity(line.len() + 1);
    bytes.extend_from_slice(line.as_bytes());
    bytes.push(b'\n');
    writer.write_all(&bytes).await?;
    writer.flush().await
}

fn text(line: Vec<u8>) -> io::Result<String> {
    String::from_utf8(line).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

fn too_long() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "tunnel line too long")
}

async fn read_line<R: AsyncRead + Unpin>(reader: &mut R) -> io::Result<String> {
    let mut line = Vec::new();
    loop {
        let byte = reader.read_u8().await?;
        if byte == b'\n' {
            break;
        }
        if line.len() >= MAX_LINE {
            return Err(too_long());
        }
        line.push(byte);
    }
    text(line)
}

/// Reads the header line of a new connection and nothing past it, since what
/// follows belongs to whoever takes the connection over.
pub(super) async fn read_header(stream: &mut TcpStream) -> io::Result<String> {
    let mut line = Vec::new();
    let mut window = [0; MAX_LINE];
    loop {
        let peeked = stream.peek(&mut window).await?;
        if peeked == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let newline = window[..peeked].iter().position(|byte| *byte == b'\n');
        let taken = newline.map_or(peeked, |index| index + 1);
        stream.read_exact(&mut window[..taken]).await?;
        line.extend_from_slice(&window[..taken]);
        if newline.is_some() {
            line.pop();
            return text(line);
        }
        if line.len() >= MAX_LINE {
            return Err(too_long());
        }
    }
}

/// Passes each message on a control connection to `on_message`, until the
/// connection closes or goes quiet.
pub(super) async fn read_messages<F>(reader: OwnedReadHalf, mut on_message: F)
where
    F: FnMut(Message),
{
    let mut reader = BufReader::new(reader);
    while let Ok(Ok(line)) = timeout(SILENCE_LIMIT, read_line(&mut reader)).await {
        if line == PING {
            continue;
        }
        if let Some(message) = Message::parse(&line) {
            on_message(message);
        }
    }
}

/// Writes queued messages to a control connection until it fails, and pings
/// so that the other side knows it is alive.
pub(super) async fn write_messages(
    mut writer: OwnedWriteHalf,
    mut messages: mpsc::UnboundedReceiver<Message>,
) {
    let mut ping = interval(PING_INTERVAL);
    loop {
        let line = tokio::select! {
            message = messages.recv() => match message {
                Some(message) => message.line(),
                None => {
                    return;
                }
            },
            _ = ping.tick() => PING.to_string(),
        };
        if write_line(&mut writer, &line).await.is_err() {
            return;
        }
    }
}
