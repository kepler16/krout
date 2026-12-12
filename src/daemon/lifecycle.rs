use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::paths::Paths;

/// What a daemon wrote about itself, confirmed by the daemon answering.
pub struct Running {
    pub pid: u32,
    pub description: serde_json::Value,
    pub status: serde_json::Value,
}

pub enum Probe {
    Stopped,
    /// The daemon file exists but no daemon with that pid answers.
    Unresponsive,
    Running(Running),
}

fn query(address: SocketAddr, tld: &str) -> Result<serde_json::Value> {
    let address = match address.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => {
            SocketAddr::new(Ipv4Addr::LOCALHOST.into(), address.port())
        }
        IpAddr::V6(ip) if ip.is_unspecified() => {
            SocketAddr::new(Ipv6Addr::LOCALHOST.into(), address.port())
        }
        _ => address,
    };
    let timeout = Duration::from_secs(2);
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    write!(
        stream,
        "GET / HTTP/1.1\r\nHost: krout.{tld}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    let (_, body) = response
        .split_once("\r\n\r\n")
        .context("malformed response from the daemon")?;
    Ok(serde_json::from_str(body)?)
}

/// Finds the running daemon. The pid in the daemon file is only trusted when
/// the daemon itself confirms it, since a stale file may name an unrelated
/// process by now.
pub fn probe(paths: &Paths) -> Probe {
    let description = fs::read_to_string(paths.daemon_file())
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
    let Some(description) = description else {
        return Probe::Stopped;
    };
    let status = description["http"][0]
        .as_str()
        .and_then(|address| address.parse::<SocketAddr>().ok())
        .and_then(|address| query(address, description["tld"].as_str().unwrap_or("test")).ok());
    match (description["pid"].as_u64(), status) {
        (Some(pid), Some(status)) if status["pid"].as_u64() == Some(pid) => {
            Probe::Running(Running {
                pid: pid as u32,
                description,
                status,
            })
        }
        _ => Probe::Unresponsive,
    }
}

fn log_tail(paths: &Paths) -> String {
    let text = fs::read_to_string(paths.daemon_log()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(5)..].join("\n")
}

/// Starts the daemon in the background by running this executable with
/// `arguments`, and waits until the daemon answers.
pub fn start(paths: &Paths, arguments: &[String]) -> Result<()> {
    if let Probe::Running(running) = probe(paths) {
        bail!("the daemon is already running (pid {})", running.pid);
    }
    fs::create_dir_all(&paths.state_dir)
        .with_context(|| format!("creating {}", paths.state_dir.display()))?;
    let log_path = paths.daemon_log();
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .with_context(|| format!("opening {}", log_path.display()))?;

    let mut child = Command::new(std::env::current_exe()?)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        // Its own process group keeps a Ctrl-C in this terminal away from it.
        .process_group(0)
        .spawn()
        .context("starting the daemon")?;

    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if let Some(status) = child.try_wait()? {
            bail!(
                "the daemon exited at startup ({status}); the end of {}:\n{}",
                log_path.display(),
                log_tail(paths)
            );
        }
        if let Probe::Running(running) = probe(paths)
            && running.pid == child.id()
        {
            println!("started the daemon (pid {})", running.pid);
            println!("  log  {}", log_path.display());
            return Ok(());
        }
    }
    bail!(
        "the daemon (pid {}) did not answer within 5 seconds; see {}",
        child.id(),
        log_path.display()
    );
}

pub fn stop(paths: &Paths) -> Result<()> {
    let running = match probe(paths) {
        Probe::Stopped => {
            println!("the daemon is not running");
            return Ok(());
        }
        Probe::Unresponsive => {
            bail!(
                "{} exists but no daemon answers; remove it if the daemon is gone",
                paths.daemon_file().display()
            );
        }
        Probe::Running(running) => running,
    };
    let signalled = Command::new("kill")
        .args(["-TERM", &running.pid.to_string()])
        .status()
        .context("running `kill`")?;
    if !signalled.success() {
        bail!("could not signal the daemon (pid {})", running.pid);
    }
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(100));
        if !matches!(probe(paths), Probe::Running(_)) {
            println!("stopped the daemon (pid {})", running.pid);
            return Ok(());
        }
    }
    bail!(
        "the daemon (pid {}) is still running after 5 seconds",
        running.pid
    );
}
