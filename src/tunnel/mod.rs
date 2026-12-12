//! The connections between the daemon and the docker agent.

mod agent_side;
mod daemon_side;
mod link;
mod protocol;

pub use agent_side::{connect, relay_http};
pub use daemon_side::serve;
pub use link::Link;
pub use protocol::AgentInfo;
