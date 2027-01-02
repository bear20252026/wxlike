//! Object storage seam plus the local filesystem adapter.
//!
//! Only content-addressed ids reach a path, and the id is validated *before*
//! any path is built. Upload staging, transcode workspaces and the derivable
//! cache live under separate directories so cleaning one cannot touch objects.

use std::fs::{File, OpenOptions};
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use sha2::{Digest as _, Sha256};

use crate::error::{MediaError, Result};
use crate::ids::{is_sha256_hex, random_hex};

pub const STREAM_BUFFER_BYTES: usize = 64 * 1024;
const MAX_TOKEN_CHARS: usize = 128;
const PART_PREFIX: &str = ".part-";
const UPLOAD_DIR: &str = ".uploads";
const WORK_DIR: &str = ".work";
const CACHE_DIR: &str = "cache";
const SHARD_CHARS: usize = 2;
/// 缓存 key 最大长度（与 backup 层 `CACHE_KEY_CHARS` 同一真源）。
pub(crate) const CACHE_KEY_MAX_CHARS: usize = 128;

#[async_trait]
pub trait ObjectStore: Send + Sync {
    async fn put_file(&self, object_id: &str, source: &Path) -> Result<u64>;
    async fn put_bytes(&self, object_id: &str, bytes: &[u8]) -> Result<u64>;
    async fn open(&self, object_id: &str) -> Result<Option<File>>;
    async fn read_range(&self, object_id: &str, start: u64, len: usize) -> Result<Option<Vec<u8>>>;
    async fn size(&self, object_id: &str) -> Result<Option<u64>>;
    async fn delete(&self, object_id: &str) -> Result<bool>;
    fn upload_path(&self, upload_id: &str) -> PathBuf;
    fn work_path(&self, job_id: &str) -> PathBuf;
    /// 内部临时缓存文件（verify/stage）。key 只允许服务端生成的安全 token，
    /// 非法输入必须报错，绝不回退到共享的 `cache/invalid`。
    fn cache_path(&self, key: &str) -> Result<PathBuf>;
    /// 用户缓存驱逐条目的严格作用域路径：`cache/<sha256(user_id)>/<object_id>/<key>`。
    /// 三个组件全部校验为安全单段，且最终路径必须位于该用户+对象作用域内。
    fn cache_entry_path(&self, user_id: &str, object_id: &str, key: &str) -> Result<PathBuf>;
}

/// 缓存 key 的形状白名单：非空、长度受限、仅 ASCII 字母数字与 `_`/`-`/`.`，
/// 拒绝 `..`、路径分隔与点前缀（`.` 单独成段也拒绝）。`.` 允许出现在
/// `a.b` 这类单段名字里，但不能作为整个 key。
pub(crate) fn validate_cache_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= CACHE_KEY_MAX_CHARS
        && key != "."
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        && !key.contains("..")
        && !key.starts_with('.')
}

/// 词法组件检查：`candidate` 必须是 `base` 的严格后代（不跟随符号链接）。
fn path_within(base: &Path, candidate: &Path) -> bool {
    candidate.starts_with(base)
}

pub struct LocalObjectStore {
    root: PathBuf,
}

impl LocalObjectStore {
    pub fn new(root: impl Into<PathBuf>) -> Result<Self> {
        let root = root.into();
        for sub in [UPLOAD_DIR, WORK_DIR, CACHE_DIR] {
            std::fs::create_dir_all(root.join(sub))?;
        }
        Ok(Self { root })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn object_path(&self, object_id: &str) -> Result<PathBuf> {
        if !is_sha256_hex(object_id) {
            return Err(MediaError::NotFound);
        }
        Ok(self.root.join(&object_id[..SHARD_CHARS]).join(object_id))
    }

    fn staged_path(dir: &Path, tag: &str) -> PathBuf {
        dir.join(format!("{PART_PREFIX}{tag}"))
    }

    /// Durability seam for "land on disk first, then move the cursor": after
    /// a publish rename, ask the directory entry itself to reach the platter.
    /// Best effort — the rename is atomic regardless; this only narrows the
    /// power-loss window in which the cursor could reference a blob whose
    /// directory entry was lost.
    fn sync_parent_dir(dest: &Path) {
        #[cfg(unix)]
        if let Some(parent) = dest.parent() {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
        }
        #[cfg(not(unix))]
        {
            let _ = dest;
        }
    }

    fn publish(&self, object_id: &str, tmp: &Path) -> Result<u64> {
        let dest = self.object_path(object_id)?;
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let size = std::fs::metadata(tmp)?.len();
        if dest.exists() {
            std::fs::remove_file(tmp).ok();
            return Ok(size);
        }
        if let Err(err) = std::fs::rename(tmp, &dest) {
            std::fs::remove_file(tmp).ok();
            if dest.exists() {
                return Ok(size);
            }
            return Err(err.into());
        }
        Self::sync_parent_dir(&dest);
        Ok(size)
    }

    fn ensure_token(token: &str) -> Result<()> {
        let valid = !token.is_empty()
            && token.len() <= MAX_TOKEN_CHARS
            && token
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
        if valid {
            Ok(())
        } else {
            Err(MediaError::bad("malformed storage token"))
        }
    }
}

#[async_trait]
impl ObjectStore for LocalObjectStore {
    async fn put_file(&self, object_id: &str, source: &Path) -> Result<u64> {
        let mut input = File::open(source)?;
        let tmp = Self::staged_path(&self.root, &random_hex(8));
        let mut output = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        std::io::copy(&mut input, &mut output)?;
        output.flush()?;
        // Land-then-cursor: the bytes are durable *before* `publish` renames
        // them into the content-addressed location the import cursor will
        // point at. Without this, a power loss could leave the cursor
        // referencing a blob that never reached the platter.
        output.sync_all()?;
        drop(output);
        self.publish(object_id, &tmp)
    }

    async fn put_bytes(&self, object_id: &str, bytes: &[u8]) -> Result<u64> {
        let tmp = Self::staged_path(&self.root, &random_hex(8));
        let mut output = OpenOptions::new().create_new(true).write(true).open(&tmp)?;
        output.write_all(bytes)?;
        output.flush()?;
        output.sync_all()?;
        drop(output);
        self.publish(object_id, &tmp)
    }

    async fn open(&self, object_id: &str) -> Result<Option<File>> {
        let path = self.object_path(object_id)?;
        match File::open(path) {
            Ok(file) => Ok(Some(file)),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    async fn read_range(&self, object_id: &str, start: u64, len: usize) -> Result<Option<Vec<u8>>> {
        let Some(mut file) = self.open(object_id).await? else {
            return Ok(None);
        };
        let total = file.metadata()?.len();
        if start >= total {
            return Ok(Some(Vec::new()));
        }
        let take = len.min((total - start) as usize);
        file.seek(SeekFrom::Start(start))?;
        let mut buf = vec![0u8; take];
        file.read_exact(&mut buf)?;
        Ok(Some(buf))
    }

    async fn size(&self, object_id: &str) -> Result<Option<u64>> {
        let path = self.object_path(object_id)?;
        match std::fs::metadata(path) {
            Ok(meta) => Ok(Some(meta.len())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(err) => Err(err.into()),
        }
    }

    async fn delete(&self, object_id: &str) -> Result<bool> {
        let path = self.object_path(object_id)?;
        match std::fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(err) => Err(err.into()),
        }
    }

    fn upload_path(&self, upload_id: &str) -> PathBuf {
        let safe = Self::ensure_token(upload_id).is_ok();
        let name = if safe { upload_id } else { "invalid" };
        self.root.join(UPLOAD_DIR).join(format!("{name}.part"))
    }

    fn work_path(&self, job_id: &str) -> PathBuf {
        let safe = Self::ensure_token(job_id).is_ok();
        let name = if safe { job_id } else { "invalid" };
        self.root.join(WORK_DIR).join(name)
    }

    fn cache_path(&self, key: &str) -> Result<PathBuf> {
        // 内部临时文件只接受服务端生成的安全 token；非法 key 直接报错，
        // 绝不落到共享的 `cache/invalid`（那会让不同调用方的非法输入互相覆盖）。
        Self::ensure_token(key)?;
        Ok(self.root.join(CACHE_DIR).join(key))
    }

    fn cache_entry_path(&self, user_id: &str, object_id: &str, key: &str) -> Result<PathBuf> {
        if user_id.is_empty() || !is_sha256_hex(object_id) || !validate_cache_key(key) {
            return Err(MediaError::bad("invalid cache entry scope"));
        }
        // user_id 先哈希成单段，避免任意用户名字符串参与路径拼接；object_id 已
        // 校验为 64 位 hex，key 已校验为无分隔符的安全单段。
        let user_scope = hex::encode(Sha256::digest(user_id.as_bytes()));
        let cache_root = self.root.join(CACHE_DIR);
        let scope = cache_root.join(user_scope).join(object_id);
        let path = scope.join(key);
        // 词法组件检查（不跟随符号链接）：最终路径必须在 cache/<user>/<object> 内。
        if !path_within(&scope, &path) || !path_within(&cache_root, &scope) {
            return Err(MediaError::bad("cache path escapes its scope"));
        }
        Ok(path)
    }
}

/// Hash a file without loading it: fixed-size buffer, constant memory.
pub fn stream_digest_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; STREAM_BUFFER_BYTES];
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    Ok(hex::encode(hasher.finalize()))
}

/// Disk usage of a staging tree, used by the upload quota and cache planner.
pub fn tree_bytes(root: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(root) else {
        return 0;
    };
    entries
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| entry.metadata().ok())
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn path_building_rejects_non_content_ids() {
        let dir = std::env::temp_dir().join(format!("wxlike-media-store-{}", random_hex(4)));
        let store = LocalObjectStore::new(&dir).unwrap();
        assert!(store.put_bytes("../../etc/passwd", b"x").await.is_err());
        assert!(matches!(
            store.size("../../x").await,
            Err(MediaError::NotFound)
        ));
        assert!(store.upload_path("../escape").ends_with("invalid.part"));
        std::fs::remove_dir_all(dir).ok();
    }

    #[tokio::test]
    async fn dedup_and_range_reads_are_real() {
        let dir = std::env::temp_dir().join(format!("wxlike-media-range-{}", random_hex(4)));
        let store = LocalObjectStore::new(&dir).unwrap();
        let bytes = b"hello media world";
        let id = crate::ids::sha256_hex(bytes);
        store.put_bytes(&id, bytes).await.unwrap();
        store.put_bytes(&id, bytes).await.unwrap();
        assert_eq!(store.size(&id).await.unwrap(), Some(bytes.len() as u64));
        let got = store.read_range(&id, 6, 5).await.unwrap().unwrap();
        assert_eq!(got, b"media");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn cache_entry_path_is_scoped_to_user_and_object() {
        let dir = std::env::temp_dir().join(format!("wxlike-media-cache-scope-{}", random_hex(4)));
        let store = LocalObjectStore::new(&dir).unwrap();
        let oid = crate::ids::sha256_hex(b"cache-object");
        let user_scope = hex::encode(Sha256::digest(b"u1"));
        let path = store.cache_entry_path("u1", &oid, "download-1").unwrap();
        let expected = dir
            .join(CACHE_DIR)
            .join(&user_scope)
            .join(&oid)
            .join("download-1");
        assert_eq!(path, expected);
        assert!(path.starts_with(dir.join(CACHE_DIR)));
        // 同 key 不同 user 必须落到不同作用域，不得互相覆盖/删除。
        let other_user = store.cache_entry_path("u2", &oid, "download-1").unwrap();
        assert_ne!(path, other_user);
        // 同 user 同 key 不同 object 也必须隔离。
        let other_obj = store
            .cache_entry_path("u1", &crate::ids::sha256_hex(b"other"), "download-1")
            .unwrap();
        assert_ne!(path, other_obj);
        // 非法作用域输入一律报错，不产生路径。
        assert!(store.cache_entry_path("", &oid, "k").is_err());
        assert!(store.cache_entry_path("u1", "not-a-sha256", "k").is_err());
        assert!(store.cache_entry_path("u1", &oid, ".").is_err());
        assert!(store.cache_entry_path("u1", &oid, "../x").is_err());
        assert!(store.cache_entry_path("u1", &oid, "a/b").is_err());
        assert!(store.cache_entry_path("u1", &oid, ".hidden").is_err());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn cache_path_rejects_invalid_token_without_shared_invalid_sink() {
        let dir = std::env::temp_dir().join(format!("wxlike-media-cache-token-{}", random_hex(4)));
        let store = LocalObjectStore::new(&dir).unwrap();
        assert!(store.cache_path("verify-ab12cd").is_ok());
        assert!(store.cache_path(".").is_err());
        assert!(store.cache_path("a/b").is_err());
        assert!(store.cache_path("../escape").is_err());
        // 非法 key 绝不能回退成共享的 cache/invalid。
        assert!(!dir.join(CACHE_DIR).join("invalid").exists());
        std::fs::remove_dir_all(dir).ok();
    }
}
