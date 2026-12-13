//! The command line: argument definitions and one module per command.

mod completions;
mod daemon;
mod docker;
mod endpoint;
mod lookup;
mod namespace;
mod output;
mod route;
mod runtime;
mod service;
mod status;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

use crate::paths::Paths;

/// Reverse proxy and DNS for stable local `.test` domains.
#[derive(Parser)]
#[command(name = "krout", version = crate::VERSION)]
pub struct Cli {
    /// Directory holding conf.d/*.toml [default: ~/.config/krout]
    #[arg(long, global = true, env = "KROUT_CONFIG_DIR")]
    config_dir: Option<PathBuf>,

    /// Directory holding runtime state [default: ~/.local/state/krout]
    #[arg(long, global = true, env = "KROUT_STATE_DIR")]
    state_dir: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Manage services: named groups of endpoints
    Service {
        /// Namespace to act on [default: default, or every namespace when listing]
        #[arg(long, short, global = true)]
        namespace: Option<String>,
        #[command(subcommand)]
        command: service::Command,
    },
    /// Manage the endpoints of a service
    Endpoint {
        /// Namespace to act on [default: default, or every namespace when listing]
        #[arg(long, short, global = true)]
        namespace: Option<String>,
        #[command(subcommand)]
        command: endpoint::Command,
    },
    /// Manage routes from hosts and paths to services
    Route {
        /// Namespace to act on [default: default, or every namespace when listing]
        #[arg(long, short, global = true)]
        namespace: Option<String>,
        #[command(subcommand)]
        command: route::Command,
    },
    /// Manage namespaces: the files that services and routes are defined in
    Namespace {
        #[command(subcommand)]
        command: namespace::Command,
    },
    /// Run the proxy and DNS server
    Daemon {
        #[command(subcommand)]
        command: daemon::Command,
    },
    /// Show configuration problems and whether the daemon is running
    Status(status::Args),
    /// Make routes reachable from docker containers
    Docker {
        #[command(subcommand)]
        command: docker::Command,
    },
    /// Print a shell completion script
    Completions(completions::Args),
}

pub fn run(cli: Cli) -> Result<()> {
    let Cli {
        config_dir,
        state_dir,
        command,
    } = cli;
    // Resolved on demand: the agent runs in a container where neither a
    // config nor a home directory exists.
    let paths = move || Paths::resolve(config_dir, state_dir);

    match command {
        Command::Service { namespace, command } => {
            service::run(&paths()?, namespace.as_deref(), command)
        }
        Command::Endpoint { namespace, command } => {
            endpoint::run(&paths()?, namespace.as_deref(), command)
        }
        Command::Route { namespace, command } => {
            route::run(&paths()?, namespace.as_deref(), command)
        }
        Command::Namespace { command } => namespace::run(&paths()?, command),
        Command::Daemon { command } => daemon::run(paths()?, command),
        Command::Status(args) => status::run(&paths()?, args),
        Command::Docker { command } => docker::run(paths, command),
        Command::Completions(args) => completions::run(args),
    }
}
