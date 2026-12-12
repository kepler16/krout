//! A DNS server that answers every name under a top-level domain with a
//! fixed address, and optionally forwards everything else upstream.

mod forward;
mod resolv_conf;
mod responder;
mod server;
mod wire;

pub use resolv_conf::{parse_upstream, resolv_conf_upstreams};
pub use responder::Responder;
pub use server::DnsServer;
