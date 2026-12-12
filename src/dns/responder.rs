use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};

use tracing::debug;

use super::wire::{
    CLASS_IN, ParseError, RCODE_REFUSED, TYPE_A, TYPE_AAAA, TYPE_ANY, header_only_reply,
    parse_query, reply,
};

/// Answers every name under the configured TLDs with fixed addresses. Other
/// names are forwarded to the upstreams, or refused when there are none.
#[derive(Debug, Clone)]
pub struct Responder {
    pub tlds: Vec<String>,
    pub v4: Option<Ipv4Addr>,
    pub v6: Option<Ipv6Addr>,
    pub upstreams: Vec<SocketAddr>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Reply(Vec<u8>),
    Forward,
    Drop,
}

impl Responder {
    fn owns(&self, name: &str) -> bool {
        self.tlds.iter().any(|tld| {
            name == tld
                || name
                    .strip_suffix(tld.as_str())
                    .is_some_and(|rest| rest.ends_with('.'))
        })
    }

    pub(super) fn handle(&self, packet: &[u8]) -> Outcome {
        let query = match parse_query(packet) {
            Ok(query) => query,
            Err(ParseError::Ignore) => {
                return Outcome::Drop;
            }
            Err(ParseError::Rcode(rcode)) => {
                return Outcome::Reply(header_only_reply(packet, rcode));
            }
        };
        if !self.owns(&query.name) {
            if self.upstreams.is_empty() {
                return Outcome::Reply(reply(packet, &query, RCODE_REFUSED, false, &[]));
            }
            return Outcome::Forward;
        }

        let mut answers = Vec::new();
        if query.qclass == CLASS_IN {
            if let Some(v4) = self.v4
                && matches!(query.qtype, TYPE_A | TYPE_ANY)
            {
                answers.push((TYPE_A, v4.octets().to_vec()));
            }
            if let Some(v6) = self.v6
                && matches!(query.qtype, TYPE_AAAA | TYPE_ANY)
            {
                answers.push((TYPE_AAAA, v6.octets().to_vec()));
            }
        }
        debug!(name = %query.name, qtype = query.qtype, answers = answers.len(), "dns query");
        Outcome::Reply(reply(packet, &query, 0, true, &answers))
    }
}
