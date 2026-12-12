use anyhow::Result;

use crate::cli::lookup::{checked, find_service};
use crate::config::{self, qualified, update_state};
use crate::paths::Paths;
use crate::router::active_endpoint;

#[derive(clap::Args)]
pub struct Args {
    /// Service name
    service: String,
}

pub fn run(paths: &Paths, namespace: &str, args: Args) -> Result<()> {
    let (namespace, name) = checked("service", namespace, &args.service)?;
    let key = qualified(&namespace, &name);
    update_state(paths, |state| {
        state.services.remove(&key);
    })?;
    let config = config::load(paths)?;
    let service = find_service(&config, &namespace, &name)?;
    match active_endpoint(&config, &namespace, &name, service) {
        Ok(active) => {
            println!("`{key}` is back on its default endpoint `{}`", active.name);
        }
        Err(problem) => {
            eprintln!("warning: {problem}");
        }
    }
    Ok(())
}
