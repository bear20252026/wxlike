//! 备份导出与打包：导出计划、容器写入、对象复制、包校验与下载路径。

use super::container::write_hashed;
use super::*;

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};
use wxlike_sqlstore::{params, OptionalExtension as _};

use crate::db::now_ms;
use crate::error::{MediaError, Result};
use crate::ids;
use crate::store::STREAM_BUFFER_BYTES;
use crate::MediaService;

impl MediaService {
    fn backup_work_dir(&self, backup_id: &str) -> PathBuf {
        self.store.work_path(backup_id)
    }

    fn backup_package_path(&self, backup_id: &str) -> PathBuf {
        self.backup_work_dir(backup_id).join(BACKUP_PACKAGE_NAME)
    }

    async fn owner_entries(&self, user_id: &str) -> Result<Vec<BackupEntry>> {
        let mut stmt = self.db.conn().prepare(
            // H-38：按**逻辑文件**的 owner 选，而不是物理 object 的 owner。
            // B 上传与 A 相同的字节时 object.owner 仍是 A，但 B 有
            // media_file；按 object owner 会让 B 的备份静默漏掉这份文件。
            // GROUP BY object_id：同一用户多次上传同一内容时物理 blob 只
            // 打包一次（manifest 里也只留一条 entry，选字典序最小的名字）。
            "SELECT o.object_id, o.size, o.mime,
                    COALESCE(MIN(f.name), ''), COALESCE(MIN(f.category), 'file')
             FROM media_file f
             JOIN media_object o ON o.object_id = f.object_id
             WHERE f.owner = ?1 AND o.status = 'ready'
             GROUP BY o.object_id, o.size, o.mime, o.created_at
             ORDER BY o.created_at, o.object_id
             LIMIT ?2",
        )?;
        let rows = stmt
            .query_map(params![user_id, BACKUP_MAX_ENTRIES as i64], |row| {
                Ok(BackupEntry {
                    index: 0,
                    object_id: row.get(0)?,
                    size: row.get::<_, i64>(1)?.max(0) as u64,
                    mime: row.get(2)?,
                    name: row.get(3)?,
                    category: row.get(4)?,
                })
            })
            .await?;
        let mut entries = rows.collect::<std::result::Result<Vec<_>, _>>()?;
        for (index, entry) in entries.iter_mut().enumerate() {
            entry.index = index as u32;
        }
        Ok(entries)
    }

    /// Export everything the user still owns. The package is a private work
    /// file; callers download it through [`Self::backup_package`] which checks
    /// ownership again. Runs the exact query sequence prepared by
    /// [`Self::plan_backup_export`], so a plan that said `publishable` lands a
    /// package with the same entry set and payload size.
    pub async fn export_backup(
        &self,
        user_id: &str,
        device_id: &str,
        encryption: EncryptionMeta,
    ) -> Result<BackupSummary> {
        ensure_supported_encryption(&encryption)?;
        if encryption.key_ref.len() > ids::MAX_NAME_CHARS {
            return Err(MediaError::bad("key reference is too long"));
        }
        let entries = self.owner_entries(user_id).await?;
        let total_bytes: u64 = entries.iter().map(|entry| entry.size).sum();
        if total_bytes > BACKUP_MAX_BYTES {
            return Err(MediaError::BudgetExceeded("backup payload".into()));
        }
        let backup_id = ids::opaque_id("bk");
        let manifest = BackupManifest {
            format: BACKUP_FORMAT.into(),
            version: BACKUP_VERSION,
            backup_id: backup_id.clone(),
            created_at: now_ms(),
            device_id: device_id.to_string(),
            encryption: encryption.clone(),
            entries: entries.clone(),
            chat_messages: self.chat.snapshot(user_id)?,
        };
        let dir = self.backup_work_dir(&backup_id);
        std::fs::create_dir_all(&dir)?;
        let package = self.backup_package_path(&backup_id);
        let (package_digest, package_bytes) = self.write_container(&package, &manifest).await?;
        let summary = BackupSummary {
            backup_id: backup_id.clone(),
            state: STATE_READY.into(),
            created_at: manifest.created_at,
            entries: entries.len() as u32,
            total_bytes,
            package_digest: package_digest.clone(),
            package_bytes,
            encryption,
        };
        let manifest_json = serde_json::to_string(&manifest)?;
        self.db
            .conn()
            .execute(
                "INSERT INTO media_backup
                    (backup_id, owner, state, manifest, package_path, package_digest,
                     created_at, updated_at)
                 VALUES(?1, ?2, 'ready', ?3, ?4, ?5, ?6, ?6)",
                params![
                    backup_id,
                    user_id,
                    manifest_json,
                    package.to_string_lossy(),
                    package_digest,
                    manifest.created_at
                ],
            )
            .await?;
        Ok(summary)
    }

    /// Dry-run of [`Self::export_backup`]: entry set, payload/estimate sizes,
    /// chat snapshot count and an integrity pre-check (every ready row must
    /// still have its blob on the store). Writes nothing.
    pub async fn plan_backup_export(
        &self,
        user_id: &str,
        device_id: &str,
        encryption: EncryptionMeta,
    ) -> Result<BackupPlan> {
        ensure_supported_encryption(&encryption)?;
        if encryption.key_ref.len() > ids::MAX_NAME_CHARS {
            return Err(MediaError::bad("key reference is too long"));
        }
        let entries = self.owner_entries(user_id).await?;
        let (planned, missing_objects) = self.plan_entries(&entries).await;
        let payload_bytes: u64 = planned.iter().map(|entry| entry.size).sum();
        let chat_snapshot = self.chat.snapshot(user_id)?;
        let chat_messages = chat_snapshot.len() as u32;
        let created_at = now_ms();
        let manifest = BackupManifest {
            format: BACKUP_FORMAT.into(),
            version: BACKUP_VERSION,
            // The export stamps a fresh id here; the placeholder keeps the
            // serialization shape (and therefore the size estimate) identical.
            backup_id: String::new(),
            created_at,
            device_id: device_id.to_string(),
            encryption: encryption.clone(),
            chat_messages: chat_snapshot,
            entries,
        };
        let manifest_bytes = serde_json::to_vec(&manifest)?.len() as u64;
        let estimated_package_bytes =
            BACKUP_HEADER_LEN as u64 + manifest_bytes + payload_bytes + BACKUP_TRAILER_LEN as u64;
        let within_budget = payload_bytes <= BACKUP_MAX_BYTES;
        let publishable = within_budget && missing_objects.is_empty();
        Ok(BackupPlan {
            owner: user_id.to_string(),
            device_id: device_id.to_string(),
            created_at,
            entries: planned,
            payload_bytes,
            estimated_package_bytes,
            chat_messages,
            missing_objects,
            within_budget,
            publishable,
            encryption,
        })
    }

    /// Integrity pre-check for a plan: a row counts as present only when the
    /// store still holds a blob of exactly the recorded size.
    async fn plan_entries(&self, entries: &[BackupEntry]) -> (Vec<BackupPlanEntry>, Vec<String>) {
        let mut missing_objects = Vec::new();
        let mut planned = Vec::with_capacity(entries.len());
        for entry in entries {
            let present = self
                .store
                .size(&entry.object_id)
                .await
                .ok()
                .flatten()
                .is_some_and(|size| size == entry.size);
            if !present && missing_objects.len() < PLAN_MAX_MISSING_REPORTED {
                missing_objects.push(entry.object_id.clone());
            }
            planned.push(BackupPlanEntry {
                object_id: entry.object_id.clone(),
                size: entry.size,
                mime: entry.mime.clone(),
                name: entry.name.clone(),
                category: entry.category.clone(),
                present,
            });
        }
        (planned, missing_objects)
    }

    async fn write_container(
        &self,
        package: &Path,
        manifest: &BackupManifest,
    ) -> Result<(String, u64)> {
        let manifest_bytes = serde_json::to_vec(manifest)?;
        if manifest_bytes.len() > u32::MAX as usize {
            return Err(MediaError::PayloadTooLarge);
        }
        let mut file = std::fs::File::create(package)?;
        let mut hasher = Sha256::new();
        let mut written = 0u64;
        write_hashed(&mut file, &mut hasher, BACKUP_MAGIC)?;
        write_hashed(&mut file, &mut hasher, &BACKUP_VERSION.to_le_bytes())?;
        write_hashed(
            &mut file,
            &mut hasher,
            &(manifest_bytes.len() as u32).to_le_bytes(),
        )?;
        write_hashed(&mut file, &mut hasher, &manifest_bytes)?;
        for entry in &manifest.entries {
            written += self.copy_object_into(&mut file, &mut hasher, entry).await?;
            if written > BACKUP_MAX_BYTES {
                return Err(MediaError::BudgetExceeded("backup payload".into()));
            }
        }
        let trailer = hasher.finalize();
        file.write_all(&trailer)?;
        file.flush()?;
        drop(file);
        let digest = crate::store::stream_digest_file(package)?;
        let bytes = std::fs::metadata(package)?.len();
        Ok((digest, bytes))
    }

    async fn copy_object_into(
        &self,
        file: &mut std::fs::File,
        hasher: &mut Sha256,
        entry: &BackupEntry,
    ) -> Result<u64> {
        let Some(mut source) = self.store.open(&entry.object_id).await? else {
            return Err(MediaError::NotFound);
        };
        let mut buf = vec![0u8; STREAM_BUFFER_BYTES];
        let mut copied = 0u64;
        loop {
            let read = source.read(&mut buf)?;
            if read == 0 {
                break;
            }
            write_hashed(file, hasher, &buf[..read])?;
            copied += read as u64;
        }
        if copied != entry.size {
            return Err(MediaError::Tampered(format!(
                "object {} changed while exporting",
                entry.object_id
            )));
        }
        Ok(copied)
    }

    pub async fn backup_package(&self, user_id: &str, backup_id: &str) -> Result<PathBuf> {
        let stored = self
            .stored_backup(backup_id)
            .await?
            .ok_or(MediaError::NotFound)?;
        let owned: i64 = self
            .db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM media_backup WHERE backup_id = ?1 AND owner = ?2",
                params![backup_id, user_id],
                |row| row.get(0),
            )
            .await?;
        if owned == 0 {
            return Err(MediaError::NotFound);
        }
        let path = self.backup_package_path(&stored.backup_id);
        if !path.is_file() {
            return Err(MediaError::Gone("backup package was cleaned up".into()));
        }
        Ok(path)
    }

    async fn stored_backup(&self, backup_id: &str) -> Result<Option<StoredBackup>> {
        Ok(self
            .db
            .conn()
            .query_row(
                "SELECT backup_id FROM media_backup WHERE backup_id = ?1",
                params![backup_id],
                |row| {
                    Ok(StoredBackup {
                        backup_id: row.get::<_, String>(0)?,
                    })
                },
            )
            .await
            .optional()?)
    }

    /// Read and fully verify a package without touching stored objects.
    pub fn verify_backup(&self, package: &Path) -> Result<BackupSummary> {
        let parsed = self.read_container(package, false)?;
        let manifest = parsed.manifest;
        ensure_supported_encryption(&manifest.encryption)?;
        let total_bytes: u64 = manifest.entries.iter().map(|entry| entry.size).sum();
        Ok(BackupSummary {
            backup_id: manifest.backup_id,
            state: "verified".into(),
            created_at: manifest.created_at,
            entries: manifest.entries.len() as u32,
            total_bytes,
            package_digest: parsed.package_digest,
            package_bytes: parsed.package_bytes,
            encryption: manifest.encryption,
        })
    }
}

#[derive(Clone, Debug)]
struct StoredBackup {
    backup_id: String,
}
