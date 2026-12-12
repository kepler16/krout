use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::net::TcpStream;
use tokio::sync::{mpsc, oneshot};
use tokio::time::timeout;

use super::protocol::{AgentInfo, Message};

/// Longer than the agent takes to give up on a container, so that its reason
/// arrives first.
const DIAL_WAIT: Duration = Duration::from_secs(10);

struct Control {
    id: u64,
    agent: AgentInfo,
    messages: mpsc::UnboundedSender<Message>,
}

#[derive(Default)]
struct State {
    control: Option<Control>,
    /// Dials waiting for the agent, which answers each with a connection or
    /// with the reason it could not make one.
    dials: HashMap<u64, oneshot::Sender<Result<TcpStream, String>>>,
}

/// The daemon's side of the tunnel: the connected agent, if there is one, and
/// the connections it has been asked to open.
#[derive(Default)]
pub struct Link {
    state: Mutex<State>,
    next_id: AtomicU64,
}

/// Stops waiting for a dial when the caller does.
struct Waiting<'a> {
    link: &'a Link,
    id: u64,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.link.state.lock().unwrap().dials.remove(&self.id);
    }
}

fn not_connected() -> io::Error {
    io::Error::new(
        io::ErrorKind::NotConnected,
        "the krout docker agent is not connected",
    )
}

impl Link {
    pub fn new() -> Arc<Link> {
        Arc::new(Link::default())
    }

    pub fn is_connected(&self) -> bool {
        self.state.lock().unwrap().control.is_some()
    }

    /// What the connected agent announced about itself.
    pub fn agent(&self) -> Option<AgentInfo> {
        Some(self.state.lock().unwrap().control.as_ref()?.agent)
    }

    fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Makes a control connection the current one, replacing any other.
    pub(super) fn attach(&self, agent: AgentInfo, messages: mpsc::UnboundedSender<Message>) -> u64 {
        let id = self.next_id();
        self.state.lock().unwrap().control = Some(Control {
            id,
            agent,
            messages,
        });
        id
    }

    pub(super) fn detach(&self, id: u64) {
        let mut state = self.state.lock().unwrap();
        if state
            .control
            .as_ref()
            .is_some_and(|control| control.id == id)
        {
            state.control = None;
            // Nothing is left to answer these.
            state.dials.clear();
        }
    }

    /// Hands a connection the agent opened to the dial waiting for it.
    /// Returns whether one was.
    pub(super) fn dialed(&self, id: u64, stream: TcpStream) -> bool {
        let dial = self.state.lock().unwrap().dials.remove(&id);
        dial.is_some_and(|dial| dial.send(Ok(stream)).is_ok())
    }

    pub(super) fn failed(&self, id: u64, reason: String) {
        if let Some(dial) = self.state.lock().unwrap().dials.remove(&id) {
            let _ = dial.send(Err(reason));
        }
    }

    /// Asks the agent to connect to an address reachable from the docker host.
    pub async fn dial(&self, address: SocketAddr) -> io::Result<TcpStream> {
        let id = self.next_id();
        let (sender, receiver) = oneshot::channel();
        {
            let mut state = self.state.lock().unwrap();
            let control = state.control.as_ref().ok_or_else(not_connected)?;
            control
                .messages
                .send(Message::Dial { id, address })
                .map_err(|_| not_connected())?;
            state.dials.insert(id, sender);
        }
        let _waiting = Waiting { link: self, id };
        match timeout(DIAL_WAIT, receiver).await {
            Ok(Ok(Ok(stream))) => Ok(stream),
            Ok(Ok(Err(reason))) => Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                format!("agent could not connect to {address}: {reason}"),
            )),
            Ok(Err(_)) => Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                format!("the krout docker agent disconnected while connecting to {address}"),
            )),
            Err(_) => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                format!("the krout docker agent did not connect to {address} in time"),
            )),
        }
    }
}
