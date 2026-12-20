//! Backup containers, resumable restore and cache-capacity planning.
//!
//! Wire format (little endian):
//!
//! ```text
//! "WXBK" | version u16 | manifest_len u32 | manifest JSON | payload... | sha256(all previous)
//! ```
//!
//! The trailer digest detects tampering; every payload object is additionally
//! checked against its content address on import, so a truncated or reordered
//! package cannot publish a wrong blob. Encryption metadata only carries a
//! `key_ref` into G02 — private keys never enter the package.
//!
//! Import is resumable **and** rollback-able, with a strict two-phase order:
//! 1. *land on disk first* — every payload blob is content-checked, fsynced and
//!    published, then its `media_object` row, retention ref, file row and
//!    per-entry import cursor flip together in one immediate transaction;
//! 2. *then move the cursor* — the chat snapshot (message seq / history truth)
//!    is handed to the injected snapshot port only after all blobs landed, and
//!    the backup row moves `importing -> chat_committed -> completed`.
//!
//! A failure before the chat cursor moved leaves state `failed`;
//! [`crate::MediaService::rollback_backup_import`] then undoes the landing (restore
//! refs/files dropped, objects freed only when nothing else references them,
//! per-entry cursors reset) so the same package can be re-imported cleanly.
//! Bytes that a crash published *before* the cursor of their own entry flipped
//! are freed by the same rollback — that is what makes "back to the pre-restore
//! state" literal, and they are only freed when no `media_object` row, ref,
//! file or share claims the content address.
//! A completed restore is never rolled back: undoing history that the user
//! already accepted would be data loss, not error recovery.
//!
//! Import keeps each entry's historical object id; blobs already present are
//! deduplicated rather than rewritten, and a re-run resumes at the first
//! unimported entry instead of letting a restore overwrite local truth.
//!
//! 拆分说明：导出打包在 `export`，导入/恢复/回滚在 `import`，备份包线格式
//! 与容器读取在 `container`，缓存容量计划在 `cache`，落地 SQL 辅助在
//! `landing`；本模块保留共享常量、数据形状、端口与构造原语。公开路径
//! `crate::features::media::backup::*` 与 `wxlike_media::backup::*` 不变。

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::{MediaError, Result};
use crate::{GIB, MIB};

mod cache;
mod container;
mod export;
mod import;
mod landing;

// 内联测试在本模块，经测试模块内的 `use super::*` 访问跨子模块校验函数。
#[cfg(test)]
use container::validate_manifest;
pub const BACKUP_MAGIC: &[u8; 4] = b"WXBK";
pub const BACKUP_VERSION: u16 = 1;
pub const BACKUP_HEADER_LEN: usize = 10;
pub const BACKUP_TRAILER_LEN: usize = 32;
pub const BACKUP_MAX_BYTES: u64 = 64 * GIB;
/// H-17：manifest 解析前不得按包内声明分配超过这个上限的内存。
pub const BACKUP_MANIFEST_MAX_BYTES: u64 = 64 * MIB;
pub const BACKUP_MAX_ENTRIES: usize = 100_000;
pub const BACKUP_PACKAGE_NAME: &str = "package.wxbk";
pub const BACKUP_FORMAT: &str = "wxlike-backup";
pub const CACHE_KEY_CHARS: usize = crate::store::CACHE_KEY_MAX_CHARS;
pub const CACHE_REASON_SERVER_COPY: &str = "server copy is ready and re-downloadable";
pub const CACHE_REASON_UNIQUE: &str = "no server copy; deleting would lose the only bytes";
pub const CACHE_REASON_STAGING: &str = "upload is still in flight";
/// Upper bound on how many missing objects one export plan reports; the scan
/// itself is bounded by [`BACKUP_MAX_ENTRIES`].
pub const PLAN_MAX_MISSING_REPORTED: usize = 64;

/// Import/backup lifecycle states stored in `media_backup.state`. Kept as
/// strings because the column predates this enum; the constants are the
/// single naming authority so a rollback guard and a writer can never drift.
pub const STATE_READY: &str = "ready";
pub const STATE_IMPORTING: &str = "importing";
pub const STATE_CHAT_COMMITTED: &str = "chat_committed";
/// 已把聊天游标的所有权从导入流程手里接走；此时回滚必须拒绝，
/// 否则会删掉聊天侧已经/即将引用的 blob。
pub const STATE_CHAT_COMMITTING: &str = "chat_committing";
pub const STATE_COMPLETED: &str = "completed";
pub const STATE_FAILED: &str = "failed";
pub const STATE_ROLLING_BACK: &str = "rolling_back";
pub const STATE_ROLLED_BACK: &str = "rolled_back";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EncryptionMode {
    None,
    ClientSide,
}

/// Key material is **not** part of this struct by construction. `key_ref` is an
/// opaque pointer the G02 escrow port resolves during restore.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct EncryptionMeta {
    pub mode: EncryptionMode,
    pub key_ref: String,
}

impl EncryptionMeta {
    pub fn plaintext() -> Self {
        Self {
            mode: EncryptionMode::None,
            key_ref: String::new(),
        }
    }

    pub fn client_side(key_ref: impl Into<String>) -> Self {
        Self {
            mode: EncryptionMode::ClientSide,
            key_ref: key_ref.into(),
        }
    }
}

/// H-39：真正实现客户端侧加密 envelope 之前，拒绝把明文 payload 标成
/// ClientSide。manifest 的声明必须和 payload 的实际加密方式一致。
fn ensure_supported_encryption(encryption: &EncryptionMeta) -> Result<()> {
    match encryption.mode {
        EncryptionMode::None => Ok(()),
        EncryptionMode::ClientSide => Err(MediaError::Unsupported(
            "client-side encryption is not implemented; refusing to label a plaintext payload as encrypted"
                .into(),
        )),
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BackupEntry {
    pub index: u32,
    pub object_id: String,
    pub size: u64,
    pub mime: String,
    pub name: String,
    pub category: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ChatSnapshotMessage {
    pub message_id: String,
    pub conv_id: String,
    pub seq: i64,
    pub sender: String,
    pub sent_at_ms: i64,
    pub body_ref: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BackupManifest {
    pub format: String,
    pub version: u16,
    pub backup_id: String,
    pub created_at: i64,
    pub device_id: String,
    pub encryption: EncryptionMeta,
    pub entries: Vec<BackupEntry>,
    pub chat_messages: Vec<ChatSnapshotMessage>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BackupSummary {
    pub backup_id: String,
    pub state: String,
    pub created_at: i64,
    pub entries: u32,
    pub total_bytes: u64,
    pub package_digest: String,
    pub package_bytes: u64,
    pub encryption: EncryptionMeta,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ChatImportReport {
    pub imported: u32,
    pub conflicts: u32,
    pub preserved_local_seq: u32,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportOutcome {
    pub backup_id: String,
    pub imported: u32,
    pub deduped: u32,
    pub skipped: u32,
    pub chat_imported: u32,
    pub chat_conflicts: u32,
    pub state: String,
}

/// One row of an export plan: what the package would contain and whether the
/// bytes are actually there to be packed.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct BackupPlanEntry {
    pub object_id: String,
    pub size: u64,
    pub mime: String,
    pub name: String,
    pub category: String,
    /// False when the ready `media_object` row has no (or a wrong-length) blob
    /// on the store — export would fail on this entry, so a plan with any
    /// missing object is not publishable.
    pub present: bool,
}

/// Dry-run answer to "what would a backup cost and can it succeed?". No files
/// are written and no `media_backup` row is created; the numbers come from the
/// same queries [`crate::MediaService::export_backup`] uses, so plan and product
/// cannot disagree.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct BackupPlan {
    pub owner: String,
    pub device_id: String,
    pub created_at: i64,
    pub entries: Vec<BackupPlanEntry>,
    pub payload_bytes: u64,
    pub estimated_package_bytes: u64,
    pub chat_messages: u32,
    pub missing_objects: Vec<String>,
    pub within_budget: bool,
    pub publishable: bool,
    pub encryption: EncryptionMeta,
}

/// Result of undoing a failed restore. Only the media half is ours: the chat
/// cursor never moved (rollback is refused once it did), so G02/G05 history
/// needs no compensating write.
#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct RollbackOutcome {
    pub backup_id: String,
    pub state: String,
    /// Landed entries whose `imported` cursor was reset back to 0.
    pub reset_entries: u32,
    /// Blobs freed because the restore was their last reference — both the
    /// cursor-advanced ones (ref-counted GC) and the crash-window leftovers of
    /// entries whose cursor never advanced (see [`STATE_FAILED`] landing).
    pub removed_objects: u32,
    /// Content kept because something outside this restore still needs it
    /// (deduplicated against a pre-existing copy).
    pub kept_objects: u32,
    pub removed_files: u32,
}

/// Chat data is owned by G02/G05. A restore must never renumber message ids or
/// seq values; the port reports conflicts instead of overwriting newer truth.
pub trait ChatSnapshotPort: Send + Sync {
    /// 端口是否真的接上了聊天域。默认 `true`；`NoChatSnapshot` 返回 `false`，
    /// 导入器据此对“包里有聊天记录”的备份 fail closed，而不是静默丢聊天。
    fn is_configured(&self) -> bool {
        true
    }

    fn snapshot(&self, _user_id: &str) -> Result<Vec<ChatSnapshotMessage>> {
        Ok(Vec::new())
    }

    fn import(
        &self,
        _user_id: &str,
        _device_id: &str,
        _messages: &[ChatSnapshotMessage],
    ) -> Result<ChatImportReport> {
        Ok(ChatImportReport::default())
    }
}

/// Private-key restore belongs to G02 as well. Implementations must unwrap the
/// key from escrow; this crate only passes the package path and `key_ref`.
pub trait KeyEscrowPort: Send + Sync {
    fn restore_from_reference(&self, user_id: &str, package: &Path, key_ref: &str) -> Result<()>;
}

pub struct NoChatSnapshot;
impl ChatSnapshotPort for NoChatSnapshot {
    fn is_configured(&self) -> bool {
        false
    }
}

pub struct NoKeyEscrow;
impl KeyEscrowPort for NoKeyEscrow {
    fn restore_from_reference(&self, _: &str, _: &Path, _: &str) -> Result<()> {
        Err(MediaError::Unsupported(
            "key escrow port is not configured".into(),
        ))
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CacheKind {
    Derived,
    Downloaded,
    UploadStaging,
    Unknown,
}

#[derive(Deserialize, Clone, Debug)]
pub struct CacheCandidate {
    pub key: String,
    #[serde(default)]
    pub object_id: Option<String>,
    pub bytes: u64,
    #[serde(default = "default_cache_kind")]
    pub kind: CacheKind,
}

fn default_cache_kind() -> CacheKind {
    CacheKind::Downloaded
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CacheEntry {
    pub key: String,
    pub object_id: Option<String>,
    pub bytes: u64,
    pub kind: CacheKind,
    pub recoverable: bool,
    pub reason: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CachePlan {
    pub budget_bytes: u64,
    pub total_bytes: u64,
    pub reclaim_bytes: u64,
    pub can_meet_budget: bool,
    pub entries: Vec<CacheEntry>,
    pub protected: Vec<CacheEntry>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_keys_reject_path_shapes() {
        use crate::store::validate_cache_key;
        assert!(validate_cache_key("download_1"));
        assert!(validate_cache_key("a.b"));
        assert!(!validate_cache_key("."));
        assert!(!validate_cache_key("../escape"));
        assert!(!validate_cache_key("a/b"));
        assert!(!validate_cache_key(""));
        assert!(!validate_cache_key(".hidden"));
    }

    #[test]
    fn manifest_rejects_reordered_entries() {
        let manifest = BackupManifest {
            format: BACKUP_FORMAT.into(),
            version: BACKUP_VERSION,
            backup_id: "bk_x".into(),
            created_at: 1,
            device_id: "dev".into(),
            encryption: EncryptionMeta::plaintext(),
            entries: vec![BackupEntry {
                index: 3,
                object_id: "a".repeat(64),
                size: 1,
                mime: "text/plain".into(),
                name: "a".into(),
                category: "file".into(),
            }],
            chat_messages: Vec::new(),
        };
        assert!(validate_manifest(&manifest).is_err());
    }
}
