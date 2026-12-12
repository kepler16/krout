use tokio::signal::unix::{SignalKind, signal};

/// Resolves when the daemon is asked to stop.
pub(super) async fn shutdown() {
    let (Ok(mut terminate), Ok(mut hangup)) = (
        signal(SignalKind::terminate()),
        signal(SignalKind::hangup()),
    ) else {
        let _ = tokio::signal::ctrl_c().await;
        return;
    };
    loop {
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                return;
            }
            _ = terminate.recv() => {
                return;
            }
            // A daemon started in the background must outlive the terminal
            // that started it.
            _ = hangup.recv() => {}
        }
    }
}
