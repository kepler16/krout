use std::collections::HashMap;
use std::future::Future;
use std::io;
use std::net::IpAddr;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::process::Command;
use tokio::time::{Instant, timeout};
use tracing::debug;

/// An address younger than this is used as is.
pub const REFRESH_AFTER: Duration = Duration::from_secs(10);
/// An address older than `REFRESH_AFTER` but younger than this is still used,
/// while a refresh runs in the background. Past it, callers wait for a lookup.
pub const EXPIRE_AFTER: Duration = Duration::from_secs(15);
const INSPECT_TIMEOUT: Duration = Duration::from_secs(5);

pub type LookupFuture = Pin<Box<dyn Future<Output = io::Result<IpAddr>> + Send>>;
type Lookup = Arc<dyn Fn(String) -> LookupFuture + Send + Sync>;

#[derive(Default)]
struct EntryState {
    cached: Option<(IpAddr, Instant)>,
    failure: Option<(io::ErrorKind, String)>,
    /// Counts finished lookups, so a caller can tell whether one completed
    /// while it was waiting.
    lookups: u64,
}

#[derive(Default)]
struct Entry {
    state: Mutex<EntryState>,
    /// Held for the duration of a lookup, so there is one at a time per name.
    refresh: Arc<tokio::sync::Mutex<()>>,
}

impl Entry {
    fn snapshot(&self) -> (Option<(IpAddr, Duration)>, u64) {
        let state = self.state.lock().unwrap();
        let cached = state
            .cached
            .map(|(address, resolved_at)| (address, resolved_at.elapsed()));
        (cached, state.lookups)
    }

    fn record(&self, result: &io::Result<IpAddr>) {
        let mut state = self.state.lock().unwrap();
        state.lookups += 1;
        match result {
            Ok(address) => {
                state.cached = Some((*address, Instant::now()));
                state.failure = None;
            }
            Err(error) => {
                state.cached = None;
                state.failure = Some((error.kind(), error.to_string()));
            }
        }
    }

    /// The outcome of a lookup that finished after `lookups` was read, if
    /// there was one.
    fn settled_since(&self, lookups: u64) -> Option<io::Result<IpAddr>> {
        let state = self.state.lock().unwrap();
        if state.lookups == lookups {
            return None;
        }
        if let Some((address, _)) = state.cached {
            return Some(Ok(address));
        }
        let (kind, message) = state.failure.as_ref()?;
        Some(Err(io::Error::new(*kind, message.clone())))
    }
}

/// Resolves container names to addresses and caches them, so requests under
/// steady load never wait for a lookup.
pub struct ContainerResolver {
    lookup: Lookup,
    entries: Mutex<HashMap<String, Arc<Entry>>>,
}

impl Default for ContainerResolver {
    /// Looks names up with the docker CLI, so the active docker context is honoured.
    fn default() -> ContainerResolver {
        ContainerResolver::new(|name| Box::pin(async move { inspect(&name).await }))
    }
}

impl ContainerResolver {
    pub fn new<F>(lookup: F) -> ContainerResolver
    where
        F: Fn(String) -> LookupFuture + Send + Sync + 'static,
    {
        ContainerResolver {
            lookup: Arc::new(lookup),
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn entry(&self, name: &str) -> Arc<Entry> {
        let mut entries = self.entries.lock().unwrap();
        match entries.get(name) {
            Some(entry) => entry.clone(),
            None => {
                let entry = Arc::new(Entry::default());
                entries.insert(name.to_string(), entry.clone());
                entry
            }
        }
    }

    pub async fn resolve(&self, name: &str) -> io::Result<IpAddr> {
        if let Ok(address) = name.parse::<IpAddr>() {
            return Ok(address);
        }
        let entry = self.entry(name);
        let (cached, lookups) = entry.snapshot();
        if let Some((address, age)) = cached {
            if age < REFRESH_AFTER {
                return Ok(address);
            }
            if age < EXPIRE_AFTER {
                self.refresh_in_background(name, &entry);
                return Ok(address);
            }
        }

        let _guard = entry.refresh.lock().await;
        // Whoever held the lock while this caller waited already has the answer.
        if let Some(result) = entry.settled_since(lookups) {
            return result;
        }
        let result = (self.lookup)(name.to_string()).await;
        entry.record(&result);
        result
    }

    fn refresh_in_background(&self, name: &str, entry: &Arc<Entry>) {
        let Ok(guard) = entry.refresh.clone().try_lock_owned() else {
            return;
        };
        let lookup = self.lookup.clone();
        let entry = entry.clone();
        let name = name.to_string();
        tokio::spawn(async move {
            let result = lookup(name.clone()).await;
            if let Err(error) = &result {
                debug!(container = name, %error, "background address refresh failed");
            }
            entry.record(&result);
            drop(guard);
        });
    }

    /// Forgets `address` after a failed connection, unless a refresh has
    /// already replaced it.
    pub fn invalidate(&self, name: &str, address: IpAddr) {
        let Some(entry) = self.entries.lock().unwrap().get(name).cloned() else {
            return;
        };
        let mut state = entry.state.lock().unwrap();
        if state.cached.is_some_and(|(cached, _)| cached == address) {
            state.cached = None;
        }
    }
}

async fn inspect(name: &str) -> io::Result<IpAddr> {
    let command = Command::new("docker")
        .args([
            "inspect",
            "--type",
            "container",
            "--format",
            "{{range .NetworkSettings.Networks}}{{.IPAddress}} {{end}}",
            name,
        ])
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let output = match timeout(INSPECT_TIMEOUT, command).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return Err(io::Error::new(
                error.kind(),
                format!("could not run `docker inspect`: {error}"),
            ));
        }
        Err(_) => {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "`docker inspect` timed out",
            ));
        }
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::new(
            io::ErrorKind::NotFound,
            format!("container `{name}` not found: {}", stderr.trim()),
        ));
    }
    String::from_utf8_lossy(&output.stdout)
        .split_whitespace()
        .find_map(|word| word.parse::<IpAddr>().ok())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                format!("container `{name}` has no network address (is it running?)"),
            )
        })
}
