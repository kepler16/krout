use anyhow::{Result, anyhow, bail};
use http::Uri;

use super::model::Endpoint;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    Http,
    Https,
    H2c,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub protocol: Protocol,
    /// The host is a container name, reached through the docker agent.
    pub container: bool,
    pub host: String,
    pub port: u16,
    pub base_path: String,
    pub preserve_host: bool,
    pub url: String,
}

impl Target {
    pub fn parse(endpoint: &Endpoint) -> Result<Target> {
        let url = endpoint.url();
        let uri: Uri = url
            .parse()
            .map_err(|error| anyhow!("invalid endpoint url `{url}`: {error}"))?;
        let (protocol, container) = match uri.scheme_str() {
            Some("http") => (Protocol::Http, false),
            Some("https") => (Protocol::Https, false),
            Some("h2c") => (Protocol::H2c, false),
            Some("container" | "container+http") => (Protocol::Http, true),
            Some("container+h2c") => (Protocol::H2c, true),
            Some(other) => {
                bail!(
                    "unsupported scheme `{other}` in `{url}` (expected http, https, h2c, \
                     container, container+http or container+h2c)"
                )
            }
            None => {
                bail!("endpoint url `{url}` has no scheme")
            }
        };
        let host = uri
            .host()
            .filter(|host| !host.is_empty())
            .ok_or_else(|| anyhow!("endpoint url `{url}` has no host"))?
            .to_string();
        let port = uri.port_u16().unwrap_or(match protocol {
            Protocol::Https => 443,
            Protocol::Http | Protocol::H2c => 80,
        });
        if uri.query().is_some() {
            bail!("endpoint url `{url}` must not contain a query string");
        }
        Ok(Target {
            protocol,
            container,
            host,
            port,
            base_path: uri.path().trim_end_matches('/').to_string(),
            preserve_host: endpoint.preserve_host(),
            url: url.to_string(),
        })
    }
}
