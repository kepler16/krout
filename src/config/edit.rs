use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow};
use toml_edit::{DocumentMut, InlineTable, Item, Table, TableLike, value};

use super::load::parse_namespace;
use super::model::Namespace;
use crate::paths::Paths;

pub struct EndpointSpec {
    pub url: String,
    pub preserve_host: bool,
}

impl EndpointSpec {
    fn to_item(&self) -> Item {
        if self.preserve_host {
            return value(self.url.as_str());
        }
        let mut table = InlineTable::new();
        table.insert("url", self.url.as_str().into());
        table.insert("preserve_host", false.into());
        value(table)
    }
}

pub struct RouteSpec {
    pub host: String,
    pub path_prefix: Option<String>,
    pub service: String,
    pub endpoint: Option<String>,
}

/// A namespace file edited in place, so comments and layout written by hand
/// survive the command line.
pub struct NamespaceFile {
    path: PathBuf,
    document: DocumentMut,
}

impl NamespaceFile {
    pub fn open(paths: &Paths, namespace: &str) -> Result<NamespaceFile> {
        let path = paths.namespace_file(namespace);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            Err(error) => {
                return Err(error).with_context(|| format!("reading {}", path.display()));
            }
        };
        let document = text
            .parse::<DocumentMut>()
            .with_context(|| format!("parsing {}", path.display()))?;
        Ok(NamespaceFile { path, document })
    }

    pub fn model(&self) -> Result<Namespace> {
        parse_namespace(&self.document.to_string())
            .with_context(|| format!("parsing {}", self.path.display()))
    }

    pub fn save(&self) -> Result<()> {
        let text = self.document.to_string();
        parse_namespace(&text).context("the edit would produce an invalid file")?;
        write_atomic(&self.path, &text)
    }

    fn section(&mut self, key: &str) -> Result<&mut dyn TableLike> {
        let mut implicit = Table::new();
        implicit.set_implicit(true);
        self.document
            .entry(key)
            .or_insert(Item::Table(implicit))
            .as_table_like_mut()
            .ok_or_else(|| anyhow!("`{key}` is not a table"))
    }

    fn service(&mut self, name: &str) -> Result<&mut dyn TableLike> {
        self.section("services")?
            .get_mut(name)
            .and_then(Item::as_table_like_mut)
            .ok_or_else(|| anyhow!("service `{name}` is not a table"))
    }

    fn endpoints(&mut self, service: &str) -> Result<&mut dyn TableLike> {
        let service = self.service(service)?;
        if !service.contains_key("endpoints") {
            service.insert("endpoints", Item::Table(Table::new()));
        }
        service
            .get_mut("endpoints")
            .and_then(Item::as_table_like_mut)
            .ok_or_else(|| anyhow!("`endpoints` is not a table"))
    }

    pub fn add_service(
        &mut self,
        name: &str,
        default_endpoint: Option<&str>,
        endpoints: &[(String, EndpointSpec)],
    ) -> Result<()> {
        let mut service = Table::new();
        if let Some(default_endpoint) = default_endpoint {
            service.insert("default_endpoint", value(default_endpoint));
        }
        let mut table = Table::new();
        for (endpoint_name, spec) in endpoints {
            table.insert(endpoint_name, spec.to_item());
        }
        service.insert("endpoints", Item::Table(table));
        self.section("services")?.insert(name, Item::Table(service));
        Ok(())
    }

    pub fn remove_service(&mut self, name: &str) -> Result<()> {
        self.section("services")?.remove(name);
        Ok(())
    }

    pub fn set_endpoint(&mut self, service: &str, name: &str, spec: &EndpointSpec) -> Result<()> {
        self.endpoints(service)?.insert(name, spec.to_item());
        Ok(())
    }

    pub fn remove_endpoint(&mut self, service: &str, name: &str) -> Result<()> {
        self.endpoints(service)?.remove(name);
        Ok(())
    }

    pub fn clear_default_endpoint(&mut self, service: &str) -> Result<()> {
        self.service(service)?.remove("default_endpoint");
        Ok(())
    }

    pub fn add_route(&mut self, name: &str, spec: &RouteSpec) -> Result<()> {
        let mut route = Table::new();
        route.insert("host", value(spec.host.as_str()));
        if let Some(path_prefix) = &spec.path_prefix {
            route.insert("path_prefix", value(path_prefix.as_str()));
        }
        route.insert("service", value(spec.service.as_str()));
        if let Some(endpoint) = &spec.endpoint {
            route.insert("endpoint", value(endpoint.as_str()));
        }
        self.section("routes")?.insert(name, Item::Table(route));
        Ok(())
    }

    pub fn remove_route(&mut self, name: &str) -> Result<()> {
        self.section("routes")?.remove(name);
        Ok(())
    }
}

/// Deletes a namespace's file. Returns whether there was one.
pub fn remove_namespace(paths: &Paths, namespace: &str) -> Result<bool> {
    let path = paths.namespace_file(namespace);
    match fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).with_context(|| format!("removing {}", path.display())),
    }
}

/// Writes through a temporary file so the daemon never reads a partial file.
pub(super) fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| anyhow!("{} has no parent directory", path.display()))?;
    fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let file_name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| anyhow!("{} has no file name", path.display()))?;
    let temporary = parent.join(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&temporary, text).with_context(|| format!("writing {}", temporary.display()))?;
    fs::rename(&temporary, path).with_context(|| format!("replacing {}", path.display()))
}
