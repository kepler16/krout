use std::net::IpAddr;

use anyhow::Result;

use crate::cli::runtime::{Logging, block_on};
use crate::dns::parse_upstream;
use crate::docker::agent::{self, Options};

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Address containers can reach, normally the gateway of docker's default bridge
    #[arg(long, env = "KROUT_AGENT_BIND")]
    bind: IpAddr,

    /// Port containers send HTTP requests to
    #[arg(long, env = "KROUT_AGENT_HTTP_PORT", default_value_t = 80)]
    http_port: u16,

    /// Port containers send DNS queries to
    #[arg(long, env = "KROUT_AGENT_DNS_PORT", default_value_t = 53)]
    dns_port: u16,

    /// Tunnel address of the krout daemon
    #[arg(long, env = "KROUT_AGENT_DAEMON", default_value = "127.0.0.1:7980")]
    daemon: String,

    /// DNS server for names outside the TLD, as ip or ip:port; defaults to
    /// the nameservers in /etc/resolv.conf
    #[arg(long = "upstream", env = "KROUT_AGENT_UPSTREAM", value_delimiter = ',')]
    upstreams: Vec<String>,

    /// Top-level domain answered with the bind address
    #[arg(long, env = "KROUT_TLD", default_value = "test")]
    tld: String,
}

pub fn run(args: Args) -> Result<()> {
    let upstreams = args
        .upstreams
        .iter()
        .map(|value| parse_upstream(value))
        .collect::<Result<Vec<_>>>()?;
    block_on(
        Logging::default(),
        agent::run(Options {
            bind: args.bind,
            http_port: args.http_port,
            dns_port: args.dns_port,
            daemon: args.daemon,
            upstreams,
            tld: args.tld,
        }),
    )
}
