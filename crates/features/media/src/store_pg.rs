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
use wxlike_sqlstore::{Connection, PostgresPool};

use crate::error::{MediaError, Result};
use crate::ids::{is_sha256_hex, random_hex};
use crate::store::{validate_cache_key, LocalObjectStore, ObjectStore};

const MATERIALIZED_DIR: &str = ".materialized";

/// Content-addressed object bytes stored in PostgreSQL (`media.media_object_blob`).
pub struct PgObjectStore {
    conn: Connection,
    scratch: LocalObjectStore,
}

impl PgObjectStore {
    /// Build from the process-wide PG pool (pinned connection in `media` schema).
    pub async fn from_pool(
        pool: PostgresPool,
        object_root: impl Into<std::path::PathBuf>,
    ) -> Result<Self> {
        let conn = Connection::from_postgres_pool(pool, Some("media")).await?;
        let scratch = LocalObjectStore::new(object_root)?;
        std::fs::create_dir_all(scratch.root().join(MATERIALIZED_DIR))?;
        Ok(Self { conn, scratch })
    }

    #[cfg(test)]
    async fn from_connection(
        conn: Connection,
        object_root: impl Into<std::path::PathBuf>,
    ) -> Result<Self> {
        let scratch = LocalObjectStore::new(object_root)?;
        std::fs::create_dir_all(scratch.root().join(MATERIALIZED_DIR))?;
        Ok(Self { conn, scratch })
    }

    fn validate_id(object_id: &str) -> Result<()> {
        if is_sha256_hex(object_id) {
            Ok(())
        } else {
            Err(MediaError::NotFound)
        }
    }

    async fn select_bytes(&self, object_id: &str) -> Result<Option<Vec<u8>>> {
        match self
            .conn
            .query_row(
                "SELECT bytes FROM media_object_blob WHERE object_id = ?",
                [object_id],
                |row| row.get::<_, Vec<u8>>(0),
            )
            .await
        {
            Ok(bytes) => Ok(Some(bytes)),
            Err(wxlike_sqlstore::Error::QueryReturnedNoRows) => Ok(None),
            Err(err) => Err(err.into()),
        }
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
        self.conn
            .execute(
                "INSERT INTO media_object_blob (object_id, bytes) VALUES (?, ?) \
                 ON CONFLICT (object_id) DO NOTHING",
                wxlike_sqlstore::params![object_id, bytes.to_vec()],
            )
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
        let sql = if self.conn.is_postgres() {
            "SELECT octet_length(bytes) FROM media_object_blob WHERE object_id = ?"
        } else {
            "SELECT length(bytes) FROM media_object_blob WHERE object_id = ?"
        };
        match self
            .conn
            .query_row(sql, [object_id], |row| row.get::<_, i64>(0))
            .await
        {
            Ok(size) => Ok(Some(size.max(0) as u64)),
            Err(wxlike_sqlstore::Error::QueryReturnedNoRows) => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    async fn delete(&self, object_id: &str) -> Result<bool> {
        Self::validate_id(object_id)?;
        let removed = self
            .conn
            .execute(
                "DELETE FROM media_object_blob WHERE object_id = ?",
                [object_id],
            )
            .await?;
        Ok(removed > 0)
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

#[cfg(test)]
mod tests {
    use super::*;

    async fn test_conn() -> Connection {
        let conn = Connection::open_in_memory().expect("sqlite in memory");
        conn.execute_batch(
            "CREATE TABLE media_object_blob (\
                 object_id TEXT PRIMARY KEY,\
                 bytes BLOB NOT NULL\
             );",
        )
        .await
        .expect("create table");
        conn
    }

    #[tokio::test]
    async fn object_bytes_round_trip_through_database_not_disk() {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = PgObjectStore::from_connection(test_conn().await, dir.path())
            .await
            .expect("store");
        let id = crate::ids::sha256_hex(b"hello media");
        assert_eq!(store.put_bytes(&id, b"hello media").await.unwrap(), 11);
        assert_eq!(store.size(&id).await.unwrap(), Some(11));
        assert_eq!(
            store.read_range(&id, 6, 5).await.unwrap().unwrap(),
            b"media".to_vec()
        );
        let bytes = {
            use std::io::Read as _;
            let mut file = store.open(&id).await.unwrap().expect("open");
            let mut out = Vec::new();
            file.read_to_end(&mut out).unwrap();
            out
        };
        assert_eq!(bytes, b"hello media");
        // 内容寻址幂等：同 id 二次写不改大小。
        assert_eq!(store.put_bytes(&id, b"hello media").await.unwrap(), 11);
        assert_eq!(store.size(&id).await.unwrap(), Some(11));
        assert!(store.delete(&id).await.unwrap());
        assert_eq!(store.size(&id).await.unwrap(), None);
        assert!(store.open(&id).await.unwrap().is_none());
        // 校验失败必须是 NotFound，不拼路径、不落到节点目录。
        assert!(matches!(
            store.put_bytes("../escape", b"x").await,
            Err(MediaError::NotFound)
        ));
        assert!(matches!(
            store.size("../escape").await,
            Err(MediaError::NotFound)
        ));
    }
}
