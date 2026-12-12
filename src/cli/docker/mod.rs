mod agent;
mod disable;
mod enable;

use anyhow::Result;

use crate::paths::Paths;

#[derive(clap::Subcommand)]
pub enum Command {
    /// Run the agent that serves DNS and relays traffic for containers
    Agent(agent::Args),
    /// Start the agent as a host-network container
    Enable(enable::Args),
    /// Remove the agent container
    Disable(disable::Args),
}

pub fn run(paths: impl FnOnce() -> Result<Paths>, command: Command) -> Result<()> {
    match command {
        Command::Agent(args) => agent::run(args),
        Command::Enable(args) => enable::run(&paths()?, args),
        Command::Disable(args) => disable::run(args),
    }
}
