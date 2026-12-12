use anyhow::{Result, bail};

use crate::cli::lookup::{checked, endpoint_names, find_service};
use crate::cli::output::warn_problems;
use crate::config::{self, ServiceState, qualified, update_state};
use crate::paths::Paths;

#[derive(clap::Args)]
pub struct Args {
    /// Service name
    service: String,
    endpoint: String,
}

pub fn run(paths: &Paths, namespace: &str, args: Args) -> Result<()> {
    let endpoint = args.endpoint.as_str();
    let (namespace, name) = checked("service", namespace, &args.service)?;
    let key = qualified(&namespace, &name);
    let config = config::load(paths)?;
    let service = find_service(&config, &namespace, &name)?;
    let Some(found) = service.endpoints.get(endpoint) else {
        bail!(
            "service `{key}` has no endpoint `{endpoint}` (available: {})",
            endpoint_names(service)
        );
    };
    update_state(paths, |state| {
        state.services.insert(
            key.clone(),
            ServiceState {
                endpoint: endpoint.to_string(),
            },
        );
    })?;
    println!("`{key}` now routes to `{endpoint}` ({})", found.url());
    warn_problems(paths);
    Ok(())
}
