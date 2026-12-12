//! Starting and removing the container that runs the agent.

use std::net::{IpAddr, SocketAddr};
use std::process::Command;
use std::time::Duration;

use anyhow::{Result, anyhow, bail};

use super::docker;
use crate::dns::{parse_upstream, resolv_conf_upstreams};
use crate::paths::Paths;

const DEFAULT_TUNNEL_PORT: u16 = 7980;
const AGENT_IMAGE_REPOSITORY: &str = "ghcr.io/kepler16/krout";
const STARTUP_GRACE: Duration = Duration::from_secs(1);

#[derive(Debug, Clone)]
pub struct EnableOptions {
    /// Image with the krout binary as its entrypoint. Defaults to the
    /// published image for this version of krout.
    pub image: Option<String>,
    /// Name of the agent container.
    pub name: String,
    /// Address the agent binds. Defaults to the gateway of docker's default bridge.
    pub bind: Option<IpAddr>,
    /// Tunnel address of the krout daemon as seen from the agent.
    pub daemon: Option<String>,
    /// DNS servers the agent forwards other names to, as ip or ip:port.
    /// Defaults to this host's nameservers on Linux.
    pub upstreams: Vec<String>,
    pub http_port: u16,
    pub dns_port: u16,
    pub tld: String,
}

fn default_bridge_gateway() -> Result<IpAddr> {
    let output = docker(&[
        "network",
        "inspect",
        "bridge",
        "--format",
        "{{range .IPAM.Config}}{{.Gateway}} {{end}}",
    ])?;
    output
        .split_whitespace()
        .find_map(|word| word.parse::<IpAddr>().ok())
        .ok_or_else(|| anyhow!("docker's default bridge network has no gateway; pass --bind"))
}

fn tunnel_port(paths: &Paths) -> u16 {
    std::fs::read_to_string(paths.daemon_file())
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value["tunnel"].as_str()?.parse::<SocketAddr>().ok())
        .map(|address| address.port())
        .unwrap_or(DEFAULT_TUNNEL_PORT)
}

/// The published agent image built from the same version as this binary.
pub fn default_image() -> String {
    format!("{AGENT_IMAGE_REPOSITORY}:{}", crate::VERSION)
}

/// The DNS servers to hand to the agent, or none to let it use its own
/// /etc/resolv.conf.
fn agent_upstreams(explicit: &[String], bind: IpAddr) -> Result<Vec<String>> {
    if !explicit.is_empty() {
        for upstream in explicit {
            parse_upstream(upstream)?;
        }
        return Ok(explicit.to_vec());
    }
    // On Linux the agent shares this host's network namespace, so it can use
    // the host's resolvers directly. Its own resolv.conf is no use once
    // docker is configured to point every container at the agent.
    if !cfg!(target_os = "linux") {
        return Ok(Vec::new());
    }
    let upstreams = resolv_conf_upstreams("/etc/resolv.conf", bind);
    if upstreams.is_empty() {
        bail!("no DNS server found in /etc/resolv.conf to forward to; pass --upstream");
    }
    Ok(upstreams
        .iter()
        .map(|address| address.to_string())
        .collect())
}

/// A container that exits at startup would restart forever without anyone
/// noticing, so check that the agent stays up.
fn ensure_agent_started(name: &str) -> Result<()> {
    std::thread::sleep(STARTUP_GRACE);
    let state = docker(&[
        "inspect",
        "--format",
        "{{.State.Status}} {{.RestartCount}}",
        name,
    ])?;
    if state == "running 0" {
        return Ok(());
    }
    let logs = Command::new("docker")
        .args(["logs", "--tail", "5", name])
        .output()
        .map(|output| String::from_utf8_lossy(&output.stderr).trim().to_string())
        .unwrap_or_default();
    let _ = docker(&["rm", "--force", name]);
    bail!("the agent container did not stay up and was removed; its last output:\n{logs}");
}

pub fn enable(paths: &Paths, options: EnableOptions) -> Result<()> {
    let bind = match options.bind {
        Some(bind) => bind,
        None => default_bridge_gateway()?,
    };
    let upstreams = agent_upstreams(&options.upstreams, bind)?;
    let image = options.image.unwrap_or_else(default_image);
    // Docker on macOS runs in a VM, so the host's loopback is only reachable
    // through the host gateway.
    let through_host_gateway = cfg!(target_os = "macos");
    let daemon = options.daemon.unwrap_or_else(|| {
        let host = if through_host_gateway {
            "host.docker.internal"
        } else {
            "127.0.0.1"
        };
        format!("{host}:{}", tunnel_port(paths))
    });

    let bind_text = bind.to_string();
    let http_port = options.http_port.to_string();
    let dns_port = options.dns_port.to_string();
    let mut command: Vec<&str> = vec![
        "run",
        "--detach",
        "--name",
        &options.name,
        "--restart",
        "always",
        "--network",
        "host",
    ];
    if through_host_gateway {
        command.extend(["--add-host", "host.docker.internal:host-gateway"]);
    }
    command.extend([
        image.as_str(),
        "docker",
        "agent",
        "--bind",
        &bind_text,
        "--http-port",
        &http_port,
        "--dns-port",
        &dns_port,
        "--daemon",
        &daemon,
        "--tld",
        &options.tld,
    ]);
    for upstream in &upstreams {
        command.extend(["--upstream", upstream.as_str()]);
    }

    let _ = docker(&["rm", "--force", &options.name]);
    docker(&command)?;
    ensure_agent_started(&options.name)?;
    println!("started agent container `{}`", options.name);
    println!("  image          {image}");
    println!("  http           {bind}:{}", options.http_port);
    println!("  dns            {bind}:{}", options.dns_port);
    if upstreams.is_empty() {
        println!("  dns upstream   from the container's /etc/resolv.conf");
    } else {
        println!("  dns upstream   {}", upstreams.join(", "));
    }
    println!("  daemon tunnel  {daemon}");
    println!();
    println!("point containers at it with `--dns {bind}` (compose: `dns: [{bind}]`),");
    println!("or set it for every container in docker's daemon configuration.");
    Ok(())
}

pub fn disable(name: &str) -> Result<()> {
    docker(&["rm", "--force", name])?;
    println!("removed agent container `{name}`");
    Ok(())
}
