use anyhow::Result;
use serde_json::json;

use crate::cli::output::print_json;
use crate::config;
use crate::daemon::{self, Probe};
use crate::paths::Paths;
use crate::router::RouteTable;

#[derive(clap::Args)]
pub struct Args {
    /// Print JSON
    #[arg(long)]
    json: bool,
}

pub fn run(paths: &Paths, args: Args) -> Result<()> {
    let json = args.json;
    let (counts, problems) = match config::load(paths) {
        Ok(config) => {
            let table = RouteTable::build(&config);
            let services: usize = config.namespaces.values().map(|ns| ns.services.len()).sum();
            (
                Some((table.routes().len(), services, config.namespaces.len())),
                table.problems().to_vec(),
            )
        }
        Err(error) => (None, vec![format!("{error:#}")]),
    };
    let probe = daemon::probe(paths);

    if json {
        let (daemon, agent) = match &probe {
            Probe::Running(running) => (
                json!({
                    "state": "running",
                    "pid": running.pid,
                    "http": running.description["http"],
                    "dns": running.description["dns"],
                    "tunnel": running.description["tunnel"],
                    "tld": running.description["tld"],
                }),
                json!({
                    "connected": running.status["agent_connected"],
                    "dns": running.status["agent_dns"],
                    "http": running.status["agent_http"],
                }),
            ),
            Probe::Unresponsive => (
                json!({ "state": "unresponsive" }),
                json!({ "connected": false, "dns": null, "http": null }),
            ),
            Probe::Stopped => (
                json!({ "state": "stopped" }),
                json!({ "connected": false, "dns": null, "http": null }),
            ),
        };
        print_json(&json!({
            "config_dir": paths.conf_d(),
            "state_file": paths.state_file(),
            "routes": counts.map(|(routes, _, _)| routes),
            "services": counts.map(|(_, services, _)| services),
            "namespaces": counts.map(|(_, _, namespaces)| namespaces),
            "problems": problems,
            "daemon": daemon,
            "agent": agent,
        }));
        return Ok(());
    }

    println!("config   {}", paths.conf_d().display());
    println!("state    {}", paths.state_file().display());
    if let Some((routes, services, namespaces)) = counts {
        println!("defined  {routes} routes, {services} services, {namespaces} namespaces");
    }
    for problem in &problems {
        println!("problem  {problem}");
    }
    match &probe {
        Probe::Stopped => {
            println!("daemon   not running");
        }
        Probe::Unresponsive => {
            println!(
                "daemon   not responding (stale {})",
                paths.daemon_file().display()
            );
        }
        Probe::Running(running) => {
            println!(
                "daemon   running (pid {}), http {}, dns {}",
                running.pid,
                running.description["http"][0].as_str().unwrap_or("?"),
                running.description["dns"].as_str().unwrap_or("?"),
            );
            let connected = running.status["agent_connected"].as_bool().unwrap_or(false);
            match (connected, running.status["agent_dns"].as_str()) {
                (true, Some(dns)) => {
                    let http = running.status["agent_http"].as_str().unwrap_or("?");
                    println!("agent    connected, dns {dns}, http {http}");
                }
                (true, None) => {
                    println!("agent    connected");
                }
                (false, _) => {
                    println!("agent    not connected");
                }
            }
        }
    }
    Ok(())
}
