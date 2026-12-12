use anyhow::Result;
use serde_json::json;

use crate::cli::output::{print_json, print_table};
use crate::config::{self, validate_name};
use crate::paths::Paths;
use crate::router::RouteTable;

#[derive(clap::Args)]
pub struct Args {
    /// Print JSON
    #[arg(long)]
    json: bool,
}

pub fn run(paths: &Paths, namespace: Option<&str>, args: Args) -> Result<()> {
    let json = args.json;
    let config = config::load(paths)?;
    if let Some(namespace) = namespace {
        validate_name("namespace", namespace)?;
    }
    let table = RouteTable::build(&config);
    if json {
        let routes: Vec<serde_json::Value> = table
            .routes()
            .iter()
            .filter(|route| namespace.is_none_or(|wanted| wanted == route.namespace))
            .map(|route| {
                json!({
                    "namespace": route.namespace,
                    "name": route.name,
                    "host": route.host,
                    "path_prefix": route.display_path(),
                    "service": route.service,
                    "endpoint": route.endpoint,
                    "target": route.target.as_ref().ok().map(|target| &target.url),
                    "problem": route.target.as_ref().err(),
                })
            })
            .collect();
        print_json(&json!(routes));
        return Ok(());
    }
    let rows: Vec<Vec<String>> = table
        .routes()
        .iter()
        .filter(|route| namespace.is_none_or(|wanted| wanted == route.namespace))
        .map(|route| {
            vec![
                route.namespace.clone(),
                route.name.clone(),
                route.host.clone(),
                route.display_path().to_string(),
                route.service.clone(),
                route.endpoint.clone().unwrap_or_else(|| "-".to_string()),
                match &route.target {
                    Ok(target) => target.url.clone(),
                    Err(problem) => format!("! {problem}"),
                },
            ]
        })
        .collect();
    if rows.is_empty() {
        eprintln!("no routes defined");
    } else {
        print_table(
            &[
                "NAMESPACE",
                "ROUTE",
                "HOST",
                "PATH",
                "SERVICE",
                "ENDPOINT",
                "TARGET",
            ],
            &rows,
        );
    }
    for problem in table.problems() {
        eprintln!("warning: {problem}");
    }
    Ok(())
}
