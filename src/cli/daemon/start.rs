use anyhow::Result;

use super::ServeArgs;
use crate::daemon;
use crate::paths::Paths;

/// Starts `krout daemon run` in the background with the same settings.
pub fn run(paths: &Paths, args: ServeArgs) -> Result<()> {
    let mut arguments = vec![
        "--config-dir".to_string(),
        paths.config_dir.display().to_string(),
        "--state-dir".to_string(),
        paths.state_dir.display().to_string(),
        "daemon".to_string(),
        "run".to_string(),
    ];
    arguments.extend(args.to_arguments());
    daemon::start(paths, &arguments)
}
