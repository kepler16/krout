use anyhow::Result;

use crate::docker::agent_container;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// Name of the agent container
    #[arg(long, default_value = "krout-agent")]
    name: String,
}

pub fn run(args: Args) -> Result<()> {
    agent_container::disable(&args.name)
}
