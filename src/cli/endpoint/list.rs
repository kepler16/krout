use anyhow::{Result, bail};
use serde_json::json;

use crate::cli::lookup::selected;
use crate::cli::output::{print_json, print_table};
use crate::config;
use crate::paths::Paths;
use crate::router::active_endpoint;

#[derive(clap::Args)]
pub struct Args {
    /// Only this service
    service: Option<String>,
    /// Print JSON
    #[arg(long)]
    json: bool,
}

pub fn run(paths: &Paths, namespace: Option<&str>, args: Args) -> Result<()> {
    let service_name = args.service.as_deref();
    let json = args.json;
    let config = config::load(paths)?;
    let mut rows = Vec::new();
    let mut endpoints = Vec::new();
    let mut service_found = false;
    for (namespace_name, services) in selected(&config, namespace)? {
        for (name, service) in &services.services {
            if service_name.is_some_and(|wanted| wanted != name) {
                continue;
            }
            service_found = true;
            let active = active_endpoint(&config, namespace_name, name, service)
                .map(|active| active.name)
                .ok();
            for (endpoint_name, endpoint) in &service.endpoints {
                let mut url = endpoint.url().to_string();
                if !endpoint.preserve_host() {
                    url.push_str(" (rewrites host)");
                }
                let marker = if active.as_deref() == Some(endpoint_name) {
                    "*"
                } else {
                    ""
                };
                endpoints.push(json!({
                    "namespace": namespace_name,
                    "service": name,
                    "name": endpoint_name,
                    "url": endpoint.url(),
                    "preserve_host": endpoint.preserve_host(),
                    "active": active.as_deref() == Some(endpoint_name),
                }));
                rows.push(vec![
                    namespace_name.clone(),
                    name.clone(),
                    endpoint_name.clone(),
                    marker.to_string(),
                    url,
                ]);
            }
        }
    }
    if let Some(wanted) = service_name
        && !service_found
    {
        bail!("service `{wanted}` does not exist");
    }
    if json {
        print_json(&json!(endpoints));
        return Ok(());
    }
    if rows.is_empty() {
        eprintln!("no endpoints defined");
        return Ok(());
    }
    print_table(
        &["NAMESPACE", "SERVICE", "ENDPOINT", "ACTIVE", "URL"],
        &rows,
    );
    Ok(())
}
