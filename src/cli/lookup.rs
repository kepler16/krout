//! Finding what a command was pointed at.

use anyhow::{Result, anyhow, bail};

use crate::config::{self, Config, Service, qualified, validate_name};

pub(super) fn checked(kind: &str, namespace: &str, name: &str) -> Result<(String, String)> {
    if name.contains('/') {
        bail!(
            "invalid {kind} name `{name}`: select the namespace with --namespace, not a `/` prefix"
        );
    }
    validate_name("namespace", namespace)?;
    validate_name(kind, name)?;
    Ok((namespace.to_string(), name.to_string()))
}

/// Every namespace, or only the one asked for.
pub(super) fn selected<'a>(
    config: &'a Config,
    namespace: Option<&str>,
) -> Result<Vec<(&'a String, &'a config::Namespace)>> {
    if let Some(namespace) = namespace {
        validate_name("namespace", namespace)?;
    }
    Ok(config
        .namespaces
        .iter()
        .filter(|(name, _)| namespace.is_none_or(|wanted| wanted == name.as_str()))
        .collect())
}

pub(super) fn find_service<'a>(
    config: &'a Config,
    namespace: &str,
    name: &str,
) -> Result<&'a Service> {
    config
        .namespaces
        .get(namespace)
        .and_then(|ns| ns.services.get(name))
        .ok_or_else(|| anyhow!("service `{}` does not exist", qualified(namespace, name)))
}

pub(super) fn endpoint_names(service: &Service) -> String {
    service
        .endpoints
        .keys()
        .cloned()
        .collect::<Vec<_>>()
        .join(", ")
}
