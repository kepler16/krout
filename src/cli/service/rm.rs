use anyhow::{Result, bail};

use crate::cli::lookup::checked;
use crate::config::{NamespaceFile, qualified, update_state};
use crate::paths::Paths;

#[derive(clap::Args)]
pub struct Args {
    /// Service name
    service: String,
}

pub fn run(paths: &Paths, namespace: &str, args: Args) -> Result<()> {
    let (namespace, name) = checked("service", namespace, &args.service)?;
    let key = qualified(&namespace, &name);
    let mut file = NamespaceFile::open(paths, &namespace)?;
    let model = file.model()?;
    if !model.services.contains_key(&name) {
        bail!("service `{key}` does not exist");
    }
    let users: Vec<String> = model
        .routes
        .iter()
        .filter(|(_, route)| route.service == name)
        .map(|(route, _)| qualified(&namespace, route))
        .collect();
    if !users.is_empty() {
        bail!(
            "service `{key}` is still used by routes: {}",
            users.join(", ")
        );
    }
    file.remove_service(&name)?;
    file.save()?;
    update_state(paths, |state| {
        state.services.remove(&key);
    })?;
    println!("removed service `{key}`");
    Ok(())
}
