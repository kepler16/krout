use anyhow::{Result, bail};

use crate::cli::lookup::checked;
use crate::cli::output::warn_problems;
use crate::config::{NamespaceFile, qualified, update_state};
use crate::paths::Paths;

#[derive(clap::Args)]
pub struct Args {
    /// Service name
    service: String,
    name: String,
}

pub fn run(paths: &Paths, namespace: &str, args: Args) -> Result<()> {
    let name = args.name.as_str();
    let (namespace, service_name) = checked("service", namespace, &args.service)?;
    let key = qualified(&namespace, &service_name);
    let mut file = NamespaceFile::open(paths, &namespace)?;
    let model = file.model()?;
    let Some(service) = model.services.get(&service_name) else {
        bail!("service `{key}` does not exist");
    };
    if !service.endpoints.contains_key(name) {
        bail!("service `{key}` has no endpoint `{name}`");
    }
    // A route pinned to the endpoint has nowhere left to send requests.
    let pinned: Vec<&String> = model
        .routes
        .iter()
        .filter(|(_, route)| {
            route.service == service_name && route.endpoint.as_deref() == Some(name)
        })
        .map(|(route, _)| route)
        .collect();
    for route in &pinned {
        file.remove_route(route)?;
    }
    file.remove_endpoint(&service_name, name)?;
    let was_default = service.default_endpoint.as_deref() == Some(name);
    if was_default {
        file.clear_default_endpoint(&service_name)?;
    }
    file.save()?;
    update_state(paths, |state| {
        if state
            .services
            .get(&key)
            .is_some_and(|current| current.endpoint == name)
        {
            state.services.remove(&key);
        }
    })?;
    for route in &pinned {
        println!("removed route `{}`", qualified(&namespace, route));
    }
    println!("removed endpoint `{name}` from `{key}`");
    if was_default {
        println!("it was the default endpoint, so `{key}` no longer has one");
    }
    warn_problems(paths);
    Ok(())
}
