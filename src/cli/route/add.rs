use anyhow::{Result, anyhow, bail};

use crate::cli::lookup::{checked, endpoint_names};
use crate::cli::output::warn_problems;
use crate::config::{NamespaceFile, RouteSpec, qualified, validate_name};
use crate::paths::Paths;
use crate::router;

#[derive(clap::Args)]
pub struct Args {
    /// Host to match, such as api.test or *.api.test
    host: String,
    /// Service the route sends requests to
    #[arg(long, short)]
    service: String,
    /// Only match paths under this prefix
    #[arg(long, short)]
    path: Option<String>,
    /// Always use this endpoint, whatever the service is switched to
    #[arg(long, short)]
    endpoint: Option<String>,
    /// Route name [default: derived from host and path]
    #[arg(long)]
    name: Option<String>,
}

fn route_name_for(host: &str, path_prefix: &str) -> String {
    let host = router::normalize_host(host).replace('*', "any");
    let path = path_prefix.trim_matches('/');
    let raw = if path.is_empty() {
        host
    } else {
        format!("{host}-{path}")
    };
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

pub fn run(paths: &Paths, namespace: &str, args: Args) -> Result<()> {
    let host = args.host.as_str();
    let path_prefix = args.path.as_deref();
    let endpoint = args.endpoint.as_deref();
    let name = args.name.as_deref();
    let (namespace, service_name) = checked("service", namespace, &args.service)?;
    router::check_host(host).map_err(|error| anyhow!(error))?;
    let normalized_prefix =
        router::normalize_path_prefix(path_prefix).map_err(|error| anyhow!(error))?;
    let name = match name {
        Some(name) => name.to_string(),
        None => route_name_for(host, &normalized_prefix),
    };
    validate_name("route", &name)?;

    let mut file = NamespaceFile::open(paths, &namespace)?;
    let model = file.model()?;
    let Some(service) = model.services.get(&service_name) else {
        bail!(
            "service `{}` does not exist; add it first with `krout service add`",
            qualified(&namespace, &service_name)
        );
    };
    if let Some(endpoint) = endpoint
        && !service.endpoints.contains_key(endpoint)
    {
        bail!(
            "service `{}` has no endpoint `{endpoint}` (available: {})",
            qualified(&namespace, &service_name),
            endpoint_names(service)
        );
    }
    if model.routes.contains_key(&name) {
        bail!("route `{}` already exists", qualified(&namespace, &name));
    }
    file.add_route(
        &name,
        &RouteSpec {
            host: router::normalize_host(host),
            path_prefix: path_prefix.map(str::to_string),
            service: service_name,
            endpoint: endpoint.map(str::to_string),
        },
    )?;
    file.save()?;
    println!("added route `{}`", qualified(&namespace, &name));
    warn_problems(paths);
    Ok(())
}
