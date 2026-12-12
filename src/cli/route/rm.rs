use anyhow::{Result, bail};

use crate::cli::lookup::checked;
use crate::config::{NamespaceFile, qualified};
use crate::paths::Paths;

#[derive(clap::Args)]
pub struct Args {
    /// Route name
    route: String,
}

pub fn run(paths: &Paths, namespace: &str, args: Args) -> Result<()> {
    let (namespace, name) = checked("route", namespace, &args.route)?;
    let key = qualified(&namespace, &name);
    let mut file = NamespaceFile::open(paths, &namespace)?;
    if !file.model()?.routes.contains_key(&name) {
        bail!("route `{key}` does not exist");
    }
    file.remove_route(&name)?;
    file.save()?;
    println!("removed route `{key}`");
    Ok(())
}
