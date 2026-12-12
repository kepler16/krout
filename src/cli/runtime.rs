use std::io::IsTerminal;

use anyhow::Result;

/// What a long-lived command writes to its log.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Logging {
    /// Whether every proxied request gets a line.
    pub access_log: bool,
}

fn init_logging(logging: Logging) {
    let filter = tracing_subscriber::EnvFilter::try_from_env("KROUT_LOG")
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    // Added last, so the setting decides whatever KROUT_LOG says about requests.
    let access = if logging.access_log {
        "krout::access=info"
    } else {
        "krout::access=off"
    };
    let filter = filter.add_directive(access.parse().expect("a valid filter directive"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_ansi(std::io::stderr().is_terminal())
        .with_writer(std::io::stderr)
        .init();
}

/// Runs a long-lived command to completion, logging to stderr.
pub(super) fn block_on<F: Future<Output = Result<()>>>(logging: Logging, future: F) -> Result<()> {
    init_logging(logging);
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?
        .block_on(future)
}
