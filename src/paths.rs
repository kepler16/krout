use std::env;
use std::path::PathBuf;

use anyhow::{Context, Result};

#[derive(Debug, Clone)]
pub struct Paths {
    pub config_dir: PathBuf,
    pub state_dir: PathBuf,
}

impl Paths {
    pub fn resolve(config_dir: Option<PathBuf>, state_dir: Option<PathBuf>) -> Result<Paths> {
        let config_dir = match config_dir {
            Some(dir) => dir,
            None => xdg_dir("XDG_CONFIG_HOME", ".config")?.join("krout"),
        };
        let state_dir = match state_dir {
            Some(dir) => dir,
            None => xdg_dir("XDG_STATE_HOME", ".local/state")?.join("krout"),
        };
        Ok(Paths {
            config_dir,
            state_dir,
        })
    }

    pub fn conf_d(&self) -> PathBuf {
        self.config_dir.join("conf.d")
    }

    pub fn namespace_file(&self, namespace: &str) -> PathBuf {
        self.conf_d().join(format!("{namespace}.toml"))
    }

    pub fn state_file(&self) -> PathBuf {
        self.state_dir.join("state.toml")
    }

    pub fn daemon_file(&self) -> PathBuf {
        self.state_dir.join("daemon.json")
    }

    pub fn daemon_log(&self) -> PathBuf {
        self.state_dir.join("daemon.log")
    }
}

fn xdg_dir(variable: &str, home_relative: &str) -> Result<PathBuf> {
    if let Some(dir) = env::var_os(variable).filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    let home = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .context("HOME is not set; pass --config-dir and --state-dir")?;
    Ok(PathBuf::from(home).join(home_relative))
}
