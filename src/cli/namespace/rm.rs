use anyhow::{Result, bail};

use crate::config::{self, qualified, update_state, validate_name};
use crate::paths::Paths;

#[derive(clap::Args)]
pub struct Args {
    /// Namespace name
    namespace: String,
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

pub fn run(paths: &Paths, args: Args) -> Result<()> {
    let namespace = args.namespace.as_str();
    validate_name("namespace", namespace)?;
    // Only for the summary: a file that cannot be read is removed all the same.
    let contents = config::load_namespace(&paths.namespace_file(namespace)).ok();
    if !config::remove_namespace(paths, namespace)? {
        bail!("namespace `{namespace}` does not exist");
    }
    // Otherwise a namespace created under the same name would start out with
    // the switches of this one.
    let prefix = qualified(namespace, "");
    update_state(paths, |state| {
        state.services.retain(|key, _| !key.starts_with(&prefix));
    })?;
    match contents {
        Some(contents) => {
            println!(
                "removed namespace `{namespace}` ({}, {})",
                plural(contents.services.len(), "service"),
                plural(contents.routes.len(), "route")
            );
        }
        None => {
            println!("removed namespace `{namespace}`");
        }
    }
    Ok(())
}
