//! Turns the configuration into routing decisions.

mod host;
mod resolve;

use std::collections::HashMap;
use std::sync::Arc;

use crate::config::{Config, qualified};

pub use host::{check_host, normalize_host, normalize_path_prefix};
pub use resolve::{ActiveEndpoint, ResolvedRoute, active_endpoint};

use host::{HostPattern, parse_host_pattern, path_matches};
use resolve::resolve_target;

#[derive(Debug, Default)]
pub struct RouteTable {
    exact: HashMap<String, Vec<Arc<ResolvedRoute>>>,
    wildcard: Vec<(String, Vec<Arc<ResolvedRoute>>)>,
    routes: Vec<Arc<ResolvedRoute>>,
    problems: Vec<String>,
}

impl RouteTable {
    pub fn build(config: &Config) -> RouteTable {
        let mut table = RouteTable::default();
        let mut wildcard: HashMap<String, Vec<Arc<ResolvedRoute>>> = HashMap::new();

        for (key, state) in &config.state.services {
            let service = key
                .split_once('/')
                .and_then(|(namespace, name)| config.namespaces.get(namespace)?.services.get(name));
            match service {
                Some(service) if service.endpoints.contains_key(&state.endpoint) => {}
                Some(_) => {
                    table.problems.push(format!(
                        "service `{key}` is switched to endpoint `{}` which no longer exists; using its default",
                        state.endpoint
                    ));
                }
                None => {}
            }
        }

        for (namespace_name, namespace) in &config.namespaces {
            for (route_name, route) in &namespace.routes {
                let subject = qualified(namespace_name, route_name);
                let pattern = match parse_host_pattern(&route.host) {
                    Ok(pattern) => pattern,
                    Err(error) => {
                        table.problems.push(format!("route `{subject}`: {error}"));
                        continue;
                    }
                };
                let path_prefix = match normalize_path_prefix(route.path_prefix.as_deref()) {
                    Ok(prefix) => prefix,
                    Err(error) => {
                        table.problems.push(format!("route `{subject}`: {error}"));
                        continue;
                    }
                };

                let (endpoint, target) = resolve_target(
                    config,
                    namespace_name,
                    &route.service,
                    route.endpoint.as_deref(),
                );
                if let Err(error) = &target {
                    table.problems.push(format!("route `{subject}`: {error}"));
                }

                let (host, bucket) = match &pattern {
                    HostPattern::Exact(host) => {
                        (host.clone(), table.exact.entry(host.clone()).or_default())
                    }
                    HostPattern::Wildcard(suffix) => (
                        format!("*{suffix}"),
                        wildcard.entry(suffix.clone()).or_default(),
                    ),
                };
                if let Some(existing) = bucket.iter().find(|r| r.path_prefix == path_prefix) {
                    table.problems.push(format!(
                        "route `{subject}` duplicates host and path of `{}` and is ignored",
                        qualified(&existing.namespace, &existing.name)
                    ));
                    continue;
                }
                let resolved = Arc::new(ResolvedRoute {
                    namespace: namespace_name.clone(),
                    name: route_name.clone(),
                    host,
                    path_prefix,
                    service: route.service.clone(),
                    endpoint,
                    target,
                });
                bucket.push(resolved.clone());
                table.routes.push(resolved);
            }
        }

        for routes in table.exact.values_mut() {
            routes.sort_by_key(|route| std::cmp::Reverse(route.path_prefix.len()));
        }
        table.wildcard = wildcard.into_iter().collect();
        for (_, routes) in &mut table.wildcard {
            routes.sort_by_key(|route| std::cmp::Reverse(route.path_prefix.len()));
        }
        table
            .wildcard
            .sort_by(|(a, _), (b, _)| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
        table
            .routes
            .sort_by(|a, b| (&a.host, &a.path_prefix).cmp(&(&b.host, &b.path_prefix)));
        table
    }

    /// Exact hosts win over wildcards, longer wildcard suffixes over shorter
    /// ones, and within a host the longest matching path prefix wins.
    pub fn lookup(&self, host: &str, path: &str) -> Option<&Arc<ResolvedRoute>> {
        let host = normalize_host(host);
        let find = |routes: &'_ [Arc<ResolvedRoute>]| -> Option<usize> {
            routes
                .iter()
                .position(|route| path_matches(&route.path_prefix, path))
        };
        if let Some(routes) = self.exact.get(&host)
            && let Some(index) = find(routes)
        {
            return routes.get(index);
        }
        for (suffix, routes) in &self.wildcard {
            if host.len() > suffix.len()
                && host.ends_with(suffix.as_str())
                && let Some(index) = find(routes)
            {
                return routes.get(index);
            }
        }
        None
    }

    pub fn routes(&self) -> &[Arc<ResolvedRoute>] {
        &self.routes
    }

    pub fn problems(&self) -> &[String] {
        &self.problems
    }
}
