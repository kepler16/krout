use anyhow::Result;
use serde_json::json;

use crate::cli::lookup::{endpoint_names, selected};
use crate::cli::output::{print_json, print_table};
use crate::config;
use crate::paths::Paths;
use crate::router::active_endpoint;

#[derive(clap::Args)]
pub struct Args {
    /// Print JSON
    #[arg(long)]
    json: bool,
}

pub fn run(paths: &Paths, namespace: Option<&str>, args: Args) -> Result<()> {
    let json = args.json;
    let config = config::load(paths)?;
    if json {
        let mut services = Vec::new();
        for (namespace_name, namespace) in selected(&config, namespace)? {
            for (service_name, service) in &namespace.services {
                let active = active_endpoint(&config, namespace_name, service_name, service).ok();
                let endpoints: serde_json::Map<String, serde_json::Value> = service
                    .endpoints
                    .iter()
                    .map(|(name, endpoint)| {
                        let detail = json!({
                            "url": endpoint.url(),
                            "preserve_host": endpoint.preserve_host(),
                        });
                        (name.clone(), detail)
                    })
                    .collect();
                services.push(json!({
                    "namespace": namespace_name,
                    "name": service_name,
                    "active_endpoint": active.as_ref().map(|active| &active.name),
                    "switched": active.as_ref().is_some_and(|active| active.overridden),
                    "default_endpoint": service.default_endpoint,
                    "endpoints": endpoints,
                }));
            }
        }
        print_json(&json!(services));
        return Ok(());
    }
    let mut rows = Vec::new();
    for (namespace_name, services) in selected(&config, namespace)? {
        for (service_name, service) in &services.services {
            let active = match active_endpoint(&config, namespace_name, service_name, service) {
                Ok(active) if active.overridden => format!("{} (switched)", active.name),
                Ok(active) => active.name,
                Err(_) => "-".to_string(),
            };
            rows.push(vec![
                namespace_name.clone(),
                service_name.clone(),
                active,
                service
                    .default_endpoint
                    .clone()
                    .unwrap_or_else(|| "-".to_string()),
                endpoint_names(service),
            ]);
        }
    }
    if rows.is_empty() {
        eprintln!("no services defined");
        return Ok(());
    }
    print_table(
        &["NAMESPACE", "SERVICE", "ACTIVE", "DEFAULT", "ENDPOINTS"],
        &rows,
    );
    Ok(())
}
