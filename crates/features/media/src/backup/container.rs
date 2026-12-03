//! 备份包线格式与容器读取：头/尾哈希、payload 复制校验、清单校验、容器与 payload 读取。

use super::*;

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};

use rusqlite::{params, OptionalExtension as _, TransactionBehavior};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::access::{add_ref_conn, object_by_id_conn, remove_ref_conn, RefSpec};
use crate::db::now_ms;
use crate::error::{MediaError, Result};
use crate::ids;
use crate::model::{Audience, Purpose, RefType};
use crate::store::STREAM_BUFFER_BYTES;
use crate::{MediaService, GIB, MIB};

impl MediaService {
    pub(super) fn read_manifest_only(&self, package: &Path) -> Result<BackupManifest> {
        Ok(self.read_container(package, false)?.manifest)
    }

    pub(super) fn read_container(&self, package: &Path, keep_payloads: bool) -> Result<ParsedContainer> {
        let meta = std::fs::metadata(package)?;
        if meta.len() > BACKUP_MAX_BYTES + MIB {
            return Err(MediaError::PayloadTooLarge);
        }
        let mut file = std::fs::File::open(package)?;
        let mut hasher = Sha256::new();
        // 头部之后还必须留出 trailer 的 32 字节，manifest 不能把整包吃掉。
        let manifest_room = meta
            .len()
            .saturating_sub(BACKUP_HEADER_LEN as u64 + BACKUP_TRAILER_LEN as u64);
        let manifest = read_header(&mut file, &mut hasher, manifest_room)?;
        validate_manifest(&manifest)?;
        let payloads =
            self.read_payloads(&mut file, &mut hasher, &manifest.entries, keep_payloads)?;
        verify_trailer(&mut file, hasher, &payloads)?;
        let package_digest = crate::store::stream_digest_file(package)?;
        Ok(ParsedContainer {
            manifest,
            payloads,
            package_digest,
            package_bytes: std::fs::metadata(package)?.len(),
        })
    }

    fn read_payloads(
        &self,
        file: &mut std::fs::File,
        hasher: &mut Sha256,
        entries: &[BackupEntry],
        keep: bool,
    ) -> Result<Vec<PathBuf>> {
        let mut payloads = Vec::new();
        let mut buf = vec![0u8; STREAM_BUFFER_BYTES];
        for entry in entries {
            let temp = self
                .store
                .cache_path(&format!("verify-{}", ids::random_hex(8)));
            let mut out = keep.then(|| std::fs::File::create(&temp)).transpose()?;
            let digest = copy_hashed(file, hasher, entry.size, &mut buf, out.as_mut())?;
            if digest != entry.object_id {
                std::fs::remove_file(&temp).ok();
                cleanup_payloads(&payloads);
                return Err(MediaError::Tampered(format!(
                    "entry {} digest mismatch",
                    entry.index
                )));
            }
            if let Some(out) = out.as_mut() {
                out.flush()?;
                payloads.push(temp);
            } else {
                std::fs::remove_file(&temp).ok();
            }
        }
        Ok(payloads)
    }

}

fn read_header(
    file: &mut std::fs::File,
    hasher: &mut Sha256,
    manifest_room: u64,
) -> Result<BackupManifest> {
    let mut magic = [0u8; 4];
    read_hashed(file, hasher, &mut magic)?;
    if &magic != BACKUP_MAGIC {
        return Err(MediaError::Tampered("bad backup magic".into()));
    }
    let version = read_version(file, hasher)?;
    if version != BACKUP_VERSION {
        return Err(MediaError::Unsupported(format!("backup version {version}")));
    }
    let manifest_len = read_u32_hashed(file, hasher)?;
    let declared = u64::from(manifest_len);
    if declared > BACKUP_MANIFEST_MAX_BYTES {
        return Err(MediaError::Tampered(format!(
            "backup manifest {declared} bytes exceeds the {} byte limit",
            BACKUP_MANIFEST_MAX_BYTES
        )));
    }
    if declared > manifest_room {
        return Err(MediaError::Tampered(format!(
            "backup manifest {declared} bytes does not fit in the remaining package ({manifest_room} bytes)"
        )));
    }
    let mut manifest_bytes = vec![0u8; manifest_len as usize];
    read_hashed(file, hasher, &mut manifest_bytes)?;
    Ok(serde_json::from_slice(&manifest_bytes)?)
}

fn copy_hashed(
    file: &mut std::fs::File,
    hasher: &mut Sha256,
    size: u64,
    buf: &mut [u8],
    mut out: Option<&mut std::fs::File>,
) -> Result<String> {
    let mut entry_hasher = Sha256::new();
    let mut remaining = size;
    while remaining > 0 {
        let want = (STREAM_BUFFER_BYTES as u64).min(remaining) as usize;
        read_hashed(file, hasher, &mut buf[..want])?;
        entry_hasher.update(&buf[..want]);
        if let Some(out) = out.as_deref_mut() {
            out.write_all(&buf[..want])?;
        }
        remaining -= want as u64;
    }
    Ok(hex::encode(entry_hasher.finalize()))
}

fn verify_trailer(file: &mut std::fs::File, hasher: Sha256, payloads: &[PathBuf]) -> Result<()> {
    let expected = hasher.finalize();
    let mut trailer = [0u8; BACKUP_TRAILER_LEN];
    file.read_exact(&mut trailer)?;
    if trailer != expected.as_slice() {
        cleanup_payloads(payloads);
        return Err(MediaError::Tampered("package trailer mismatch".into()));
    }
    Ok(())
}

pub(super) fn cleanup_payloads(payloads: &[PathBuf]) {
    for path in payloads {
        std::fs::remove_file(path).ok();
    }
}

pub(super) struct ParsedContainer {
    pub(super) manifest: BackupManifest,
    pub(super) payloads: Vec<PathBuf>,
    pub(super) package_digest: String,
    pub(super) package_bytes: u64,
}

pub(super) fn validate_manifest(manifest: &BackupManifest) -> Result<()> {
    if manifest.format != BACKUP_FORMAT || manifest.version != BACKUP_VERSION {
        return Err(MediaError::Unsupported("backup format mismatch".into()));
    }
    if manifest.entries.len() > BACKUP_MAX_ENTRIES {
        return Err(MediaError::PayloadTooLarge);
    }
    for (position, entry) in manifest.entries.iter().enumerate() {
        if entry.index as usize != position {
            return Err(MediaError::Tampered("entry order mismatch".into()));
        }
        ids::validate_object_id(&entry.object_id)?;
        if entry.size == 0 || entry.size > BACKUP_MAX_BYTES {
            return Err(MediaError::Tampered("entry size is out of range".into()));
        }
    }
    Ok(())
}

pub(super) fn write_hashed(file: &mut std::fs::File, hasher: &mut Sha256, bytes: &[u8]) -> Result<()> {
    file.write_all(bytes)?;
    hasher.update(bytes);
    Ok(())
}

fn read_hashed(file: &mut std::fs::File, hasher: &mut Sha256, bytes: &mut [u8]) -> Result<()> {
    file.read_exact(bytes)?;
    hasher.update(&*bytes);
    Ok(())
}

fn read_version(file: &mut std::fs::File, hasher: &mut Sha256) -> Result<u16> {
    let mut raw = [0u8; 2];
    read_hashed(file, hasher, &mut raw)?;
    Ok(u16::from_le_bytes(raw))
}

fn read_u32_hashed(file: &mut std::fs::File, hasher: &mut Sha256) -> Result<u32> {
    let mut raw = [0u8; 4];
    read_hashed(file, hasher, &mut raw)?;
    Ok(u32::from_le_bytes(raw))
}
