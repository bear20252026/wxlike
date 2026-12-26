//! Offload synchronous SQLite [`Store`] calls off the Tokio worker threads.
//!
//! The legacy SQLite hub path still uses `wxlike_core::Store` (rusqlite behind a
//! blocking mutex). Running those calls inline on an async worker stalls other
//! hub tasks (delivery timers, WS pumps) when many sends land at once — the
//! cause of the MqHub 2s deliver timeouts under CI concurrency. Every sync
//! store touch on an async path goes through [`offload_store`].

use std::sync::Arc;

use wxlike_core::Store;

/// Run a synchronous `Store` closure on Tokio's blocking pool.
pub(super) async fn offload_store<T, F>(store: Arc<Store>, f: F) -> anyhow::Result<T>
where
    T: Send + 'static,
    F: FnOnce(&Store) -> anyhow::Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(move || f(store.as_ref()))
        .await
        .map_err(|err| anyhow::anyhow!("hub store blocking task failed: {err}"))?
}
