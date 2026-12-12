use anyhow::Result;

use super::ServeArgs;
use crate::cli::runtime::block_on;
use crate::daemon;
use crate::paths::Paths;

pub fn run(paths: Paths, args: ServeArgs) -> Result<()> {
    block_on(args.logging(), daemon::run(paths, args.into_options()))
}
