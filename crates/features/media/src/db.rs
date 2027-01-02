//! Metadata plane for media.
//!
//! Production uses a native `sqlx::PgPool` from the process-wide shared
//! PostgreSQL pool (`media` schema created by `migrations/0003_media_native.sql`).
//! There is no SQLite fallback backend in this crate.

use sqlx::PgPool;

use crate::error::{MediaError, Result};

/// Owned, cloneable handle to the shared PostgreSQL pool. `PgPool` is itself
/// `Clone + Send + Sync`, so every statement runs through the native async port.
#[derive(Clone)]
pub struct MediaDb {
    pool: PgPool,
}

impl MediaDb {
    /// Production PG backend: the shared process pool. The `media` schema must
    /// already be applied by root migrations; this verifies the expected tables.
    pub async fn from_pool(pool: PgPool) -> Result<Self> {
        let missing: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM information_schema.tables \
             WHERE table_schema = 'media' AND table_name IN \
             ('media_object','media_ref','media_upload','media_upload_chunk','media_file',\
              'media_share','media_job','media_backup','media_backup_entry','media_object_blob')",
        )
        .fetch_one(&pool)
        .await?;
        if missing != 10 {
            return Err(MediaError::internal(format!(
                "media PG schema incomplete: expected 10 tables, found {missing}; run migrations/0003_media_native.sql and migrations/0009_media_object_blob.sql"
            )));
        }
        Ok(Self { pool })
    }

    /// Borrow the underlying pool for one statement.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

pub fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}
