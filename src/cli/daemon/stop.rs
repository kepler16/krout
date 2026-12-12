use anyhow::Result;

use crate::daemon;
use crate::paths::Paths;

pub fn run(paths: &Paths) -> Result<()> {
    daemon::stop(paths)
}
