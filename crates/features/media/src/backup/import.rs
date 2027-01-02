//! 备份导入与恢复：两阶段落地、条目游标、聊天快照、失败标记、回滚入口与密钥/对象暂存。

use super::container::cleanup_payloads;
use super::landing::{restored_object_conn, undo_landed_entries};
use super::*;

use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::access::object_by_id_conn;
use crate::db::now_ms;
use crate::error::{MediaError, Result};
use crate::ids;
use crate::MediaService;

impl MediaService {
    /// Verify then import, in two phases: every payload blob lands durably
    /// first (content address checked, fsynced, published, and its metadata +
    /// per-entry cursor flipped in one transaction), and only afterwards the
    /// chat cursor moves through the snapshot port. Any failure before the
    /// chat commit marks the backup `failed` so
    /// [`Self::rollback_backup_import`] can undo it; re-running after an
    /// interruption resumes at the first unimported entry.
    pub async fn import_backup(
        &self,
        user_id: &str,
        device_id: &str,
        package: &Path,
    ) -> Result<ImportOutcome> {
        let parsed = self.read_container(package, true)?;
        let manifest = parsed.manifest;
        ensure_supported_encryption(&manifest.encryption)?;
        if !manifest.chat_messages.is_empty() && !self.chat.is_configured() {
            return Err(MediaError::Unsupported(
                "chat snapshot port is not configured; refusing to import a backup with chat messages"
                    .into(),
            ));
        }
        self.register_import(user_id, &manifest, &parsed.package_digest)
            .await?;
        let mut outcome = ImportOutcome {
            backup_id: manifest.backup_id.clone(),
            state: STATE_IMPORTING.into(),
            ..Default::default()
        };
        let landed = self
            .run_import(
                user_id,
                device_id,
                &manifest,
                &parsed.payloads,
                &mut outcome,
            )
            .await;
        cleanup_payloads(&parsed.payloads);
        if let Err(err) = landed {
            self.mark_import_failed(&manifest.backup_id).await;
            return Err(err);
        }
        outcome.state = STATE_COMPLETED.into();
        Ok(outcome)
    }

    async fn run_import(
        &self,
        user_id: &str,
        device_id: &str,
        manifest: &BackupManifest,
        payloads: &[PathBuf],
        outcome: &mut ImportOutcome,
    ) -> Result<()> {
        for (entry, payload) in manifest.entries.iter().zip(payloads.iter()) {
            self.import_entry(user_id, &manifest.backup_id, entry, payload, outcome)
                .await?;
        }
        self.import_chat(user_id, device_id, manifest, outcome)
            .await?;
        self.finish_import(&manifest.backup_id, outcome).await
    }

    async fn register_import(
        &self,
        user_id: &str,
        manifest: &BackupManifest,
        digest: &str,
    ) -> Result<()> {
        let manifest_json = serde_json::to_string(manifest)?;
        let now = now_ms();
        let mut tx = self.db.pool().begin().await?;
        let existing_owner: Option<String> =
            sqlx::query_scalar("SELECT owner FROM media.media_backup WHERE backup_id = $1")
                .bind(manifest.backup_id.clone())
                .fetch_optional(&mut *tx)
                .await?;
        if existing_owner.is_some_and(|owner| owner != user_id) {
            return Err(MediaError::Forbidden);
        }
        sqlx::query(
            "INSERT INTO media.media_backup
                (backup_id, owner, state, manifest, package_path, package_digest,
                 created_at, updated_at)
             VALUES ($1, $2, $3, $4, '', $5, $6, $6)
             ON CONFLICT(backup_id) DO UPDATE SET state = $3, updated_at = $6",
        )
        .bind(manifest.backup_id.clone())
        .bind(user_id)
        .bind(STATE_IMPORTING)
        .bind(manifest_json)
        .bind(digest)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        for entry in &manifest.entries {
            sqlx::query(
                "INSERT INTO media.media_backup_entry
                    (backup_id, entry_idx, object_id, digest, size, imported)
                 VALUES ($1, $2, $3, $3, $4, 0) ON CONFLICT DO NOTHING",
            )
            .bind(manifest.backup_id.clone())
            .bind(i64::from(entry.index))
            .bind(entry.object_id.clone())
            .bind(entry.size as i64)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Land one entry durably **before** moving its cursor: the blob is
    /// content-checked and published (fsynced inside the store), then object
    /// row, retention ref, file row and `imported = 1` commit as one
    /// transaction guarded by the backup still being in `importing`.
    async fn import_entry(
        &self,
        user_id: &str,
        backup_id: &str,
        entry: &BackupEntry,
        payload: &Path,
        outcome: &mut ImportOutcome,
    ) -> Result<()> {
        let (imported, state) = self.entry_cursor(backup_id, entry.index).await?;
        if state != STATE_IMPORTING {
            return Err(MediaError::conflict(format!(
                "import {backup_id} is no longer in state {state}"
            )));
        }
        if imported != 0 {
            outcome.skipped += 1;
            std::fs::remove_file(payload).ok();
            return Ok(());
        }
        // "already present" means *usable*: a ready row **and** its bytes on
        // the store. A soft-deleted row (e.g. left by an earlier rollback of
        // this backup) is re-landed, not counted as dedup.
        let existed = self
            .entry_content_present(&entry.object_id, entry.size)
            .await?;
        if !existed {
            self.land_entry_blob(entry, payload).await?;
        }
        std::fs::remove_file(payload).ok();
        self.commit_entry_cursor(user_id, backup_id, entry).await?;
        if existed {
            outcome.deduped += 1;
        } else {
            outcome.imported += 1;
        }
        Ok(())
    }

    async fn entry_cursor(&self, backup_id: &str, index: u32) -> Result<(i64, String)> {
        let row: Option<(i64, String)> = sqlx::query_as(
            "SELECT e.imported, b.state
             FROM media.media_backup_entry e
             JOIN media.media_backup b ON b.backup_id = e.backup_id
             WHERE e.backup_id = $1 AND e.entry_idx = $2",
        )
        .bind(backup_id)
        .bind(i64::from(index))
        .fetch_optional(self.db.pool())
        .await?;
        row.ok_or_else(|| MediaError::NotFound)
    }

    async fn entry_content_present(&self, object_id: &str, size: u64) -> Result<bool> {
        let row = object_by_id_conn(self.db.pool(), object_id).await?;
        Ok(row.is_some_and(|object| object.ready())
            && self
                .store
                .size(object_id)
                .await?
                .is_some_and(|stored| stored == size))
    }

    async fn land_entry_blob(&self, entry: &BackupEntry, payload: &Path) -> Result<()> {
        let digest = crate::store::stream_digest_file(payload)?;
        if digest != entry.object_id {
            std::fs::remove_file(payload).ok();
            return Err(MediaError::Tampered("entry digest mismatch".into()));
        }
        self.store.put_file(&entry.object_id, payload).await?;
        Ok(())
    }

    async fn commit_entry_cursor(
        &self,
        user_id: &str,
        backup_id: &str,
        entry: &BackupEntry,
    ) -> Result<()> {
        let mut tx = self.db.pool().begin().await?;
        let guarded: String =
            sqlx::query_scalar("SELECT state FROM media.media_backup WHERE backup_id = $1")
                .bind(backup_id)
                .fetch_one(&mut *tx)
                .await?;
        if guarded != STATE_IMPORTING {
            return Err(MediaError::conflict(format!(
                "import {backup_id} changed state under it"
            )));
        }
        let now = now_ms();
        restored_object_conn(&mut *tx, user_id, backup_id, entry, now).await?;
        sqlx::query(
            "UPDATE media.media_backup_entry SET imported = 1
             WHERE backup_id = $1 AND entry_idx = $2",
        )
        .bind(backup_id)
        .bind(i64::from(entry.index))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn import_chat(
        &self,
        user_id: &str,
        device_id: &str,
        manifest: &BackupManifest,
        outcome: &mut ImportOutcome,
    ) -> Result<()> {
        // Claim the chat phase **before** handing messages to the port.
        // Rollback only accepts importing/failed, so once this CAS succeeds a
        // concurrent rollback can no longer delete blobs the chat side may
        // already reference. There is no cross-database transaction between
        // media and chat; this state flip is the hand-off point.
        let claimed = sqlx::query(
            "UPDATE media.media_backup SET state = $1, updated_at = $2
             WHERE backup_id = $3 AND state = $4",
        )
        .bind(STATE_CHAT_COMMITTING)
        .bind(now_ms())
        .bind(manifest.backup_id.clone())
        .bind(STATE_IMPORTING)
        .execute(self.db.pool())
        .await?;
        if claimed.rows_affected() == 0 {
            return Err(MediaError::conflict(format!(
                "import {} lost its state race before chat hand-off",
                manifest.backup_id
            )));
        }
        let report = self
            .chat
            .import(user_id, device_id, &manifest.chat_messages)?;
        outcome.chat_imported = report.imported;
        outcome.chat_conflicts = report.conflicts;
        // The port reported success: only now is the chat cursor committed.
        // If this CAS loses, the state is not chat_committed and the caller
        // must not treat the import as completed.
        let committed = sqlx::query(
            "UPDATE media.media_backup SET state = $1, updated_at = $2
             WHERE backup_id = $3 AND state = $4",
        )
        .bind(STATE_CHAT_COMMITTED)
        .bind(now_ms())
        .bind(manifest.backup_id.clone())
        .bind(STATE_CHAT_COMMITTING)
        .execute(self.db.pool())
        .await?;
        if committed.rows_affected() == 0 {
            return Err(MediaError::conflict(format!(
                "import {} lost its state race during chat hand-off",
                manifest.backup_id
            )));
        }
        Ok(())
    }

    async fn finish_import(&self, backup_id: &str, outcome: &mut ImportOutcome) -> Result<()> {
        let changed = sqlx::query(
            "UPDATE media.media_backup SET state = $1, updated_at = $2
             WHERE backup_id = $3 AND state = $4",
        )
        .bind(STATE_COMPLETED)
        .bind(now_ms())
        .bind(backup_id)
        .bind(STATE_CHAT_COMMITTED)
        .execute(self.db.pool())
        .await?;
        if changed.rows_affected() == 0 {
            return Err(MediaError::conflict(format!(
                "import {backup_id} lost its state race"
            )));
        }
        outcome.state = STATE_COMPLETED.into();
        Ok(())
    }

    /// Best-effort bookkeeping after a failed restore: demote `importing` to
    /// `failed` so a rollback is allowed. A `chat_committed` row is **not**
    /// demoted — the cursor already moved, recovery there is a resume, not a
    /// rollback.
    async fn mark_import_failed(&self, backup_id: &str) {
        let _ = sqlx::query(
            "UPDATE media.media_backup SET state = $1, updated_at = $2
             WHERE backup_id = $3 AND state = $4",
        )
        .bind(STATE_FAILED)
        .bind(now_ms())
        .bind(backup_id)
        .bind(STATE_IMPORTING)
        .execute(self.db.pool())
        .await;
    }

    /// Undo a restore that failed before the chat cursor moved. Drops the
    /// synthetic file rows and refs this import created, frees objects only
    /// when nothing else references them (deduplicated content survives), and
    /// resets the per-entry cursors so a re-import starts from scratch.
    ///
    /// "Back to the pre-restore state" also covers the crash window between
    /// *publishing a blob* and *flipping its cursor*: those bytes exist on the
    /// store while no `media_object` row and no cursor claim them, so leaving
    /// them behind would be an unreferenced leak the next import cannot see.
    /// They are swept here — but only when nothing outside this restore
    /// references the content, so a local original with the same address
    /// survives.
    pub async fn rollback_backup_import(
        &self,
        user_id: &str,
        backup_id: &str,
    ) -> Result<RollbackOutcome> {
        if backup_id.is_empty() || backup_id.len() > ids::MAX_NAME_CHARS {
            return Err(MediaError::bad("backup id is out of range"));
        }
        let (affected, orphaned, removed_files, reset_entries) =
            self.rollback_restore_landing(user_id, backup_id).await?;
        let mut outcome = RollbackOutcome {
            backup_id: backup_id.to_string(),
            state: STATE_ROLLED_BACK.into(),
            removed_files,
            reset_entries,
            ..Default::default()
        };
        for object_id in affected {
            if self.gc_object(&object_id).await? {
                outcome.removed_objects += 1;
            } else {
                outcome.kept_objects += 1;
            }
        }
        outcome.removed_objects += self.sweep_unclaimed_landing(&orphaned).await?;
        Ok(outcome)
    }

    /// Physical half of the crash-window sweep, outside the transaction (like
    /// [`Self::gc_object`]): free bytes that were published but never cursored
    /// and that the metadata plane proved unclaimed.
    async fn sweep_unclaimed_landing(&self, object_ids: &[String]) -> Result<u32> {
        let mut freed = 0u32;
        for object_id in object_ids {
            if self.store.delete(object_id).await? {
                freed += 1;
            }
        }
        Ok(freed)
    }

    /// Transactional half of [`Self::rollback_backup_import`]: claim the row
    /// (only `importing`/`failed` are rollback-able — a completed restore is
    /// accepted history, and `chat_committed` means the cursor already moved),
    /// undo every landed entry's metadata and flip the row to `rolled_back`.
    /// Physical freeing happens outside, via ref-counted GC.
    async fn rollback_restore_landing(
        &self,
        user_id: &str,
        backup_id: &str,
    ) -> Result<(Vec<String>, Vec<String>, u32, u32)> {
        let mut tx = self.db.pool().begin().await?;
        let row: Option<(String, String)> =
            sqlx::query_as("SELECT owner, state FROM media.media_backup WHERE backup_id = $1")
                .bind(backup_id)
                .fetch_optional(&mut *tx)
                .await?;
        let (owner, state) = row.ok_or(MediaError::NotFound)?;
        if owner != user_id {
            return Err(MediaError::NotFound);
        }
        let claimed = sqlx::query(
            "UPDATE media.media_backup SET state = $1, updated_at = $2
             WHERE backup_id = $3 AND state IN ($4, $5)",
        )
        .bind(STATE_ROLLING_BACK)
        .bind(now_ms())
        .bind(backup_id)
        .bind(STATE_IMPORTING)
        .bind(STATE_FAILED)
        .execute(&mut *tx)
        .await?;
        if claimed.rows_affected() == 0 {
            return Err(MediaError::conflict(format!(
                "backup {state} is not rollback-able (resume it instead)"
            )));
        }
        let (landed, orphaned, removed_files) =
            undo_landed_entries(&mut *tx, user_id, backup_id).await?;
        sqlx::query(
            "UPDATE media.media_backup SET state = $1, updated_at = $2
             WHERE backup_id = $3 AND state = $4",
        )
        .bind(STATE_ROLLED_BACK)
        .bind(now_ms())
        .bind(backup_id)
        .bind(STATE_ROLLING_BACK)
        .execute(&mut *tx)
        .await?;
        let reset_entries = landed.len() as u32;
        tx.commit().await?;
        Ok((landed, orphaned, removed_files, reset_entries))
    }

    /// Restore keys through the G02 escrow port. The package never contains key
    /// material, only the reference recorded in its manifest.
    pub fn restore_backup_keys(
        &self,
        user_id: &str,
        backup_id: &str,
        package: &Path,
    ) -> Result<String> {
        let manifest = self.read_manifest_only(package)?;
        ensure_supported_encryption(&manifest.encryption)?;
        if manifest.backup_id != backup_id {
            return Err(MediaError::bad("package does not match backup id"));
        }
        if manifest.encryption.key_ref.is_empty() {
            return Err(MediaError::Unsupported("backup has no escrowed key".into()));
        }
        self.keys
            .restore_from_reference(user_id, package, &manifest.encryption.key_ref)?;
        Ok(manifest.encryption.key_ref)
    }

    /// Copy an uploaded backup package into a private work file. The object is
    /// authorized as the caller's own upload, so a foreign object id cannot be
    /// passed to the importer.
    pub async fn stage_backup_object(&self, user_id: &str, object_id: &str) -> Result<PathBuf> {
        let grant = self.authorize_read(user_id, object_id).await?;
        if grant.object.owner != user_id {
            return Err(MediaError::Forbidden);
        }
        let path = self
            .store
            .cache_path(&format!("stage-{}", ids::random_hex(8)))?;
        let Some(mut source) = self.store.open(&grant.object.object_id).await? else {
            return Err(MediaError::NotFound);
        };
        let mut target = std::fs::File::create(&path)?;
        std::io::copy(&mut source, &mut target)?;
        target.flush()?;
        Ok(path)
    }

    pub async fn verify_backup_object(
        &self,
        user_id: &str,
        object_id: &str,
    ) -> Result<BackupSummary> {
        let path = self.stage_backup_object(user_id, object_id).await?;
        let result = self.verify_backup(&path);
        std::fs::remove_file(&path).ok();
        result
    }

    pub async fn import_backup_object(
        &self,
        user_id: &str,
        device_id: &str,
        object_id: &str,
    ) -> Result<ImportOutcome> {
        let path = self.stage_backup_object(user_id, object_id).await?;
        let result = self.import_backup(user_id, device_id, &path).await;
        std::fs::remove_file(&path).ok();
        result
    }
}
