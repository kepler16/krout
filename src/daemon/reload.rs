use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tracing::{info, warn};

use crate::config::{Config, Loader};
use crate::paths::Paths;
use crate::proxy::Proxy;
use crate::router::RouteTable;

pub(super) fn log_table(table: &RouteTable) {
    info!(routes = table.routes().len(), "routes loaded");
    for problem in table.problems() {
        warn!("{problem}");
    }
}

/// Applies changes to the configuration and state directories to the proxy
/// as they are saved. Watching stops when the returned watcher is dropped.
pub(super) fn watch(
    paths: &Paths,
    proxy: Arc<Proxy>,
    mut loader: Loader,
    mut current: Config,
) -> Result<RecommendedWatcher> {
    let (changes, mut changed) = tokio::sync::mpsc::unbounded_channel::<()>();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        // Reading the files during a reload produces access events; reacting
        // to those would reload forever.
        let relevant = match &event {
            Ok(event) => !matches!(event.kind, EventKind::Access(_)),
            Err(_) => true,
        };
        if relevant {
            let _ = changes.send(());
        }
    })
    .context("starting the file watcher")?;
    watcher.watch(&paths.conf_d(), RecursiveMode::NonRecursive)?;
    watcher.watch(&paths.state_dir, RecursiveMode::NonRecursive)?;

    let paths = paths.clone();
    tokio::spawn(async move {
        while changed.recv().await.is_some() {
            // One save produces several events; wait for them to settle.
            tokio::time::sleep(Duration::from_millis(100)).await;
            while changed.try_recv().is_ok() {}
            let (config, errors) = loader.load(&paths);
            for error in errors {
                warn!("{error:#}");
            }
            if config == current {
                continue;
            }
            let table = RouteTable::build(&config);
            log_table(&table);
            proxy.set_table(table);
            current = config;
        }
    });
    Ok(watcher)
}
