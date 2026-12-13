use std::io::Write;

use anyhow::{Context, Result};
use clap::CommandFactory;
use clap_complete::Shell;

use crate::cli::Cli;

#[derive(clap::Args)]
pub struct Args {
    /// Shell to print the completion script for
    shell: Shell,
}

pub fn run(args: Args) -> Result<()> {
    let mut command = Cli::command();
    let name = command.get_name().to_string();
    // Built in memory first: the generator panics when a write fails, which
    // a closed pipe would trigger.
    let mut script = Vec::new();
    clap_complete::generate(args.shell, &mut command, name, &mut script);
    std::io::stdout()
        .write_all(&script)
        .context("could not write the completion script")
}
