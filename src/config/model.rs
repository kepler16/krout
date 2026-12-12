use std::collections::BTreeMap;

use serde::Deserialize;

use super::state::State;

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Namespace {
    #[serde(default)]
    pub services: BTreeMap<String, Service>,
    #[serde(default)]
    pub routes: BTreeMap<String, Route>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub default_endpoint: Option<String>,
    #[serde(default)]
    pub endpoints: BTreeMap<String, Endpoint>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Endpoint {
    Url(String),
    Detailed(EndpointDetail),
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointDetail {
    pub url: String,
    #[serde(default = "default_true")]
    pub preserve_host: bool,
}

fn default_true() -> bool {
    true
}

impl Endpoint {
    pub fn url(&self) -> &str {
        match self {
            Endpoint::Url(url) => url,
            Endpoint::Detailed(detail) => &detail.url,
        }
    }

    pub fn preserve_host(&self) -> bool {
        match self {
            Endpoint::Url(_) => true,
            Endpoint::Detailed(detail) => detail.preserve_host,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Route {
    pub host: String,
    pub path_prefix: Option<String>,
    pub service: String,
    pub endpoint: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config {
    pub namespaces: BTreeMap<String, Namespace>,
    pub state: State,
}
