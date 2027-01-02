//! 薄入口：`uploads` 的实现已迁入 `uploads/core.rs`；本文件声明子模块、
//! 再导出，并原位承载被门禁盯住的 `finish_upload_locked`（保持
//! `uploads.rs::finish_upload_locked` 键与 origin/main 对齐）。
mod core;

use wxlike_sqlstore::params;

use crate::access::{add_ref_conn, object_by_id_conn, RefSpec};
use crate::db::now_ms;
use crate::error::{MediaError, Result};
use crate::model::{category_for, Audience, RefType};
use crate::MediaService;

use core::UploadRow;

pub use core::*;

impl MediaService {
    /// Caller holds [`MediaService::object_lifecycle`]. The guard is what makes
    /// the blob-existence check and the `deleted -> ready` revival one atomic
    /// decision with respect to `gc_object`/`restore_file`.
    pub(crate) async fn finish_upload_locked(
        &self,
        row: &UploadRow,
        object_id: &str,
        size: u64,
    ) -> Result<String> {
        let existing = object_by_id_conn(&self.db.conn(), object_id).await?;
        if existing.as_ref().is_some_and(|object| !object.ready())
            && self.store.size(object_id).await?.is_none()
        {
            return Err(MediaError::Gone(
                "the object bytes are no longer available".into(),
            ));
        }
        let now = now_ms();
        let file_id = format!("file_{}", row.upload_id);
        let category = category_for(row.purpose, &row.mime);
        self.db
            .with_tx(|tx| async move {
                tx.execute(
                    "INSERT INTO media_object (object_id, owner, size, digest, mime, status, access_epoch, created_at) VALUES(?1, ?2, ?3, ?4, ?5, 'ready', 0, ?6) ON CONFLICT(object_id) DO UPDATE SET owner = excluded.owner, size = excluded.size, mime = excluded.mime, status = 'ready', deleted_at = NULL WHERE media_object.status = 'deleted'",
                    params![object_id, row.owner, size as i64, object_id, row.mime, now],
                )
                .await?;
                let audience = Audience::User {
                    id: row.owner.clone(),
                };
                let spec = RefSpec {
                    ref_type: RefType::File,
                    ext_id: &file_id,
                    owner: &row.owner,
                    audience: &audience,
                    purpose: row.purpose,
                };
                add_ref_conn(&tx, object_id, &spec, now).await?;
                tx.execute(
                    "INSERT OR IGNORE INTO media_file (file_id, object_id, owner, name, folder, category, size, created_at, updated_at) VALUES(?1, ?2, ?3, ?4, '', ?5, ?6, ?7, ?7)",
                    params![
                        file_id,
                        object_id,
                        row.owner,
                        row.name,
                        category,
                        size as i64,
                        now
                    ],
                )
                .await?;
                tx.execute(
                    "UPDATE media_upload SET status = 'completed', object_id = ?1, updated_at = ?2 WHERE upload_id = ?3",
                    params![object_id, now, row.upload_id],
                )
                .await?;
                Ok(file_id)
            })
            .await
    }
}
