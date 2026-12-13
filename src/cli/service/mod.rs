mod add;
mod list;
mod reset;
mod rm;
mod switch;

use anyhow::Result;

use crate::config::DEFAULT_NAMESPACE;
use crate::paths::Paths;

#[derive(clap::Subcommand)]
pub enum Command {
    /// Add a service
    Add(add::Args),
    /// Remove a service and the routes that use it
    #[command(alias = "remove")]
    Rm(rm::Args),
    /// List services
    #[command(alias = "ls")]
    List(list::Args),
    /// Switch a service to one of its endpoints
    Use(switch::Args),
    /// Switch a service back to its default endpoint
    Reset(reset::Args),
}

pub fn run(paths: &Paths, namespace: Option<&str>, command: Command) -> Result<()> {
    let target = namespace.unwrap_or(DEFAULT_NAMESPACE);
    match command {
        Command::Add(args) => add::run(paths, target, args),
        Command::Rm(args) => rm::run(paths, target, args),
        Command::List(args) => list::run(paths, namespace, args),
        Command::Use(args) => switch::run(paths, target, args),
        Command::Reset(args) => reset::run(paths, target, args),
    }
}
