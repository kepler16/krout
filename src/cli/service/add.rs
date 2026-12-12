use anyhow::{Result, anyhow, bail};

use crate::cli::lookup::checked;
use crate::cli::output::warn_problems;
use crate::config::{Endpoint, EndpointSpec, NamespaceFile, Target, qualified, validate_name};
use crate::paths::Paths;

#[derive(clap::Args)]
pub struct Args {
    /// Service name
    service: String,
    /// Endpoint as name=url; repeat for several
    #[arg(long = "endpoint", short, value_name = "NAME=URL")]
    endpoints: Vec<String>,
    /// Endpoint used by default [default: the first endpoint]
    #[arg(long)]
    default: Option<String>,
}

fn parse_endpoint_argument(argument: &str) -> Result<(String, EndpointSpec)> {
    let (name, url) = argument
        .split_once('=')
        .ok_or_else(|| anyhow!("invalid endpoint `{argument}`: expected name=url"))?;
    validate_name("endpoint", name)?;
    Target::parse(&Endpoint::Url(url.to_string()))?;
    Ok((
        name.to_string(),
        EndpointSpec {
            url: url.to_string(),
            preserve_host: true,
        },
    ))
}

pub fn run(paths: &Paths, namespace: &str, args: Args) -> Result<()> {
    let endpoints = args.endpoints.as_slice();
    let default = args.default.as_deref();
    let (namespace, name) = checked("service", namespace, &args.service)?;
    let endpoints = endpoints
        .iter()
        .map(|argument| parse_endpoint_argument(argument))
        .collect::<Result<Vec<_>>>()?;
    let Some((first, _)) = endpoints.first() else {
        bail!("a service needs at least one endpoint: pass --endpoint name=url");
    };
    let default = default.unwrap_or(first);
    if !endpoints.iter().any(|(endpoint, _)| endpoint == default) {
        bail!("default endpoint `{default}` is not one of the given endpoints");
    }

    let mut file = NamespaceFile::open(paths, &namespace)?;
    if file.model()?.services.contains_key(&name) {
        bail!("service `{}` already exists", qualified(&namespace, &name));
    }
    file.add_service(&name, Some(default), &endpoints)?;
    file.save()?;
    println!("added service `{}`", qualified(&namespace, &name));
    warn_problems(paths);
    Ok(())
}
