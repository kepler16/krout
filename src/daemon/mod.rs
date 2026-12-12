//! The long-running process: wires the proxy, DNS server and agent tunnel
//! together and keeps them in step with the configuration on disk.

mod lifecycle;
mod reload;
mod signals;

use std::fs;
use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;
use tokio::net::TcpListener;
use tracing::{info, warn};

use crate::config::Loader;
use crate::dns::{DnsServer, Responder};
use crate::paths::Paths;
use crate::proxy::Proxy;
use crate::router::RouteTable;
use crate::tunnel::{self, Link};

pub use lifecycle::{Probe, Running, probe, start, stop};

/// Where the daemon listens and what it answers.
#[derive(Debug, Clone)]
pub struct Options {
    /// Addresses the HTTP proxy listens on.
    pub http: Vec<SocketAddr>,
    /// Address the DNS server listens on, over UDP and TCP.
    pub dns: SocketAddr,
    /// Address returned for every name under the TLD.
    pub dns_answer: IpAddr,
    /// Address the docker agent connects to.
    pub tunnel: SocketAddr,
    /// Top-level domain served by the DNS server.
    pub tld: String,
}

pub fn normalize_tld(tld: &str) -> String {
    tld.trim_matches('.').to_ascii_lowercase()
}

/// Runs the daemon until it is told to stop.
pub async fn run(paths: Paths, options: Options) -> Result<()> {
    fs::create_dir_all(paths.conf_d())
        .with_context(|| format!("creating {}", paths.conf_d().display()))?;
    fs::create_dir_all(&paths.state_dir)
        .with_context(|| format!("creating {}", paths.state_dir.display()))?;
    let tld = normalize_tld(&options.tld);

    let mut loader = Loader::default();
    let (config, errors) = loader.load(&paths);
    for error in errors {
        warn!("{error:#}");
    }
    let table = RouteTable::build(&config);
    reload::log_table(&table);

    let link = Link::new();
    let proxy = Proxy::new(table, link.clone(), format!("krout.{tld}"));

    let mut http_listeners = Vec::new();
    for address in &options.http {
        let listener = TcpListener::bind(address)
            .await
            .with_context(|| format!("binding the http proxy on {address}"))?;
        http_listeners.push(listener);
    }
    let (v4, v6) = match options.dns_answer {
        IpAddr::V4(address) => (Some(address), None),
        IpAddr::V6(address) => (None, Some(address)),
    };
    let dns = DnsServer::bind(
        options.dns,
        Responder {
            tlds: vec![tld.clone()],
            v4,
            v6,
            upstreams: Vec::new(),
        },
    )
    .await?;
    let tunnel_listener = TcpListener::bind(options.tunnel)
        .await
        .with_context(|| format!("binding the agent tunnel on {}", options.tunnel))?;

    // The addresses actually bound, which differ from the options when a
    // port was left for the system to pick.
    let http_addresses = http_listeners
        .iter()
        .map(TcpListener::local_addr)
        .collect::<std::io::Result<Vec<_>>>()?;
    let dns_address = dns.local_addr();
    let tunnel_address = tunnel_listener.local_addr()?;

    for listener in http_listeners {
        let proxy = proxy.clone();
        tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((stream, peer)) => {
                        let _ = stream.set_nodelay(true);
                        tokio::spawn(proxy.clone().serve_connection(stream, peer.ip()));
                    }
                    Err(error) => {
                        warn!(%error, "http accept failed");
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        });
    }
    tokio::spawn(dns.run());
    {
        let proxy = proxy.clone();
        tokio::spawn(tunnel::serve(
            tunnel_listener,
            link,
            move |stream, client| {
                tokio::spawn(proxy.clone().serve_connection(stream, client));
            },
        ));
    }

    let _watcher = reload::watch(&paths, proxy, loader, config)?;

    let daemon_file = paths.daemon_file();
    let description = json!({
        "pid": std::process::id(),
        "http": http_addresses,
        "dns": dns_address,
        "tunnel": tunnel_address,
        "tld": tld,
    });
    fs::write(&daemon_file, format!("{description:#}\n"))
        .with_context(|| format!("writing {}", daemon_file.display()))?;

    info!(
        http = ?http_addresses,
        dns = %dns_address,
        tunnel = %tunnel_address,
        tld,
        "krout daemon started"
    );
    signals::shutdown().await;
    info!("shutting down");
    let _ = fs::remove_file(&daemon_file);
    Ok(())
}
