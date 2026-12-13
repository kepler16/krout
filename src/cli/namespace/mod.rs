mod list;
mod rm;

use anyhow::Result;

use crate::paths::Paths;

#[derive(clap::Subcommand)]
pub enum Command {
    /// Remove a namespace and everything defined in it
    #[command(alias = "remove")]
    Rm(rm::Args),
    /// List namespaces
    #[command(alias = "ls")]
    List(list::Args),
}

pub fn run(paths: &Paths, command: Command) -> Result<()> {
    match command {
        Command::Rm(args) => rm::run(paths, args),
        Command::List(args) => list::run(paths, args),
    }
}
