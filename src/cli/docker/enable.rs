use std::net::IpAddr;

use anyhow::Result;

use crate::docker::agent_container::{self, EnableOptions};
use crate::paths::Paths;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Image that contains the krout binary as its entrypoint; defaults to
    /// the published image for this version of krout
    #[arg(long, env = "KROUT_AGENT_IMAGE")]
    image: Option<String>,

    /// Name of the agent container
    #[arg(long, default_value = "krout-agent")]
    name: String,

    /// Address the agent binds; defaults to the gateway of docker's default bridge
    #[arg(long)]
    bind: Option<IpAddr>,

    /// Tunnel address of the krout daemon as seen from the agent
    #[arg(long)]
    daemon: Option<String>,

    /// DNS server the agent forwards other names to, as ip or ip:port;
    /// defaults to this host's nameservers on Linux
    #[arg(long = "upstream")]
    upstreams: Vec<String>,

    #[arg(long, default_value_t = 80)]
    http_port: u16,

    #[arg(long, default_value_t = 53)]
    dns_port: u16,

    #[arg(long, env = "KROUT_TLD", default_value = "test")]
    tld: String,
}

pub fn run(paths: &Paths, args: Args) -> Result<()> {
    agent_container::enable(
        paths,
        EnableOptions {
            image: args.image,
            name: args.name,
            bind: args.bind,
            daemon: args.daemon,
            upstreams: args.upstreams,
            http_port: args.http_port,
            dns_port: args.dns_port,
            tld: args.tld,
        },
    )
}
