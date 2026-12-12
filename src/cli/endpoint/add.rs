use anyhow::{Result, bail};

use crate::cli::lookup::checked;
use crate::cli::output::warn_problems;
use crate::config::{Endpoint, EndpointSpec, NamespaceFile, Target, qualified, validate_name};
use crate::paths::Paths;

#[derive(clap::Args)]
pub struct Args {
    /// Service name
    service: String,
    name: String,
    /// http://, https://, h2c://, container://name:port or container+h2c://name:port
    url: String,
    /// Send the endpoint's own host name instead of the requested one
    #[arg(long)]
    rewrite_host: bool,
}

pub fn run(paths: &Paths, namespace: &str, args: Args) -> Result<()> {
    let name = args.name.as_str();
    let url = args.url.as_str();
    let rewrite_host = args.rewrite_host;
    let (namespace, service_name) = checked("service", namespace, &args.service)?;
    let key = qualified(&namespace, &service_name);
    validate_name("endpoint", name)?;
    Target::parse(&Endpoint::Url(url.to_string()))?;

    let mut file = NamespaceFile::open(paths, &namespace)?;
    let model = file.model()?;
    let Some(service) = model.services.get(&service_name) else {
        bail!("service `{key}` does not exist");
    };
    if service.endpoints.contains_key(name) {
        bail!("service `{key}` already has an endpoint `{name}`");
    }
    file.set_endpoint(
        &service_name,
        name,
        &EndpointSpec {
            url: url.to_string(),
            preserve_host: !rewrite_host,
        },
    )?;
    file.save()?;
    println!("added endpoint `{name}` to `{key}`");
    warn_problems(paths);
    Ok(())
}
