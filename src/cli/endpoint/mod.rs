mod add;
mod list;
mod rm;

use anyhow::Result;

use crate::config::DEFAULT_NAMESPACE;
use crate::paths::Paths;

#[derive(clap::Subcommand)]
pub enum Command {
    /// Add an endpoint to a service
    Add(add::Args),
    /// Remove an endpoint from a service, and the routes pinned to it
    #[command(alias = "remove")]
    Rm(rm::Args),
    /// List endpoints
    #[command(alias = "ls")]
    List(list::Args),
}

pub fn run(paths: &Paths, namespace: Option<&str>, command: Command) -> Result<()> {
    let target = namespace.unwrap_or(DEFAULT_NAMESPACE);
    match command {
        Command::Add(args) => add::run(paths, target, args),
        Command::Rm(args) => rm::run(paths, target, args),
        Command::List(args) => list::run(paths, namespace, args),
    }
}
