//! Everything that involves docker: the agent that serves containers, the
//! container that runs it, and finding the addresses of other containers.

pub mod agent;
pub mod agent_container;
mod resolver;

use std::process::Command;

use anyhow::{Context, Result, bail};

pub use resolver::{ContainerResolver, EXPIRE_AFTER, LookupFuture, REFRESH_AFTER};

pub(crate) fn docker(args: &[&str]) -> Result<String> {
    let output = Command::new("docker")
        .args(args)
        .output()
        .context("could not run `docker`; is it installed and on PATH?")?;
    if !output.status.success() {
        bail!(
            "`docker {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
