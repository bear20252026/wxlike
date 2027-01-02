//! PostgreSQL-backed canonical object bytes.
//!
//! Metadata stays in `MediaDb` (`media` schema); this adapter owns the blob
//! bytes in `media.media_object_blob` so multiple server instances behind a
//! load balancer share one content-addressed object store instead of writing
//! to each node's local directory. Upload staging / transcode work files stay
//! local scratch (`LocalObjectStore`) because they are request/job-scoped and
//! never the canonical object truth.
//!
//! `ObjectStore::open` returns a `std::fs::File`; PG rows are materialized to a
//! private temp file under the scratch root and (on Unix) unlinked immediately
//! while the open handle keeps serving reads. On platforms where an open file
//! cannot be unlinked, stale files are swept best-effort on later opens.

use std::fs::{File, OpenOptions};
use std::io::{Seek as _, SeekFrom, Write as _};
use std::path::Path;
use std::time::{Duration, SystemTime};

use async_trait::async_trait;
use sqlx::PgPool;

use crate::error::{MediaError, Result};
use crate::ids::{is_sha256_hex, random_hex};
use crate::store::{validate_cache_key, LocalObjectStore, ObjectStore};

const MATERIALIZED_DIR: &str = ".materialized";

/// Content-addressed object bytes stored in PostgreSQL (`media.media_object_blob`).
pub struct PgObjectStore {
    pool: PgPool,
    scratch: LocalObjectStore,
}

impl PgObjectStore {
    /// Build from the process-wide PG pool (`media` schema already migrated).
    pub async fn from_pool(
        pool: PgPool,
        object_root: impl Into<std::path::PathBuf>,
    ) -> Result<Self> {
        let scratch = LocalObjectStore::new(object_root)?;
        std::fs::create_dir_all(scratch.root().join(MATERIALIZED_DIR))?;
        Ok(Self { pool, scratch })
    }

    fn validate_id(object_id: &str) -> Result<()> {
        if is_sha256_hex(object_id) {
            Ok(())
        } else {
            Err(MediaError::NotFound)
        }
    }

    async fn select_bytes(&self, object_id: &str) -> Result<Option<Vec<u8>>> {
        let row: Option<(Vec<u8>,)> =
            sqlx::query_as("SELECT bytes FROM media.media_object_blob WHERE object_id = $1")
                .bind(object_id)
                .fetch_optional(&self.pool)
                .await?;
        Ok(row.map(|(bytes,)| bytes))
    }

    fn materialize(&self, object_id: &str, bytes: &[u8]) -> Result<File> {
        let dir = self.scratch.root().join(MATERIALIZED_DIR);
        sweep_stale(&dir);
        let path = dir.join(format!("{object_id}-{}", random_hex(8)));
        let mut file = OpenOptions::new()
            .create_new(true)
            .write(true)
            .read(true)
            .open(&path)?;
        file.write_all(bytes)?;
        file.flush()?;
        file.seek(SeekFrom::Start(0))?;
        #[cfg(unix)]
        {
            // Open handle remains readable; directory entry is gone immediately.
            let _ = std::fs::remove_file(&path);
        }
        Ok(file)
    }
}

/// Best-effort cleanup for materialized files on platforms that cannot unlink
/// an open file (Windows); entries older than an hour are safe to remove.
fn sweep_stale(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let stale = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| now.duration_since(t).ok())
            .is_some_and(|age| age > Duration::from_secs(3600));
        if stale {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[async_trait]
impl ObjectStore for PgObjectStore {
    async fn put_file(&self, object_id: &str, source: &Path) -> Result<u64> {
        Self::validate_id(object_id)?;
        let bytes = std::fs::read(source)?;
        self.put_bytes(object_id, &bytes).await
    }

    async fn put_bytes(&self, object_id: &str, bytes: &[u8]) -> Result<u64> {
        Self::validate_id(object_id)?;
        sqlx::query(
            "INSERT INTO media.media_object_blob (object_id, bytes) VALUES ($1, $2) \
             ON CONFLICT (object_id) DO NOTHING",
        )
        .bind(object_id)
        .bind(bytes.to_vec())
        .execute(&self.pool)
        .await?;
        Ok(bytes.len() as u64)
    }

    async fn open(&self, object_id: &str) -> Result<Option<File>> {
        Self::validate_id(object_id)?;
        let Some(bytes) = self.select_bytes(object_id).await? else {
            return Ok(None);
        };
        Ok(Some(self.materialize(object_id, &bytes)?))
    }

    async fn read_range(&self, object_id: &str, start: u64, len: usize) -> Result<Option<Vec<u8>>> {
        Self::validate_id(object_id)?;
        let Some(bytes) = self.select_bytes(object_id).await? else {
            return Ok(None);
        };
        let start = usize::try_from(start).unwrap_or(usize::MAX);
        if start >= bytes.len() {
            return Ok(Some(Vec::new()));
        }
        let end = start.saturating_add(len).min(bytes.len());
        Ok(Some(bytes[start..end].to_vec()))
    }

    async fn size(&self, object_id: &str) -> Result<Option<u64>> {
        Self::validate_id(object_id)?;
        let row: Option<(i64,)> = sqlx::query_as(
            "SELECT octet_length(bytes) FROM media.media_object_blob WHERE object_id = $1",
        )
        .bind(object_id)
        .fetch_optional(&self.pool)
        .await?;
        Ok(row.map(|(size,)| size.max(0) as u64))
    }

    async fn delete(&self, object_id: &str) -> Result<bool> {
        Self::validate_id(object_id)?;
        let removed = sqlx::query("DELETE FROM media.media_object_blob WHERE object_id = $1")
            .bind(object_id)
            .execute(&self.pool)
            .await?;
        Ok(removed.rows_affected() > 0)
    }

    fn upload_path(&self, upload_id: &str) -> std::path::PathBuf {
        self.scratch.upload_path(upload_id)
    }

    fn work_path(&self, job_id: &str) -> std::path::PathBuf {
        self.scratch.work_path(job_id)
    }

    fn cache_path(&self, key: &str) -> Result<std::path::PathBuf> {
        self.scratch.cache_path(key)
    }

    fn cache_entry_path(
        &self,
        user_id: &str,
        object_id: &str,
        key: &str,
    ) -> Result<std::path::PathBuf> {
        if !validate_cache_key(key) {
            return Err(MediaError::bad("invalid cache entry scope"));
        }
        self.scratch.cache_entry_path(user_id, object_id, key)
    }
}
