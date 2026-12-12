pub fn normalize_host(host: &str) -> String {
    let host = host.trim();
    let without_port = if host.starts_with('[') {
        match host.find(']') {
            Some(end) => &host[..=end],
            None => host,
        }
    } else {
        match host.rsplit_once(':') {
            Some((name, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => {
                name
            }
            _ => host,
        }
    };
    without_port.trim_end_matches('.').to_ascii_lowercase()
}

pub fn normalize_path_prefix(prefix: Option<&str>) -> Result<String, String> {
    let prefix = prefix.unwrap_or("/");
    if !prefix.starts_with('/') {
        return Err(format!("path_prefix `{prefix}` must start with `/`"));
    }
    Ok(prefix.trim_end_matches('/').to_string())
}

pub(super) fn path_matches(prefix: &str, path: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    match path.strip_prefix(prefix) {
        Some(rest) => rest.is_empty() || rest.starts_with('/'),
        None => false,
    }
}

pub(super) enum HostPattern {
    Exact(String),
    /// Holds the suffix including its leading dot, so `*.api.test` is `.api.test`.
    Wildcard(String),
}

pub(super) fn parse_host_pattern(host: &str) -> Result<HostPattern, String> {
    let host = normalize_host(host);
    if host.is_empty() {
        return Err("host is empty".to_string());
    }
    match host.strip_prefix("*.") {
        Some(rest) if !rest.is_empty() && !rest.contains('*') => {
            Ok(HostPattern::Wildcard(format!(".{rest}")))
        }
        None if !host.contains('*') => Ok(HostPattern::Exact(host)),
        _ => Err(format!(
            "host `{host}` is not valid: a wildcard is only allowed as a leading `*.`"
        )),
    }
}

pub fn check_host(host: &str) -> Result<(), String> {
    parse_host_pattern(host).map(|_| ())
}
