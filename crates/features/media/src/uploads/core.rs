//! Resumable, idempotent upload sessions.
//!
//! A session owns one staging file. Chunks must land at the current offset;
//! replaying an already accepted chunk is a no-op when its digest matches.
//! Completing streams the staging file through SHA-256 (fixed buffer, so a
//! 1 GiB upload never becomes a 1 GiB `Vec`) and only then publishes the
//! content-addressed object.

use std::io::{Seek as _, SeekFrom, Write as _};

use serde::{Deserialize, Serialize};
use wxlike_sqlstore::{params, OptionalExtension as _};

use crate::access::object_by_id_conn;
use crate::db::now_ms;
use crate::error::{MediaError, Result};
use crate::ids;
use crate::model::{Purpose, UploadStatus};
use crate::store::stream_digest_file;
use crate::MediaService;

/// uploads 表行映射里 expires_at 的列序号。
const COL_EXPIRES_AT: usize = 11;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct MediaCapabilities {
    pub max_object_bytes: u64,
    pub max_chunk_bytes: u64,
    pub max_user_bytes: u64,
    pub session_ttl_ms: i64,
    pub signed_url_ttl_ms: i64,
    pub max_share_ttl_ms: i64,
    pub max_page_limit: u32,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct UploadStart {
    pub purpose: Purpose,
    pub name: String,
    pub size: u64,
    pub mime: String,
    #[serde(default)]
    pub digest: String,
    /// 语音时长（毫秒）。仅 `purpose=voice` 时校验；缺省/0 表示上传会话不携带，
    /// 权威时长仍以消息层 `msg.send` 的 `duration_ms` 为准（媒体 blob 本身不存元数据）。
    #[serde(default)]
    pub duration_ms: Option<u32>,
    /// 语音波形（40 格 0..=100）。仅 `purpose=voice` 时校验，规则与消息层一致。
    #[serde(default)]
    pub waveform: Option<Vec<u8>>,
}

/// 语音上传会话的元数据校验：复用既有常量（`VOICE_MAX_MS` 与 core 的 40 格）。
/// 非 voice 用途直接放行；voice 用途下字段若提供则必须合法（不强制，避免打断
/// 既有 file/attachment 上传与秒传路径）。
pub fn validate_voice_upload_meta(
    purpose: Purpose,
    duration_ms: Option<u32>,
    waveform: Option<&[u8]>,
) -> Result<()> {
    if purpose != Purpose::Voice {
        return Ok(());
    }
    if let Some(duration) = duration_ms {
        if duration == 0 || duration > crate::model::VOICE_MAX_MS {
            return Err(MediaError::bad("voice duration is out of range"));
        }
    }
    if let Some(bars) = waveform {
        if bars.len() != wxlike_core::msgmeta::limits::WAVEFORM_BARS
            || bars.iter().any(|b| *b > 100)
        {
            return Err(MediaError::bad("voice waveform must be 40 bars in 0..=100"));
        }
    }
    Ok(())
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct UploadSession {
    pub upload_id: String,
    pub purpose: Purpose,
    pub name: String,
    pub mime: String,
    pub declared_size: u64,
    pub offset: u64,
    pub chunk_size: u64,
    pub status: UploadStatus,
    pub expires_at: i64,
    pub object_id: Option<String>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct UploadProgress {
    pub upload_id: String,
    pub offset: u64,
    pub declared_size: u64,
    pub complete: bool,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct CompletedUpload {
    pub object_id: String,
    pub file_id: String,
    pub size: u64,
    pub digest: String,
    pub mime: String,
    pub newly_stored: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct UploadRow {
    pub(crate) upload_id: String,
    pub(crate) owner: String,
    pub(crate) purpose: Purpose,
    pub(crate) name: String,
    pub(crate) mime: String,
    declared_size: u64,
    declared_digest: String,
    offset: u64,
    chunk_size: u64,
    status: UploadStatus,
    object_id: Option<String>,
    expires_at: i64,
}

fn purpose_cap(purpose: Purpose, configured: u64) -> u64 {
    let specific = match purpose {
        Purpose::Voice => crate::model::VOICE_MAX_BYTES,
        Purpose::Sticker => crate::model::STICKER_MAX_BYTES,
        _ => configured,
    };
    specific.min(configured)
}

fn row_from_sql(
    row: &wxlike_sqlstore::Row,
) -> std::result::Result<UploadRow, wxlike_sqlstore::Error> {
    Ok(UploadRow {
        upload_id: row.get(0)?,
        owner: row.get(1)?,
        purpose: Purpose::parse(&row.get::<_, String>(2)?).map_err(crate::sql_conversion_error)?,
        name: row.get(3)?,
        mime: row.get(4)?,
        declared_size: row.get::<_, i64>(5)?.max(0) as u64,
        declared_digest: row.get(6)?,
        offset: row.get::<_, i64>(7)?.max(0) as u64,
        chunk_size: row.get::<_, i64>(8)?.max(0) as u64,
        status: UploadStatus::parse(&row.get::<_, String>(9)?)
            .map_err(crate::sql_conversion_error)?,
        object_id: row.get(10)?,
        expires_at: row.get(COL_EXPIRES_AT)?,
    })
}

fn session_of(row: UploadRow) -> UploadSession {
    UploadSession {
        upload_id: row.upload_id,
        purpose: row.purpose,
        name: row.name,
        mime: row.mime,
        declared_size: row.declared_size,
        offset: row.offset,
        chunk_size: row.chunk_size,
        status: row.status,
        expires_at: row.expires_at,
        object_id: row.object_id,
    }
}

/// 上传体积两道闸：先过该用途的硬上限（`PayloadTooLarge`），再过用户总配额
/// （`QuotaExceeded`）。顺序与历史行为一致。
fn validate_start_size(size: u64, purpose_cap: u64, user_cap: u64) -> Result<()> {
    if size == 0 || size > purpose_cap {
        return Err(MediaError::PayloadTooLarge);
    }
    if size > user_cap {
        return Err(MediaError::QuotaExceeded);
    }
    Ok(())
}

/// [`MediaService::insert_upload_row`] 的全部入参：上传会话行的各列。
#[derive(Debug, Clone, Copy)]
struct InsertUploadRowInput<'a> {
    owner_id: &'a str,
    upload_id: &'a str,
    purpose: &'a str,
    name: &'a str,
    mime: &'a str,
    size: u64,
    declared_digest: &'a str,
    chunk_size: u64,
    expires_at: i64,
    now: i64,
}

impl MediaService {
    pub async fn upload_start(&self, owner_id: &str, req: UploadStart) -> Result<UploadSession> {
        let name = ids::validate_name(&req.name)?;
        let mime = ids::validate_mime(&req.mime)?;
        ids::validate_declared_digest(&req.digest)?;
        validate_voice_upload_meta(req.purpose, req.duration_ms, req.waveform.as_deref())?;
        let cap = purpose_cap(req.purpose, self.config.max_object_bytes);
        validate_start_size(req.size, cap, self.config.max_user_bytes)?;
        self.check_upload_quota(owner_id, req.size).await?;
        let now = now_ms();
        let upload_id = ids::opaque_id("up");
        let chunk_size = self.config.max_chunk_bytes.max(1);
        let expires_at = now + self.config.session_ttl_ms;
        let declared = req.digest.to_ascii_lowercase();
        self.insert_upload_row(&InsertUploadRowInput {
            owner_id,
            upload_id: &upload_id,
            purpose: req.purpose.as_str(),
            name: &name,
            mime: &mime,
            size: req.size,
            declared_digest: &declared,
            chunk_size,
            expires_at,
            now,
        })
        .await?;
        self.attach_if_instant(owner_id, &upload_id, &declared, req.size)
            .await?;
        self.upload_status(owner_id, &upload_id).await
    }

    /// 落一条 `open` 状态的上传会话行；`offset` 初始为 0、`object_id` 为 NULL。
    async fn insert_upload_row(&self, input: &InsertUploadRowInput<'_>) -> Result<()> {
        let InsertUploadRowInput {
            owner_id,
            upload_id,
            purpose,
            name,
            mime,
            size,
            declared_digest,
            chunk_size,
            expires_at,
            now,
        } = *input;
        self.db
            .conn()
            .execute(
                "INSERT INTO media_upload (upload_id, owner, purpose, name, mime, declared_size, declared_digest, \"offset\", chunk_size, status, object_id, expires_at, created_at, updated_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, 0, ?8, 'open', NULL, ?9, ?10, ?10)",
                params![
                    upload_id,
                    owner_id,
                    purpose,
                    name,
                    mime,
                    size as i64,
                    declared_digest,
                    chunk_size as i64,
                    expires_at,
                    now
                ],
            )
            .await?;
        Ok(())
    }

    /// 秒传：摘要对应的对象已经就绪、字节确实还在媒体仓里，就把这次会话直接落成
    /// `completed`——客户端因此一个分片都不用送，后续 `upload_complete` 走已完成分支
    /// 返回 `file_id`（`newly_stored: false`）。
    ///
    /// 三个条件必须同时成立：`status = 'ready'`、声明大小与对象一致、store 里真取得出
    /// 这个对象。任何一条不满足就退回正常上传路径——宁可多传一次，也不能把引用挂到
    /// 取不出字节的行上。第二个上传者不会新增 `media_object` 行（`ON CONFLICT DO NOTHING`
    /// 保留首次的 owner 与 mime），只多一条 `media_ref` 与一行 `media_file`。
    async fn attach_if_instant(
        &self,
        owner_id: &str,
        upload_id: &str,
        digest: &str,
        size: u64,
    ) -> Result<()> {
        let record = object_by_id_conn(&self.db.conn(), digest).await?;
        let Some(record) = record else {
            return Ok(());
        };
        if record.status != "ready"
            || record.size != size
            || self.store.size(digest).await?.is_none()
        {
            return Ok(());
        }
        // 秒传不能仅凭 sha256+size 就给新上传者挂可读引用：摘要与大小是可被
        // 猜中/泄露的元数据，不构成对他人私密对象的持有证明。必须先确认调用方对
        // 该既有对象有读权限（属主，或既有 audience 引用授权）。未授权的跨用户
        // 命中退回正常分片上传，由调用方实际上传字节完成持有证明；授权判定本身的
        // 意外错误（如 DB 故障）继续上抛，绝不静默当成"无权限"。
        match self.authorize_read(owner_id, digest).await {
            Ok(_grant) => {}
            Err(MediaError::Forbidden) | Err(MediaError::NotFound) => return Ok(()),
            Err(other) => return Err(other),
        }
        let _lifecycle = self.object_lifecycle.lock().await;
        let row = self.upload_row(owner_id, upload_id).await?;
        self.finish_upload_locked(&row, digest, size)
            .await
            .map(|_| ())
    }

    async fn check_upload_quota(&self, owner_id: &str, incoming: u64) -> Result<()> {
        let used: i64 = self
            .db
            .conn()
            .query_row(
                "SELECT CAST((SELECT COALESCE(SUM(size), 0) FROM media_object WHERE owner = ?1 AND status = 'ready') + (SELECT COALESCE(SUM(declared_size), 0) FROM media_upload WHERE owner = ?1 AND status = 'open') AS BIGINT)",
                params![owner_id],
                |row| row.get(0),
            )
            .await?;
        let total = (used.max(0) as u64).saturating_add(incoming);
        if total > self.config.max_user_bytes {
            return Err(MediaError::QuotaExceeded);
        }
        Ok(())
    }

    async fn upload_row(&self, owner_id: &str, upload_id: &str) -> Result<UploadRow> {
        let row = self
            .db
            .conn()
            .query_row(
                "SELECT upload_id, owner, purpose, name, mime, declared_size, declared_digest, \"offset\", chunk_size, status, object_id, expires_at FROM media_upload WHERE upload_id = ?1",
                params![upload_id],
                row_from_sql,
            )
            .await
            .optional()?;
        match row {
            Some(row) if row.owner == owner_id => Ok(row),
            _ => Err(MediaError::NotFound),
        }
    }

    pub async fn upload_status(&self, owner_id: &str, upload_id: &str) -> Result<UploadSession> {
        let mut row = self.upload_row(owner_id, upload_id).await?;
        self.expire_if_needed(&mut row, now_ms()).await?;
        Ok(session_of(row))
    }

    async fn expire_if_needed(&self, row: &mut UploadRow, now: i64) -> Result<()> {
        if row.status == UploadStatus::Open && row.expires_at < now {
            self.mark_closed(&row.upload_id, UploadStatus::Expired, now)
                .await?;
            row.status = UploadStatus::Expired;
        }
        Ok(())
    }

    async fn mark_closed(&self, upload_id: &str, status: UploadStatus, now: i64) -> Result<()> {
        self.db
            .conn()
            .execute(
                "UPDATE media_upload SET status = ?1, updated_at = ?2 WHERE upload_id = ?3",
                params![status.as_str(), now, upload_id],
            )
            .await?;
        std::fs::remove_file(self.store.upload_path(upload_id)).ok();
        Ok(())
    }

    pub async fn upload_chunk(
        &self,
        owner_id: &str,
        upload_id: &str,
        offset: u64,
        bytes: &[u8],
        declared_digest: Option<&str>,
    ) -> Result<UploadProgress> {
        let mut row = self.upload_row(owner_id, upload_id).await?;
        let now = now_ms();
        self.expire_if_needed(&mut row, now).await?;
        if row.status != UploadStatus::Open {
            return Err(MediaError::Gone("upload is no longer open".into()));
        }
        let digest = ids::sha256_hex(bytes);
        if let Some(declared) = declared_digest.filter(|value| !value.is_empty()) {
            if !declared.eq_ignore_ascii_case(&digest) {
                return Err(MediaError::Tampered("chunk digest mismatch".into()));
            }
        }
        if let Some(progress) = self
            .replay_chunk(&row, offset, bytes.len() as u64, &digest)
            .await?
        {
            return Ok(progress);
        }
        self.validate_chunk_span(&row, offset, bytes.len() as u64)?;
        self.write_chunk(&row.upload_id, offset, bytes)?;
        self.record_chunk(&row, offset, bytes.len() as u64, &digest, now)
            .await?;
        Ok(UploadProgress {
            upload_id: row.upload_id,
            offset: offset + bytes.len() as u64,
            declared_size: row.declared_size,
            complete: false,
        })
    }

    async fn replay_chunk(
        &self,
        row: &UploadRow,
        offset: u64,
        len: u64,
        digest: &str,
    ) -> Result<Option<UploadProgress>> {
        if offset >= row.offset {
            return Ok(None);
        }
        let existing: Option<(i64, String)> = self
            .db
            .conn()
            .query_row(
                "SELECT len, digest FROM media_upload_chunk WHERE upload_id = ?1 AND chunk_off = ?2",
                params![row.upload_id, offset as i64],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .await
            .optional()?;
        match existing {
            Some((stored_len, stored_digest))
                if stored_len.max(0) as u64 == len && stored_digest == digest =>
            {
                Ok(Some(UploadProgress {
                    upload_id: row.upload_id.clone(),
                    offset: row.offset,
                    declared_size: row.declared_size,
                    complete: false,
                }))
            }
            _ => Err(MediaError::conflict(format!(
                "offset {offset} was already accepted with different bytes"
            ))),
        }
    }

    fn validate_chunk_span(&self, row: &UploadRow, offset: u64, len: u64) -> Result<()> {
        if len == 0 {
            return Err(MediaError::bad("chunk must not be empty"));
        }
        if len > row.chunk_size {
            return Err(MediaError::PayloadTooLarge);
        }
        if offset != row.offset {
            return Err(MediaError::conflict(format!(
                "expected offset {}, got {offset}",
                row.offset
            )));
        }
        if offset.saturating_add(len) > row.declared_size {
            return Err(MediaError::bad("chunk exceeds declared size"));
        }
        Ok(())
    }

    fn write_chunk(&self, upload_id: &str, offset: u64, bytes: &[u8]) -> Result<()> {
        let path = self.store.upload_path(upload_id);
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(path)?;
        file.seek(SeekFrom::Start(offset))?;
        file.write_all(bytes)?;
        file.flush()?;
        Ok(())
    }

    async fn record_chunk(
        &self,
        row: &UploadRow,
        offset: u64,
        len: u64,
        digest: &str,
        now: i64,
    ) -> Result<()> {
        let conn = self.db.conn();
        let inserted = conn
            .execute(
                "INSERT OR IGNORE INTO media_upload_chunk
             (upload_id, chunk_off, len, digest, received_at) VALUES(?1, ?2, ?3, ?4, ?5)",
                params![row.upload_id, offset as i64, len as i64, digest, now],
            )
            .await?;
        if inserted == 0 {
            return Err(MediaError::conflict("chunk already recorded"));
        }
        let moved = conn
            .execute(
                "UPDATE media_upload SET \"offset\" = ?1, updated_at = ?2 WHERE upload_id = ?3 AND \"offset\" = ?4 AND status = 'open'",
                params![(offset + len) as i64, now, row.upload_id, row.offset as i64],
            )
            .await?;
        if moved == 0 {
            return Err(MediaError::conflict("upload offset moved concurrently"));
        }
        Ok(())
    }

    pub async fn upload_cancel(&self, owner_id: &str, upload_id: &str) -> Result<UploadSession> {
        let mut row = self.upload_row(owner_id, upload_id).await?;
        let now = now_ms();
        if row.status == UploadStatus::Open {
            self.mark_closed(upload_id, UploadStatus::Canceled, now)
                .await?;
            row.status = UploadStatus::Canceled;
        }
        Ok(session_of(row))
    }

    pub async fn upload_complete(
        &self,
        owner_id: &str,
        upload_id: &str,
        declared_digest: Option<&str>,
    ) -> Result<CompletedUpload> {
        let mut row = self.upload_row(owner_id, upload_id).await?;
        self.expire_if_needed(&mut row, now_ms()).await?;
        if row.status == UploadStatus::Completed {
            return self.completed_upload(&row).await;
        }
        if row.status != UploadStatus::Open {
            return Err(MediaError::Gone("upload is no longer open".into()));
        }
        if row.offset != row.declared_size {
            return Err(MediaError::conflict(format!(
                "upload incomplete: {} of {} bytes",
                row.offset, row.declared_size
            )));
        }
        let digest = self.effective_digest(&row, declared_digest)?;
        let temp = self.store.upload_path(upload_id);
        if !temp.exists() {
            return Err(MediaError::Gone("staged bytes are missing".into()));
        }
        let computed = stream_digest_file(&temp)?;
        if !computed.eq_ignore_ascii_case(&digest) {
            return Err(MediaError::Tampered("completed digest mismatch".into()));
        }
        let size = std::fs::metadata(&temp)?.len();
        if size != row.declared_size {
            return Err(MediaError::Tampered("staged size mismatch".into()));
        }
        let existed =
            self.store.size(&computed).await?.is_some() && self.object_exists(&computed).await?;
        self.store.put_file(&computed, &temp).await?;
        let file_id = self.finish_upload(&row, &computed, size).await?;
        std::fs::remove_file(&temp).ok();
        self.db
            .conn()
            .execute(
                "DELETE FROM media_upload_chunk WHERE upload_id = ?1",
                params![upload_id],
            )
            .await?;
        Ok(CompletedUpload {
            object_id: computed.clone(),
            file_id,
            size,
            digest: computed,
            mime: row.mime,
            newly_stored: !existed,
        })
    }

    fn effective_digest(&self, row: &UploadRow, supplied: Option<&str>) -> Result<String> {
        let value = supplied
            .filter(|value| !value.is_empty())
            .unwrap_or(&row.declared_digest)
            .to_ascii_lowercase();
        if !ids::is_sha256_hex(&value) {
            return Err(MediaError::bad("a sha256 digest is required to complete"));
        }
        Ok(value)
    }

    pub(crate) async fn object_exists(&self, object_id: &str) -> Result<bool> {
        Ok(object_by_id_conn(&self.db.conn(), object_id)
            .await?
            .is_some_and(|object| object.ready()))
    }

    async fn finish_upload(&self, row: &UploadRow, object_id: &str, size: u64) -> Result<String> {
        let _lifecycle = self.object_lifecycle.lock().await;
        self.finish_upload_locked(row, object_id, size).await
    }

    async fn completed_upload(&self, row: &UploadRow) -> Result<CompletedUpload> {
        let object_id = row
            .object_id
            .clone()
            .ok_or_else(|| MediaError::internal("completed upload lacks object"))?;
        let object = self.object(&object_id).await?;
        Ok(CompletedUpload {
            object_id,
            file_id: format!("file_{}", row.upload_id),
            size: object.size,
            digest: object.digest,
            mime: object.mime,
            newly_stored: false,
        })
    }

    /// Expire open sessions and delete their staging files. Returns how many
    /// sessions were closed; call from a periodic sweeper.
    pub async fn cleanup_expired_uploads(&self, now: i64) -> Result<usize> {
        let ids: Vec<String> = {
            let mut stmt = self.db.conn().prepare(
                "SELECT upload_id FROM media_upload WHERE status = 'open' AND expires_at < ?1",
            )?;
            let rows = stmt.query_map(params![now], |r| r.get(0)).await?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        for id in &ids {
            self.mark_closed(id, UploadStatus::Expired, now).await?;
        }
        Ok(ids.len())
    }
}
