//! Reverse proxy and DNS for stable local `.test` domains.

pub mod cli;
pub mod config;
pub mod daemon;
pub mod dns;
pub mod docker;
pub mod paths;
pub mod proxy;
pub mod router;
pub mod tunnel;

/// The release version, set when a release is built. Other builds report `dev`.
pub const VERSION: &str = match option_env!("KROUT_VERSION") {
    Some(version) => version,
    None => "dev",
};
