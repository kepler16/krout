mod run;
mod start;
mod stop;

use std::net::{IpAddr, SocketAddr};

use anyhow::Result;

use crate::cli::runtime::Logging;
use crate::daemon::Options;
use crate::paths::Paths;

#[derive(clap::Subcommand)]
pub enum Command {
    /// Run in the foreground, for a service manager such as systemd
    Run(ServeArgs),
    /// Start in the background and return once it is serving
    Start(ServeArgs),
    /// Stop the running daemon
    Stop,
}

/// macOS only lets an unprivileged process bind port 80 on every interface.
const DEFAULT_HTTP: &str = if cfg!(target_os = "macos") {
    "0.0.0.0:80"
} else {
    "127.0.0.1:80"
};

/// Where the daemon listens and what it logs, shared by `run` and `start`.
#[derive(Debug, clap::Args)]
pub struct ServeArgs {
    /// Address the HTTP proxy listens on; repeat or comma-separate for several
    #[arg(
        long,
        env = "KROUT_HTTP",
        value_delimiter = ',',
        default_value = DEFAULT_HTTP
    )]
    http: Vec<SocketAddr>,

    /// Address the DNS server listens on (UDP and TCP)
    #[arg(long, env = "KROUT_DNS", default_value = "127.0.0.1:5343")]
    dns: SocketAddr,

    /// Address returned for every name under the TLD
    #[arg(long, env = "KROUT_DNS_ANSWER", default_value = "127.0.0.1")]
    dns_answer: IpAddr,

    /// Address the docker agent connects to
    #[arg(long, env = "KROUT_TUNNEL", default_value = "127.0.0.1:7980")]
    tunnel: SocketAddr,

    /// Top-level domain served by the DNS server
    #[arg(long, env = "KROUT_TLD", default_value = "test")]
    tld: String,

    /// Log every proxied request
    #[arg(long, env = "KROUT_ACCESS_LOG")]
    access_log: bool,
}

impl ServeArgs {
    fn logging(&self) -> Logging {
        Logging {
            access_log: self.access_log,
        }
    }

    fn into_options(self) -> Options {
        Options {
            http: self.http,
            dns: self.dns,
            dns_answer: self.dns_answer,
            tunnel: self.tunnel,
            tld: self.tld,
        }
    }

    /// The same settings as command line arguments, for starting another
    /// process with them.
    fn to_arguments(&self) -> Vec<String> {
        let mut arguments = Vec::new();
        for address in &self.http {
            arguments.extend(["--http".to_string(), address.to_string()]);
        }
        arguments.extend([
            "--dns".to_string(),
            self.dns.to_string(),
            "--dns-answer".to_string(),
            self.dns_answer.to_string(),
            "--tunnel".to_string(),
            self.tunnel.to_string(),
            "--tld".to_string(),
            self.tld.clone(),
        ]);
        if self.access_log {
            arguments.push("--access-log".to_string());
        }
        arguments
    }
}

pub fn run(paths: Paths, command: Command) -> Result<()> {
    match command {
        Command::Run(args) => run::run(paths, args),
        Command::Start(args) => start::run(&paths, args),
        Command::Stop => stop::run(&paths),
    }
}
