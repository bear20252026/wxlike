//! Metadata plane for media.
//!
//! Production uses a pinned native connection from the process-wide shared
//! PostgreSQL pool (`media` schema created by `migrations/0003_media_native.sql`).
//! The optional `sqlite-tests` feature keeps the historical in-memory/file
//! SQLite fixtures executable for unit and integration tests.

use std::future::Future;

use wxlike_sqlstore::Connection;
use wxlike_sqlstore::PostgresPool;

use crate::error::{MediaError, Result};

/// The platform's proposal remains the single source of truth for the SQLite
/// test schema; production DDL lives in root `migrations/`.
pub const SCHEMA_SQL: &str = include_str!("../../../../schema/proposals/G04/0001_media.sql");
pub const BUSY_TIMEOUT_MS: u64 = 5000;
pub const PG_SCHEMA: &str = "media";

/// Owned, cloneable async connection handle. There is no internal sync mutex:
/// [`Connection`] is itself `Clone + Send + Sync`, so callers hold a clone and
/// run every statement through the async native port.
#[derive(Clone)]
pub struct MediaDb {
    inner: Connection,
}

impl MediaDb {
    /// Production PG backend: pinned connection in the `media` schema from the
    /// shared process pool. Schema must be applied by root migrations.
    pub async fn from_pool(pool: PostgresPool) -> Result<Self> {
        let conn = Connection::from_postgres_pool(pool, Some(PG_SCHEMA)).await?;
        let missing: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM information_schema.tables \
                 WHERE table_schema = 'media' AND table_name IN \
                 ('media_object','media_ref','media_upload','media_upload_chunk','media_file',\
                  'media_share','media_job','media_backup','media_backup_entry','media_object_blob')",
                (),
                |r| r.get(0),
            )
            .await?;
        if missing != 10 {
            return Err(MediaError::internal(format!(
                "media PG schema incomplete: expected 10 tables, found {missing}; run migrations/0003_media_native.sql and migrations/0009_media_object_blob.sql"
            )));
        }
        Ok(Self { inner: conn })
    }

    /// In-memory SQLite fixture backend. Disabled in production builds.
    pub async fn open_memory() -> Result<Self> {
        #[cfg(feature = "sqlite-tests")]
        {
            let conn = Connection::open_in_memory()?;
            Self::from_sqlite(conn).await
        }
        #[cfg(not(feature = "sqlite-tests"))]
        {
            Err(MediaError::internal(
                "SQLite metadata backend is disabled in this build; use MediaDb::from_pool",
            ))
        }
    }

    /// Test/dev SQLite path. Disabled in production builds; PG uses [`Self::from_pool`].
    pub async fn open(path: Option<&str>) -> Result<Self> {
        #[cfg(feature = "sqlite-tests")]
        {
            let Some(path) = path else {
                return Self::open_memory().await;
            };
            if let Some(dir) = std::path::Path::new(path).parent() {
                if !dir.as_os_str().is_empty() {
                    std::fs::create_dir_all(dir)?;
                }
            }
            let conn = Connection::open(std::path::Path::new(path))?;
            Self::from_sqlite(conn).await
        }
        #[cfg(not(feature = "sqlite-tests"))]
        {
            let _ = path;
            Err(MediaError::internal(
                "SQLite metadata backend is disabled in this build; use MediaDb::from_pool",
            ))
        }
    }

    #[cfg(feature = "sqlite-tests")]
    async fn from_sqlite(conn: Connection) -> Result<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL;",
        )
        .await?;
        conn.execute_batch(SCHEMA_SQL).await?;
        Ok(Self { inner: conn })
    }

    /// Borrow a clone of the underlying async connection for one statement.
    pub fn conn(&self) -> Connection {
        self.inner.clone()
    }

    /// Native async transaction over the shared connection. The body receives an
    /// owned [`Connection`]; errors roll the transaction back. `MediaError`
    /// implements `From<wxlike_sqlstore::Error>`, so `Connection::with_tx`'s
    /// generic error channel preserves domain variants (`Conflict`/`NotFound`).
    pub async fn with_tx<T, F, Fut>(&self, body: F) -> Result<T>
    where
        F: FnOnce(Connection) -> Fut,
        Fut: Future<Output = Result<T>> + Send,
        T: Send,
    {
        self.inner.with_tx(move |tx| async move { body(tx).await }).await
    }
}

pub fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn schema_is_idempotent_and_has_the_expected_tables() {
        let db = MediaDb::open_memory().await.unwrap();
        db.conn()
            .execute_batch(SCHEMA_SQL)
            .await
            .unwrap();
        let tables: Vec<String> = {
            let mut stmt = db
                .conn()
                .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
                .unwrap();
            stmt.query_map((), |r| r.get(0))
                .await
                .unwrap()
                .collect::<std::result::Result<_, _>>()
                .unwrap()
        };
        for expected in [
            "media_object",
            "media_ref",
            "media_upload",
            "media_upload_chunk",
            "media_file",
            "media_share",
            "media_job",
            "media_backup",
            "media_backup_entry",
        ] {
            assert!(tables.iter().any(|t| t == expected), "missing {expected}");
        }
    }
}
