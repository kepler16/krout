use crate::config::{Config, Endpoint, Service, Target, qualified};

#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedRoute {
    pub namespace: String,
    pub name: String,
    pub host: String,
    pub path_prefix: String,
    pub service: String,
    pub endpoint: Option<String>,
    pub target: Result<Target, String>,
}

impl ResolvedRoute {
    pub fn display_path(&self) -> &str {
        if self.path_prefix.is_empty() {
            "/"
        } else {
            &self.path_prefix
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveEndpoint {
    pub name: String,
    pub overridden: bool,
}

/// Picks the endpoint a service currently routes to: state override, then the
/// configured default, then the only endpoint if there is exactly one.
pub fn active_endpoint(
    config: &Config,
    namespace: &str,
    service_name: &str,
    service: &Service,
) -> Result<ActiveEndpoint, String> {
    let key = qualified(namespace, service_name);
    if let Some(state) = config.state.services.get(&key)
        && service.endpoints.contains_key(&state.endpoint)
    {
        return Ok(ActiveEndpoint {
            name: state.endpoint.clone(),
            overridden: true,
        });
    }
    if let Some(default) = &service.default_endpoint {
        if service.endpoints.contains_key(default) {
            return Ok(ActiveEndpoint {
                name: default.clone(),
                overridden: false,
            });
        }
        return Err(format!(
            "service `{key}` has default_endpoint `{default}` but no such endpoint"
        ));
    }
    let mut names = service.endpoints.keys();
    match (names.next(), names.next()) {
        (Some(only), None) => Ok(ActiveEndpoint {
            name: only.clone(),
            overridden: false,
        }),
        (None, _) => Err(format!("service `{key}` has no endpoints")),
        (Some(_), Some(_)) => Err(format!(
            "service `{key}` has several endpoints but no default_endpoint"
        )),
    }
}

pub(super) fn resolve_target(
    config: &Config,
    namespace: &str,
    service_name: &str,
    pinned: Option<&str>,
) -> (Option<String>, Result<Target, String>) {
    let key = qualified(namespace, service_name);
    let Some(service) = config
        .namespaces
        .get(namespace)
        .and_then(|ns| ns.services.get(service_name))
    else {
        return (None, Err(format!("service `{key}` is not defined")));
    };
    let endpoint_name = match pinned {
        Some(name) => name.to_string(),
        None => match active_endpoint(config, namespace, service_name, service) {
            Ok(active) => active.name,
            Err(error) => {
                return (None, Err(error));
            }
        },
    };
    let Some(endpoint) = service.endpoints.get(&endpoint_name) else {
        let error = format!("service `{key}` has no endpoint `{endpoint_name}`");
        return (Some(endpoint_name), Err(error));
    };
    let target = parse_endpoint(endpoint);
    (Some(endpoint_name), target)
}

fn parse_endpoint(endpoint: &Endpoint) -> Result<Target, String> {
    Target::parse(endpoint).map_err(|error| error.to_string())
}
