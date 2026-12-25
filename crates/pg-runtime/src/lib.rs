//! Process-wide PostgreSQL pool owner.
//!
//! Historically every PG-backed domain opened its own `PgPool` and (for the
//! synchronous repositories) its own multi-thread Tokio runtime. One server
//! process therefore held ~12 pools and several runtimes. This crate is the
//! single owner: callers sharing a DSN get the same `PgPool`, and sync trait
//! bridges share one dedicated runtime.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, OnceLock};

use sqlx::postgres::{PgPool, PgPoolOptions};

const MAX_CONNECTIONS: u32 = 16;

/// Shared pool + the one dedicated runtime used by sync trait bridges.
#[derive(Clone)]
pub struct SharedPg {
    pool: PgPool,
    runtime: Arc<tokio::runtime::Runtime>,
}

/// Cache key: DSN + the Tokio runtime that owns the pool's connection tasks.
///
/// sqlx binds connection driver/return-to-pool tasks to the runtime that polls
/// the pool. Sharing one pool across distinct runtimes breaks when any of them
/// shuts down (`A Tokio 1.x context was found, but it is being shutdown`).
/// Keying by runtime id keeps one pool per DSN in a server process (one Tokio
/// runtime shared by sync bridges and async handlers) while isolating tests
/// that each build their own runtime; pure sync callers (no runtime) use
/// `None` and their dedicated runtime.
type RegistryKey = (String, Option<tokio::runtime::Id>);

fn runtime_key() -> Option<tokio::runtime::Id> {
    tokio::runtime::Handle::try_current()
        .ok()
        .map(|handle| handle.id())
}

fn registry() -> &'static Mutex<HashMap<RegistryKey, SharedPg>> {
    static REGISTRY: OnceLock<Mutex<HashMap<RegistryKey, SharedPg>>> = OnceLock::new();
    REGISTRY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached(key: &RegistryKey) -> Option<SharedPg> {
    registry()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(key)
        .cloned()
}

/// Blocking bridge: drive `future` on the shared dedicated runtime.
///
/// * no current runtime (spawn_blocking thread / sync test): direct `block_on`;
/// * multi-thread runtime worker: `block_in_place` then `block_on`;
/// * current-thread runtime: scoped helper thread (tests only).
fn block_on_dedicated<F>(runtime: &tokio::runtime::Runtime, future: F) -> F::Output
where
    F: Future + Send,
    F::Output: Send,
{
    let Ok(handle) = tokio::runtime::Handle::try_current() else {
        return runtime.block_on(future);
    };
    if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread {
        return tokio::task::block_in_place(|| runtime.block_on(future));
    }
    std::thread::scope(|scope| {
        scope
            .spawn(|| runtime.block_on(future))
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

fn open_fresh(url: &str) -> Result<SharedPg, sqlx::Error> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(|e| sqlx::Error::Io(std::io::Error::other(format!("pg shared runtime: {e}"))))?;
    let runtime = Arc::new(runtime);
    let pool = runtime.block_on(async {
        PgPoolOptions::new()
            .max_connections(MAX_CONNECTIONS)
            .connect(url)
            .await
    })?;
    runtime.block_on(async { sqlx::query("SELECT 1").execute(&pool).await })?;
    Ok(SharedPg { pool, runtime })
}

impl SharedPg {
    /// Return the process-wide shared pool for `url`, connecting on first use.
    ///
    /// Synchronous callers must not be inside an async runtime context; the
    /// async [`SharedPg::connect`] handles that case.
    pub fn open(url: &str) -> Result<Self, sqlx::Error> {
        let key = (url.to_owned(), runtime_key());
        if let Some(pg) = cached(&key) {
            return Ok(pg);
        }
        let fresh = open_fresh(url)?;
        let mut guard = registry()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(guard
            .entry(key)
            .or_insert_with(|| fresh.clone())
            .clone())
    }

    /// Async-friendly entry point: connects on the blocking pool when the DSN
    /// is new, and returns the cached shared pool afterwards.
    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
        let key = (url.to_owned(), runtime_key());
        if let Some(pg) = cached(&key) {
            return Ok(pg);
        }
        let url = url.to_owned();
        tokio::task::spawn_blocking(move || SharedPg::open(&url))
            .await
            .map_err(|e| {
                sqlx::Error::Io(std::io::Error::other(format!(
                    "pg shared connect task: {e}"
                )))
            })?
    }

    /// Wrap an already-built pool/runtime pair (tests with bespoke pools).
    pub fn from_parts(pool: PgPool, runtime: Arc<tokio::runtime::Runtime>) -> Self {
        Self { pool, runtime }
    }

    #[must_use]
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Drive a sqlx future on the shared dedicated runtime.
    pub fn block_on<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        block_on_dedicated(&self.runtime, future)
    }

    pub fn health(&self) -> Result<(), sqlx::Error> {
        self.block_on(async {
            sqlx::query("SELECT 1")
                .execute(&self.pool)
                .await
                .map(|_| ())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{block_on_dedicated, runtime_key};
    use std::sync::Arc;

    #[test]
    fn plain_thread_runs_directly() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        assert_eq!(block_on_dedicated(&rt, async { 1 + 1 }), 2);
    }

    #[test]
    fn spawned_plain_thread_runs_directly() {
        let rt = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap(),
        );
        let rt2 = rt.clone();
        let handle = std::thread::spawn(move || block_on_dedicated(&rt2, async { "from-thread" }));
        assert_eq!(handle.join().unwrap(), "from-thread");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn multi_thread_runtime_uses_block_in_place() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let out = block_on_dedicated(&rt, async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            7
        });
        std::thread::spawn(move || drop(rt))
            .join()
            .expect("drop rt");
        assert_eq!(out, 7);
    }

    #[tokio::test]
    async fn current_thread_runtime_uses_scoped_thread() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let out = block_on_dedicated(&rt, async {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            "ok"
        });
        std::thread::spawn(move || drop(rt))
            .join()
            .expect("drop rt");
        assert_eq!(out, "ok");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn multi_thread_path_propagates_panic() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            block_on_dedicated(&rt, async { panic!("dedicated boom") });
        }));
        std::thread::spawn(move || drop(rt))
            .join()
            .expect("drop rt");
        assert!(caught.is_err(), "future panic 必须传播");
    }

    #[tokio::test]
    async fn spawn_blocking_keeps_parent_runtime_key() {
        let expected = runtime_key();
        let observed = tokio::task::spawn_blocking(runtime_key)
            .await
            .expect("blocking task");
        assert!(expected.is_some());
        assert_eq!(observed, expected);
    }

}
