use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::edit::write_atomic;
use crate::paths::Paths;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub services: BTreeMap<String, ServiceState>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceState {
    pub endpoint: String,
}

pub fn load_state(path: &Path) -> Result<State> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(State::default());
        }
        Err(error) => {
            return Err(error).with_context(|| format!("reading {}", path.display()));
        }
    };
    toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn update_state(paths: &Paths, update: impl FnOnce(&mut State)) -> Result<()> {
    let path = paths.state_file();
    let mut state = load_state(&path)?;
    let before = state.clone();
    update(&mut state);
    if state == before {
        return Ok(());
    }
    write_atomic(&path, &toml::to_string(&state)?)
}
