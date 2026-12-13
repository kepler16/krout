use anyhow::Result;
use serde_json::json;

use crate::cli::output::{print_json, print_table};
use crate::config;
use crate::paths::Paths;

#[derive(clap::Args)]
pub struct Args {
    /// Print JSON
    #[arg(long)]
    json: bool,
}

pub fn run(paths: &Paths, args: Args) -> Result<()> {
    // A namespace whose file is invalid is listed too, since removing it is
    // one way to deal with it.
    let namespaces = config::load_namespaces(paths)?;
    if args.json {
        let namespaces: Vec<serde_json::Value> = namespaces
            .iter()
            .map(|(name, namespace)| {
                let contents = namespace.as_ref().ok();
                json!({
                    "name": name,
                    "services": contents.map(|contents| contents.services.len()),
                    "routes": contents.map(|contents| contents.routes.len()),
                    "problem": namespace.as_ref().err().map(|error| format!("{error:#}")),
                })
            })
            .collect();
        print_json(&json!(namespaces));
        return Ok(());
    }
    if namespaces.is_empty() {
        eprintln!("no namespaces defined");
        return Ok(());
    }
    let rows: Vec<Vec<String>> = namespaces
        .iter()
        .map(|(name, namespace)| match namespace {
            Ok(contents) => vec![
                name.clone(),
                contents.services.len().to_string(),
                contents.routes.len().to_string(),
            ],
            Err(_) => vec![name.clone(), "-".to_string(), "-".to_string()],
        })
        .collect();
    print_table(&["NAMESPACE", "SERVICES", "ROUTES"], &rows);
    for (_, namespace) in &namespaces {
        if let Err(error) = namespace {
            eprintln!("warning: {error:#}");
        }
    }
    Ok(())
}
