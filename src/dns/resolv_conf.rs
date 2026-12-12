use std::fs;
use std::net::{IpAddr, SocketAddr};

use anyhow::{Context, Result};

/// Reads the nameservers of a resolv.conf, skipping `exclude` so a server
/// never forwards to itself.
pub fn resolv_conf_upstreams(path: &str, exclude: IpAddr) -> Vec<SocketAddr> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_resolv_conf(&text, exclude)
}

fn parse_resolv_conf(text: &str, exclude: IpAddr) -> Vec<SocketAddr> {
    text.lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            if words.next()? != "nameserver" {
                return None;
            }
            words.next()?.parse::<IpAddr>().ok()
        })
        .filter(|address| *address != exclude)
        .map(|address| SocketAddr::new(address, 53))
        .collect()
}

pub fn parse_upstream(value: &str) -> Result<SocketAddr> {
    if let Ok(address) = value.parse::<SocketAddr>() {
        return Ok(address);
    }
    let address: IpAddr = value
        .parse()
        .with_context(|| format!("invalid dns upstream `{value}` (expected ip or ip:port)"))?;
    Ok(SocketAddr::new(address, 53))
}
