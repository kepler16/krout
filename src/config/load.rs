use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use super::model::{Config, Namespace};
use super::names::validate_name;
use super::state::{State, load_state};
use crate::paths::Paths;

fn namespace_files(conf_d: &Path) -> Result<Vec<(String, PathBuf)>> {
    let entries = match fs::read_dir(conf_d) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(error) => {
            return Err(error).with_context(|| format!("reading {}", conf_d.display()));
        }
    };
    let mut files = Vec::new();
    for entry in entries {
        let path = entry?.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("toml") {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if validate_name("namespace", stem).is_err() {
            continue;
        }
        files.push((stem.to_string(), path));
    }
    files.sort();
    Ok(files)
}

pub fn load_namespace(path: &Path) -> Result<Namespace> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    parse_namespace(&text).with_context(|| format!("parsing {}", path.display()))
}

pub fn parse_namespace(text: &str) -> Result<Namespace> {
    let namespace: Namespace = toml::from_str(text)?;
    for name in namespace.services.keys() {
        validate_name("service", name)?;
    }
    for name in namespace.routes.keys() {
        validate_name("route", name)?;
    }
    for (service_name, service) in &namespace.services {
        for name in service.endpoints.keys() {
            validate_name("endpoint", name)
                .with_context(|| format!("in service `{service_name}`"))?;
        }
    }
    Ok(namespace)
}

/// Reads every namespace file on its own, so one invalid file does not hide
/// the others.
pub fn load_namespaces(paths: &Paths) -> Result<Vec<(String, Result<Namespace>)>> {
    let files = namespace_files(&paths.conf_d())?;
    Ok(files
        .into_iter()
        .map(|(name, path)| (name, load_namespace(&path)))
        .collect())
}

/// Loads every namespace and the state file, failing on the first invalid file.
pub fn load(paths: &Paths) -> Result<Config> {
    let mut config = Config::default();
    for (name, path) in namespace_files(&paths.conf_d())? {
        config.namespaces.insert(name, load_namespace(&path)?);
    }
    config.state = load_state(&paths.state_file())?;
    Ok(config)
}

/// Keeps serving the last good version of a file while its current contents are invalid.
#[derive(Default)]
pub struct Loader {
    namespaces: BTreeMap<String, Namespace>,
    state: State,
}

impl Loader {
    pub fn load(&mut self, paths: &Paths) -> (Config, Vec<anyhow::Error>) {
        let mut errors = Vec::new();
        let mut namespaces = BTreeMap::new();
        match namespace_files(&paths.conf_d()) {
            Ok(files) => {
                for (name, path) in files {
                    match load_namespace(&path) {
                        Ok(namespace) => {
                            namespaces.insert(name, namespace);
                        }
                        Err(error) => {
                            if let Some(previous) = self.namespaces.get(&name) {
                                namespaces.insert(name, previous.clone());
                            }
                            errors.push(error);
                        }
                    }
                }
            }
            Err(error) => {
                namespaces = self.namespaces.clone();
                errors.push(error);
            }
        }
        match load_state(&paths.state_file()) {
            Ok(state) => {
                self.state = state;
            }
            Err(error) => {
                errors.push(error);
            }
        }
        self.namespaces = namespaces;
        let config = Config {
            namespaces: self.namespaces.clone(),
            state: self.state.clone(),
        };
        (config, errors)
    }
}
