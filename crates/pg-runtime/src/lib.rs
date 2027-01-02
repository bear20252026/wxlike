//! Explicit PostgreSQL pool owner for the composition root.
//!
//! Historically every PG-backed domain opened its own `PgPool` and (for the
//! synchronous repositories) its own multi-thread Tokio runtime, so one server
//! process held ~12 pools and several runtimes. This crate now provides an
//! owned handle that the composition root creates once (`SharedPg::connect`)
//! and injects (via `Clone`) into every domain sharing the same `PgPool` and
//! sync-bridge runtime. There is no implicit DSN registry.

use std::future::Future;
use std::sync::Arc;

#[cfg(feature = "test-support")]
pub mod test_support;

use sqlx::postgres::{PgPool, PgPoolOptions};

const MAX_CONNECTIONS: u32 = 16;

/// Owned PostgreSQL pool + the one dedicated runtime used by synchronous trait bridges.
///
/// This type is an explicit composition-root value, not a process-wide cache:
/// the composition root (or a test) calls [`SharedPg::connect`] once and clones
/// the handle into every domain that must share the same `PgPool`. Cloning only
/// increments the `Arc` refcounts; dropping the last handle closes the pool when
/// the runtime inside is dropped. There is intentionally no DSN-keyed registry,
/// so two independently constructed handles cannot silently alias or outlive each
/// other across Tokio runtimes.
#[derive(Clone)]
pub struct SharedPg {
    pool: PgPool,
    runtime: SharedRuntime,
    /// DSN when this handle was opened by [`SharedPg::open`]/[`SharedPg::connect`].
    /// `None` for test handles built from an existing pool via [`SharedPg::from_parts`].
    url: Option<String>,
}

#[derive(Clone)]
enum SharedRuntime {
    Owned(Arc<DedicatedRuntime>),
    Borrowed(Arc<tokio::runtime::Runtime>),
}

impl std::ops::Deref for SharedRuntime {
    type Target = tokio::runtime::Runtime;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Owned(owned) => owned,
            Self::Borrowed(borrowed) => borrowed,
        }
    }
}

/// Owns the dedicated runtime and makes dropping it safe from async contexts.
///
/// Tokio forbids dropping a runtime while blocking is disallowed (inside an
/// async runtime worker). With an explicit owned `SharedPg` (no process-wide
/// registry), the last clone is commonly dropped inside an async test or
/// request cleanup. Move the runtime to a short-lived OS thread in that case
/// so shutdown happens outside the async context.
struct DedicatedRuntime(Option<tokio::runtime::Runtime>);

impl DedicatedRuntime {
    fn new(runtime: tokio::runtime::Runtime) -> Self {
        Self(Some(runtime))
    }
}

impl std::ops::Deref for DedicatedRuntime {
    type Target = tokio::runtime::Runtime;

    fn deref(&self) -> &Self::Target {
        match self.0.as_ref() {
            Some(runtime) => runtime,
            None => unreachable!("dedicated runtime is present until Drop"),
        }
    }
}

impl Drop for DedicatedRuntime {
    fn drop(&mut self) {
        let Some(runtime) = self.0.take() else {
            return;
        };
        if tokio::runtime::Handle::try_current().is_ok() {
            // Detached is intentional: Drop must not block an async worker.
            let _ = std::thread::Builder::new()
                .name("pg-runtime-drop".into())
                .spawn(move || drop(runtime));
        } else {
            drop(runtime);
        }
    }
}

/// Blocking bridge: drive `future` on the dedicated runtime.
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
    let pool = block_on_dedicated(
        &runtime,
        PgPoolOptions::new()
            .max_connections(MAX_CONNECTIONS)
            .connect(url),
    )?;
    block_on_dedicated(&runtime, sqlx::query("SELECT 1").execute(&pool))?;
    Ok(SharedPg {
        pool,
        runtime: SharedRuntime::Owned(Arc::new(DedicatedRuntime::new(runtime))),
        url: Some(url.to_owned()),
    })
}

impl SharedPg {
    /// Construct a fresh owned pool/runtime pair for `url` and run `SELECT 1`.
    ///
    /// Synchronous callers must not be inside an async runtime context; use
    /// [`SharedPg::connect`] from async code. The caller owns the handle and
    /// passes clones to every domain that shares this pool.
    pub fn open(url: &str) -> Result<Self, sqlx::Error> {
        open_fresh(url)
    }

    /// Async-friendly constructor: creates a fresh pool/runtime pair on the
    /// blocking pool and returns the owned shared handle. Call once at the
    /// composition root and inject clones into domains.
    pub async fn connect(url: &str) -> Result<Self, sqlx::Error> {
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
        Self {
            pool,
            runtime: SharedRuntime::Borrowed(runtime),
            url: None,
        }
    }

    /// DSN this handle was opened with, if it was built by `open`/`connect`.
    #[must_use]
    pub fn url(&self) -> Option<&str> {
        self.url.as_deref()
    }

    #[must_use]
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Startup/sync-API-only bridge: drive one sqlx future on the shared
    /// dedicated runtime during composition-root startup or a synchronous
    /// health probe. Request paths must use native `.await` on the pool, never
    /// this method.
    pub fn startup_block_on<F>(&self, future: F) -> F::Output
    where
        F: Future + Send,
        F::Output: Send,
    {
        block_on_dedicated(&self.runtime, future)
    }

    /// Runtime handle for spawn-only cleanup (e.g. returning pooled
    /// connections from synchronous `Drop` without blocking any thread).
    #[must_use]
    pub fn handle(&self) -> tokio::runtime::Handle {
        self.runtime.handle().clone()
    }

    pub fn health(&self) -> Result<(), sqlx::Error> {
        self.startup_block_on(async {
            sqlx::query("SELECT 1")
                .execute(&self.pool)
                .await
                .map(|_| ())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{block_on_dedicated, DedicatedRuntime};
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
    async fn dropping_owned_runtime_inside_async_context_is_safe() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        let owned = DedicatedRuntime::new(rt);
        drop(owned);
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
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
}
