//! The process that runs inside the agent container.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use tokio::net::TcpListener;
use tracing::{info, warn};

use crate::daemon::normalize_tld;
use crate::dns::{DnsServer, Responder, resolv_conf_upstreams};
use crate::tunnel::{self, AgentInfo};

#[derive(Debug, Clone)]
pub struct Options {
    /// Address containers can reach, normally the gateway of docker's default bridge.
    pub bind: IpAddr,
    /// Port containers send HTTP requests to.
    pub http_port: u16,
    /// Port containers send DNS queries to.
    pub dns_port: u16,
    /// Tunnel address of the krout daemon.
    pub daemon: String,
    /// DNS servers for names outside the TLD. When empty, the nameservers in
    /// /etc/resolv.conf are used.
    pub upstreams: Vec<SocketAddr>,
    /// Top-level domain answered with the bind address.
    pub tld: String,
}

/// Serves DNS and relays HTTP for containers until the process is stopped.
pub async fn run(options: Options) -> Result<()> {
    let dns_address = SocketAddr::new(options.bind, options.dns_port);
    let upstreams = if options.upstreams.is_empty() {
        resolv_conf_upstreams("/etc/resolv.conf", options.bind)
    } else {
        options.upstreams.clone()
    };

    if upstreams.contains(&dns_address) {
        bail!("upstream {dns_address} is this agent; forwarding to it would loop");
    }
    if upstreams.is_empty() {
        bail!(
            "no upstream DNS server found in /etc/resolv.conf other than this agent; pass --upstream"
        );
    }

    let (v4, v6) = match options.bind {
        IpAddr::V4(address) => (Some(address), None),
        IpAddr::V6(address) => (None, Some(address)),
    };
    let dns = DnsServer::bind(
        dns_address,
        Responder {
            tlds: vec![normalize_tld(&options.tld)],
            v4,
            v6,
            upstreams: upstreams.clone(),
        },
    )
    .await?;
    let http_address = SocketAddr::new(options.bind, options.http_port);
    let http = TcpListener::bind(http_address)
        .await
        .with_context(|| format!("binding the http relay on {http_address}"))?;

    let daemon: Arc<str> = options.daemon.as_str().into();
    tokio::spawn(dns.run());
    tokio::spawn(tunnel::connect(
        options.daemon.clone(),
        AgentInfo {
            dns: dns_address,
            http: http_address,
        },
    ));
    info!(
        http = %http_address,
        dns = %dns_address,
        ?upstreams,
        daemon = options.daemon,
        "krout docker agent started"
    );

    loop {
        match http.accept().await {
            Ok((stream, peer)) => {
                let _ = stream.set_nodelay(true);
                tokio::spawn(tunnel::relay_http(stream, peer.ip(), daemon.clone()));
            }
            Err(error) => {
                warn!(%error, "http accept failed");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}
