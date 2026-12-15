fn act_secrets_status<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let lock = core.lock_state();
    // 与 capabilities 的 secrets_os_backed 同源（启动 keyring 探测缓存）；
    // keyring 不可用时按数据目录可解析性报 file/none。
    let backend = secrets_backend_status(app, core);
    let note = match backend {
        SecretsBackend::OsKeychain => {
            "桌面凭据存系统钥匙串（keyring）；应用锁口令存本地库（Argon2id）"
        }
        SecretsBackend::EncryptedFile => {
            "当前平台无 Secret Service，secrets.* 以 AEAD 加密存应用数据目录文件（密文 secrets-file.json，主密钥在独立 keys/ 目录 0600 文件）；应用锁口令存本地库（Argon2id）"
        }
        SecretsBackend::Unknown => {
            "尚未成功读写凭据：本地加密文件后端可用性待确认（unknown），首次写入成功后报 file；应用锁口令存本地库（Argon2id）"
        }
        SecretsBackend::None => {
            "系统钥匙串与本地加密文件均不可用，secrets.* 无法持久化；应用锁口令存本地库（Argon2id）"
        }
    };
    Ok(json!({
        "locked": lock.locked,
        "os_backed": backend == SecretsBackend::OsKeychain,
        "storage": backend.as_str(),
        "passphrase_migration": if lock.passcode_sha.is_some() { "migrated" } else { "available" },
        "note": note,
    }))
}

fn act_secrets_lock<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    core.lock_state().locked = true;
    Ok(json!({ "locked": true }))
}

fn act_secrets_migrate<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let current = str_param("current_password");
    let next = str_param("new_password");
    let expected = core.lock_state().passcode_sha.clone();
    if let Some(expected_sha) = expected {
        if !verify_passcode(&current, &expected_sha) {
            return Err(BridgeError::Validation("当前口令不正确".into()));
        }
    }
    if next.len() < 8 {
        return Err(BridgeError::Validation("新口令至少 8 位".into()));
    }
    let sha = hash_passcode(&next)?;
    // 只放内存等于重启就解锁：口令 PHC 串（Argon2id + 盐）必须落到本地库
    // （不是明文），启动时由 open_session 读回。
    with_local(state, |store| store.kv_put("lock_passcode_sha", &sha))?;
    core.lock_state().passcode_sha = Some(sha);
    Ok(json!({ "migrated": true, "os_backed": false }))
}

/// 解析应用真实数据目录：`WXLIKE_DATA_DIR` 覆盖 > 已打开本地库所在目录 > Tauri app_data_dir。
/// 与 platform.inc 的 secrets_data_dir 同口径，但额外参考本地库父目录，
/// 保证 storage.status/location 与 messages.db 实际位置一致。
fn resolve_storage_data_dir<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
) -> Option<std::path::PathBuf> {
    if let Ok(dir) = std::env::var("WXLIKE_DATA_DIR") {
        let dir = dir.trim();
        if !dir.is_empty() {
            return Some(std::path::PathBuf::from(dir));
        }
    }
    if let Ok(db_path) = with_local(state, |s| Ok(s.path().to_path_buf())) {
        if let Some(parent) = db_path.parent() {
            return Some(parent.to_path_buf());
        }
    }
    app.path().app_data_dir().ok()
}

/// 递归统计目录占用字节；不可读条目跳过（不把权限错误伪装成失败，也不虚构 0 之外的数）。
fn dir_size_bytes(path: &std::path::Path) -> u64 {
    let mut total = 0u64;
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.is_dir() {
            total = total.saturating_add(dir_size_bytes(&p));
        } else if let Ok(meta) = entry.metadata() {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

/// 清空缓存目录内容（保留目录本身），返回 (释放字节, 被清掉的条目名)。
/// 只删 `<data_dir>/cache` 下的东西；messages.db / outbox / drafts / secrets / keys 不碰。
fn clear_cache_dir_contents(path: &std::path::Path) -> (u64, Vec<String>) {
    let mut freed = 0u64;
    let mut cleared = Vec::new();
    let Ok(entries) = std::fs::read_dir(path) else {
        return (0, cleared);
    };
    for entry in entries.flatten() {
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let size = if p.is_dir() {
            dir_size_bytes(&p)
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        let removed = if p.is_dir() {
            std::fs::remove_dir_all(&p).is_ok()
        } else {
            std::fs::remove_file(&p).is_ok()
        };
        if removed {
            freed = freed.saturating_add(size);
            cleared.push(name);
        }
    }
    (freed, cleared)
}

/// 探测目录是否可写：存在且能创建/删除一个临时探针文件。不存在返回 false（不主动建目录）。
fn probe_dir_writable(path: &std::path::Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    let probe = path.join(format!(".wxlike-write-probe-{}", std::process::id()));
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn storage_cache_dir(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("cache")
}

fn storage_media_dir(data_dir: &std::path::Path) -> std::path::PathBuf {
    data_dir.join("media")
}

fn storage_db_path(state: &AppState) -> Option<std::path::PathBuf> {
    with_local(state, |s| Ok(s.path().to_path_buf())).ok()
}

fn act_storage_status<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let db_path = storage_db_path(state);
    let message_bytes = db_path
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .unwrap_or(0);
    let data_dir = resolve_storage_data_dir(app, state);
    let cache_dir = data_dir.as_ref().map(|p| storage_cache_dir(p));
    let media_dir = data_dir.as_ref().map(|p| storage_media_dir(p));
    let cache_bytes = cache_dir.as_ref().map(|p| dir_size_bytes(p)).unwrap_or(0);
    let media_bytes = media_dir.as_ref().map(|p| dir_size_bytes(p)).unwrap_or(0);
    let total_bytes = data_dir.as_ref().map(|p| dir_size_bytes(p)).unwrap_or(0);
    let writable = data_dir.as_ref().map(|p| probe_dir_writable(p)).unwrap_or(false);
    // 凭据后端四态挂在 storage.status 的 `storage` 字段，与 secrets.status.storage 同源：
    // os_keychain / file / unknown（首次成功读写前不乐观报 file）/ none。
    let backend = secrets_backend_status(app, core);
    Ok(json!({
        "data_dir": data_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
        "cache_dir": cache_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
        "db_path": db_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        "cache_bytes": cache_bytes,
        "media_bytes": media_bytes,
        "message_bytes": message_bytes,
        "total_bytes": total_bytes,
        "writable": writable,
        "storage": backend.as_str(),
    }))
}

/// `storage.location`：返回真实数据目录绝对路径、是否存在/可写、缓存目录与本地库路径。
fn act_storage_location<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let db_path = storage_db_path(state);
    let data_dir = resolve_storage_data_dir(app, state);
    let exists = data_dir.as_ref().map(|p| p.is_dir()).unwrap_or(false);
    let writable = data_dir.as_ref().map(|p| probe_dir_writable(p)).unwrap_or(false);
    let cache_dir = data_dir.as_ref().map(|p| storage_cache_dir(p));
    let message_bytes = db_path
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .unwrap_or(0);
    Ok(json!({
        "path": data_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
        "exists": exists,
        "writable": writable,
        "cache_dir": cache_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
        "db_path": db_path.as_ref().map(|p| p.to_string_lossy().to_string()),
        "message_bytes": message_bytes,
    }))
}

fn act_storage_cache_clear<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let data_dir = resolve_storage_data_dir(app, state).ok_or_else(|| {
        BridgeError::Other("无法解析应用数据目录，拒绝在未知路径上清理缓存".into())
    })?;
    let cache_dir = storage_cache_dir(&data_dir);
    let (freed_bytes, cleared) = clear_cache_dir_contents(&cache_dir);
    Ok(json!({
        "freed_bytes": freed_bytes,
        "cleared": cleared,
        "cache_dir": cache_dir.to_string_lossy().to_string(),
        "kept": [
            "messages.db 本地消息库",
            "outbox 未发送队列",
            "drafts 草稿",
            "secrets-file.json 凭据",
            "keys/ 主密钥",
        ],
        "note": if cache_dir.is_dir() {
            "已清空 cache/ 目录内容；消息库、未发送队列、草稿与凭据不受影响"
        } else {
            "cache/ 目录尚不存在，未删除任何文件"
        },
    }))
}

// 加密信封格式（外层 JSON + ChaCha20-Poly1305 AAD）版本，与 DB 结构版本
// （信封 schema_version = 导出时 PRAGMA user_version，见 store_migrate::SCHEMA_VERSION）相互独立。
const BACKUP_FORMAT: &str = "wxlike-backup-v2";
const BACKUP_VERSION: i64 = 2;
const BACKUP_MAX_BYTES: usize = 64 * 1024 * 1024;
const BACKUP_KEY_FILE: &str = "backup-device.key";
const BACKUP_KEY_BYTES: usize = 32;
const BACKUP_MAX_B64: usize = (BACKUP_MAX_BYTES / 3 + 1) * 4 + 16 * 1024;

struct UnpackedBackup {
    bytes: Vec<u8>,
    account_id: String,
    /// 信封头 schema_version：导出时源库的 PRAGMA user_version（DB 结构版本）。
    schema_version: i64,
    digest: String,
}

fn current_account_id(state: &AppState, core: &CoreState) -> Result<String, BridgeError> {
    if let Some(account) = core.account() {
        if let Some(id) = account["user_id"].as_str().filter(|id| !id.is_empty()) {
            return Ok(id.to_string());
        }
    }
    state
        .user_id()
        .map_err(|e| BridgeError::Unauth(format!("读取当前账号失败：{e}")))
}

fn backup_key(
    db_path: &std::path::Path,
    create: bool,
) -> Result<[u8; BACKUP_KEY_BYTES], BridgeError> {
    let dir = db_path
        .parent()
        .ok_or_else(|| BridgeError::Other("本地库没有父目录，无法放备份密钥".into()))?;
    let key_path = dir.join(BACKUP_KEY_FILE);
    match std::fs::read(&key_path) {
        Ok(bytes) if bytes.len() == BACKUP_KEY_BYTES => {
            let mut key = [0u8; BACKUP_KEY_BYTES];
            key.copy_from_slice(&bytes);
            Ok(key)
        }
        Ok(_) => Err(BridgeError::Validation(
            "备份密钥文件长度不对，拒绝使用".into(),
        )),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound && create => {
            let mut key = [0u8; BACKUP_KEY_BYTES];
            rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut key);
            crate::store::write_private(&key_path, &key)
                .map_err(|e| BridgeError::Other(format!("写备份密钥失败：{e}")))?;
            Ok(key)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Err(BridgeError::Validation(
            "本机没有备份密钥，无法解密这份备份（备份只能在本机创建/恢复）".into(),
        )),
        Err(err) => Err(BridgeError::Other(format!("读备份密钥失败：{err}"))),
    }
}

fn backup_aad(
    account_id: &str,
    schema_version: i64,
    plaintext_size: usize,
    digest: &str,
) -> String {
    format!(
        "{BACKUP_FORMAT}\n{BACKUP_VERSION}\n{account_id}\n{schema_version}\n{plaintext_size}\n{digest}"
    )
}

fn strip_backup_secrets(path: &std::path::Path) -> Result<(), BridgeError> {
    let store = LocalStore::open(path)
        .map_err(|e| BridgeError::Other(format!("打开备份快照失败：{e:#}")))?;
    store
        .kv_delete("auth_token")
        .map_err(|e| BridgeError::Other(format!("清理备份凭据失败：{e:#}")))?;
    store
        .kv_delete("lock_passcode_sha")
        .map_err(|e| BridgeError::Other(format!("清理备份口令失败：{e:#}")))?;
    store
        .lock()
        .execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
        .map_err(|e| BridgeError::Other(format!("备份快照落盘失败：{e}")))?;
    Ok(())
}

fn remove_sqlite_sidecars(path: &std::path::Path) {
    for suffix in ["-wal", "-shm"] {
        let mut p = path.as_os_str().to_owned();
        p.push(suffix);
        let _ = std::fs::remove_file(std::path::Path::new(&p));
    }
}

fn sync_parent_dir(path: &std::path::Path) {
    #[cfg(unix)]
    if let Some(dir) = path.parent() {
        if let Ok(handle) = std::fs::File::open(dir) {
            let _ = handle.sync_all();
        }
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// 加密打包备份信封。`schema_version` 是导出时源库的 `PRAGMA user_version`
/// （DB 结构版本），并参与 AAD 绑定，防止信封头版本被篡改后仍能解密。
fn pack_backup(
    db_path: &std::path::Path,
    account_id: &str,
    schema_version: i64,
    plaintext: &[u8],
) -> Result<Vec<u8>, BridgeError> {
    use base64::Engine as _;
    use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
    use chacha20poly1305::{ChaCha20Poly1305, Nonce};

    let key = backup_key(db_path, true)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&key)
        .map_err(|e| BridgeError::Other(format!("初始化备份加密失败：{e}")))?;
    let mut nonce = [0u8; 12];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut nonce);
    let digest = hex::encode(Sha256::digest(plaintext));
    let aad = backup_aad(account_id, schema_version, plaintext.len(), &digest);
    let ciphertext = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|e| BridgeError::Other(format!("备份加密失败：{e}")))?;
    let envelope = json!({
        "format": BACKUP_FORMAT,
        "version": BACKUP_VERSION,
        "account_id": account_id,
        "schema_version": schema_version,
        "plaintext_size": plaintext.len(),
        "digest": digest,
        "nonce": base64::engine::general_purpose::STANDARD.encode(nonce),
        "ciphertext": base64::engine::general_purpose::STANDARD.encode(ciphertext),
        "created_at_ms": wxlike_core::types::now_ms(),
    });
    serde_json::to_vec(&envelope).map_err(|e| BridgeError::Other(format!("编码备份失败：{e}")))
}

fn unpack_backup(db_path: &std::path::Path, raw_b64: &str) -> Result<UnpackedBackup, BridgeError> {
    use base64::Engine as _;
    use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
    use chacha20poly1305::{ChaCha20Poly1305, Nonce};

    if raw_b64.is_empty() || raw_b64.len() > BACKUP_MAX_B64 {
        return Err(BridgeError::Validation("备份文件为空或超过 64MB".into()));
    }
    let envelope_raw = base64::engine::general_purpose::STANDARD
        .decode(raw_b64)
        .map_err(|_| BridgeError::Validation("备份文件损坏".into()))?;
    let envelope: Value = serde_json::from_slice(&envelope_raw)
        .map_err(|_| BridgeError::Validation("备份格式不匹配".into()))?;
    if envelope["format"].as_str() != Some(BACKUP_FORMAT) {
        return Err(BridgeError::Validation("备份格式不匹配".into()));
    }
    if envelope["version"].as_i64() != Some(BACKUP_VERSION) {
        return Err(BridgeError::Validation("备份版本不支持".into()));
    }
    let account_id = envelope["account_id"]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| BridgeError::Validation("备份缺少账号标识".into()))?
        .to_string();
    let schema_version = envelope["schema_version"]
        .as_i64()
        .ok_or_else(|| BridgeError::Validation("备份缺少结构版本".into()))?;
    let plaintext_size = envelope["plaintext_size"]
        .as_u64()
        .ok_or_else(|| BridgeError::Validation("备份缺少大小".into()))?
        as usize;
    if plaintext_size == 0 || plaintext_size > BACKUP_MAX_BYTES {
        return Err(BridgeError::Validation("备份大小不合法".into()));
    }
    let digest = envelope["digest"]
        .as_str()
        .filter(|s| s.len() == 64)
        .ok_or_else(|| BridgeError::Validation("备份缺少摘要".into()))?
        .to_string();
    let nonce = base64::engine::general_purpose::STANDARD
        .decode(envelope["nonce"].as_str().unwrap_or_default())
        .map_err(|_| BridgeError::Validation("备份 nonce 损坏".into()))?;
    if nonce.len() != 12 {
        return Err(BridgeError::Validation("备份 nonce 长度不对".into()));
    }
    let ciphertext = base64::engine::general_purpose::STANDARD
        .decode(envelope["ciphertext"].as_str().unwrap_or_default())
        .map_err(|_| BridgeError::Validation("备份密文损坏".into()))?;
    let key = backup_key(db_path, false)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&key)
        .map_err(|e| BridgeError::Other(format!("初始化备份解密失败：{e}")))?;
    let aad = backup_aad(&account_id, schema_version, plaintext_size, &digest);
    let bytes = cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &ciphertext,
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| BridgeError::Validation("备份解密失败：文件被篡改或不属于本机".into()))?;
    if bytes.len() != plaintext_size {
        return Err(BridgeError::Validation("备份大小与声明不一致".into()));
    }
    if hex::encode(Sha256::digest(&bytes)) != digest {
        return Err(BridgeError::Validation("备份摘要不匹配".into()));
    }
    Ok(UnpackedBackup {
        bytes,
        account_id,
        schema_version,
        digest,
    })
}

/// 只读读取一个 SQLite 库文件的 `PRAGMA user_version`（DB 结构版本）。
fn read_db_user_version(path: &std::path::Path) -> Result<i64, BridgeError> {
    let conn = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .map_err(|e| BridgeError::Validation(format!("读取备份库版本失败：{e}")))?;
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| BridgeError::Validation(format!("读取备份结构版本失败：{e}")))
}

fn validate_backup_db(path: &std::path::Path, expected_account: &str) -> Result<(), BridgeError> {
    let conn =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|e| BridgeError::Validation(format!("备份不是可读的 SQLite：{e}")))?;
    let check: String = conn
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(|e| BridgeError::Validation(format!("备份完整性检查失败：{e}")))?;
    if check != "ok" {
        return Err(BridgeError::Validation(format!(
            "备份完整性检查未通过：{check}"
        )));
    }
    let version = read_db_user_version(path)?;
    // 解密后的备份库 user_version 必须落在可导入区间：v1 旧库接受（导入后由
    // LocalStore::open 迁移到 v2），高于当前 SCHEMA_VERSION 的未来库明确拒绝。
    if let Err(reason) = crate::store::check_backup_schema_version(version) {
        return Err(BridgeError::Validation(reason));
    }
    let account_raw: String = conn
        .query_row("SELECT value FROM core_kv WHERE key = 'account'", [], |r| {
            r.get(0)
        })
        .map_err(|_| BridgeError::Validation("备份缺少账号记录".into()))?;
    let account: Value = serde_json::from_str(&account_raw)
        .map_err(|_| BridgeError::Validation("备份账号记录损坏".into()))?;
    if account["user_id"].as_str() != Some(expected_account) {
        return Err(BridgeError::Validation("备份属于其他账号".into()));
    }
    let has_messages: i64 = conn
        .query_row(
            "SELECT count(*) FROM sqlite_master WHERE type='table' AND name='local_messages'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| BridgeError::Validation(format!("读取备份表结构失败：{e}")))?;
    if has_messages != 1 {
        return Err(BridgeError::Validation("备份缺少本地消息表".into()));
    }
    Ok(())
}

fn write_temp_backup(path: &std::path::Path, bytes: &[u8]) -> Result<(), BridgeError> {
    use std::io::Write as _;
    let _ = std::fs::remove_file(path);
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|e| BridgeError::Other(format!("写导入临时文件失败：{e}")))?;
    file.write_all(bytes)
        .map_err(|e| BridgeError::Other(format!("写导入临时文件失败：{e}")))?;
    file.sync_all()
        .map_err(|e| BridgeError::Other(format!("落盘导入临时文件失败：{e}")))?;
    Ok(())
}

fn act_backup_create<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = app;
    if outbox_pending(state) > 0 {
        return Err(BridgeError::Conflict(
            "还有未发送消息，先发完或清空再备份".into(),
        ));
    }
    let path = with_local(state, |s| Ok(s.path().to_path_buf()))?;
    let account_id = current_account_id(state, core)?;
    // WAL checkpoint 后原文件即完整快照；再复制一份，从副本里删掉本机凭据，
    // 绝不把 auth_token / 锁口令摘要带进备份。
    with_local(state, |s| {
        let _ = s.lock().execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        Ok(())
    })?;
    let mut snapshot = path.as_os_str().to_owned();
    snapshot.push(".backup-src");
    let snapshot = std::path::PathBuf::from(snapshot);
    remove_sqlite_sidecars(&snapshot);
    std::fs::copy(&path, &snapshot)
        .map_err(|e| BridgeError::Other(format!("复制本地库快照失败：{e}")))?;
    let result: Result<Value, BridgeError> = (|| {
        strip_backup_secrets(&snapshot)?;
        remove_sqlite_sidecars(&snapshot);
        let bytes = std::fs::read(&snapshot)
            .map_err(|e| BridgeError::Other(format!("读本地库快照失败：{e}")))?;
        if bytes.len() > BACKUP_MAX_BYTES {
            return Err(BridgeError::Dependency(
                "备份超过内联上限（64MB），大库备份走文件导出（G02）".into(),
            ));
        }
        // 信封 schema_version 记录导出快照的真实 DB user_version（当前为 2），
        // 而不是独立的备份格式号；旧客户端导出的 v1 备份在导入侧按区间兼容。
        let exported_version = read_db_user_version(&snapshot)?;
        let envelope = pack_backup(&path, &account_id, exported_version, &bytes)?;
        let digest = hex::encode(Sha256::digest(&bytes));
        let info = json!({
            "file_name": format!("wxlike-backup-{}-{}.json", account_id, wxlike_core::types::now_ms()),
            "size": envelope.len(),
            "digest": digest,
            "account_id": account_id,
            "schema_version": exported_version,
            "created_at_ms": iso_ms(wxlike_core::types::now_ms() as i64),
        });
        use base64::Engine as _;
        Ok(json!({
            "info": info,
            "base64": base64::engine::general_purpose::STANDARD.encode(&envelope),
        }))
    })();
    let _ = std::fs::remove_file(&snapshot);
    remove_sqlite_sidecars(&snapshot);
    result
}

fn act_backup_verify<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let raw = req.params["base64"].as_str().unwrap_or_default();
    let digest = hex::encode(Sha256::digest(raw.as_bytes()));
    let path = match with_local(state, |s| Ok(s.path().to_path_buf())) {
        Ok(path) => path,
        Err(err) => {
            return Ok(json!({ "valid": false, "reason": err.message(), "digest": digest }))
        }
    };
    let current = match current_account_id(state, core) {
        Ok(id) => id,
        Err(err) => {
            return Ok(json!({ "valid": false, "reason": err.message(), "digest": digest }))
        }
    };
    let unpacked = match unpack_backup(&path, raw) {
        Ok(v) => v,
        Err(err) => {
            return Ok(json!({ "valid": false, "reason": err.message(), "digest": digest }))
        }
    };
    if unpacked.account_id != current {
        return Ok(json!({
            "valid": false,
            "reason": "备份属于其他账号",
            "digest": unpacked.digest,
        }));
    }
    // 信封头 schema_version 即导出时的 DB user_version：接受 [1, 当前]，
    // 高于当前版本明确判无效并给出可识别原因（不静默当成功）。
    if let Err(reason) = crate::store::check_backup_schema_version(unpacked.schema_version) {
        return Ok(json!({
            "valid": false,
            "reason": reason,
            "digest": unpacked.digest,
        }));
    }
    let tmp = path.with_extension("backup-verify.db");
    let result: Result<Value, BridgeError> = (|| {
        write_temp_backup(&tmp, &unpacked.bytes)?;
        validate_backup_db(&tmp, &current)?;
        Ok(json!({
            "valid": true,
            "digest": unpacked.digest,
            "account_id": unpacked.account_id,
            "schema_version": unpacked.schema_version,
            "size": unpacked.bytes.len(),
        }))
    })();
    let _ = std::fs::remove_file(&tmp);
    remove_sqlite_sidecars(&tmp);
    match result {
        Ok(ok) => Ok(ok),
        Err(err) => Ok(json!({ "valid": false, "reason": err.message(), "digest": digest })),
    }
}

fn replace_local_db_atomically(
    state: &AppState,
    path: &std::path::Path,
    tmp: &std::path::Path,
) -> Result<(), BridgeError> {
    let backup = path.with_extension("pre-import");
    let _ = std::fs::remove_file(&backup);
    remove_sqlite_sidecars(&backup);
    state.close_local();
    remove_sqlite_sidecars(path);
    if path.exists() {
        if let Err(err) = std::fs::rename(path, &backup) {
            let _ = state.reopen_local(path);
            return Err(BridgeError::Other(format!("保存旧本地库失败：{err}")));
        }
    }
    sync_parent_dir(path);
    if let Err(err) = std::fs::rename(tmp, path) {
        if backup.exists() {
            let _ = std::fs::rename(&backup, path);
        }
        let _ = state.reopen_local(path);
        return Err(BridgeError::Other(format!("替换本地库失败：{err}")));
    }
    sync_parent_dir(path);
    match state.reopen_local(path) {
        Ok(()) => {
            let _ = std::fs::remove_file(&backup);
            remove_sqlite_sidecars(&backup);
            Ok(())
        }
        Err(err) => {
            let _ = std::fs::remove_file(path);
            if backup.exists() {
                let _ = std::fs::rename(&backup, path);
            }
            let rollback = state
                .reopen_local(path)
                .map_err(|e| BridgeError::Other(format!("导入失败且回滚失败：{err}; {e}")));
            if rollback.is_ok() {
                Err(BridgeError::Other(format!("导入失败，已回滚：{err}")))
            } else {
                rollback
            }
        }
    }
}

fn act_backup_import<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let raw = req.params["base64"].as_str().unwrap_or_default();
    if req.params["confirmation"].as_str() != Some("IMPORT") {
        return Err(BridgeError::Confirmation(
            "导入会覆盖本地数据，需要再次确认".into(),
        ));
    }
    if outbox_pending(state) > 0 {
        return Err(BridgeError::Conflict("还有未发送消息，导入前先清空".into()));
    }
    let path = with_local(state, |s| Ok(s.path().to_path_buf()))?;
    let account_id = current_account_id(state, core)?;
    let unpacked = unpack_backup(&path, raw)?;
    if unpacked.account_id != account_id {
        return Err(BridgeError::Validation("备份属于其他账号".into()));
    }
    if let Err(reason) = crate::store::check_backup_schema_version(unpacked.schema_version) {
        return Err(BridgeError::Validation(reason));
    }
    let tmp = path.with_extension("import-tmp");
    remove_sqlite_sidecars(&tmp);
    write_temp_backup(&tmp, &unpacked.bytes)?;
    if let Err(err) = validate_backup_db(&tmp, &account_id) {
        let _ = std::fs::remove_file(&tmp);
        remove_sqlite_sidecars(&tmp);
        return Err(err);
    }
    replace_local_db_atomically(state, &path, &tmp)?;
    emit_core(app, "search.invalidated", "me", json!({}));
    Ok(json!({
        "imported": true,
        "digest": unpacked.digest,
        "account_id": unpacked.account_id,
        "schema_version": unpacked.schema_version,
    }))
}

/// app.info 载荷：版本号直接来自编译期 `CARGO_PKG_VERSION`（Cargo.toml 包版本），
/// 不硬编码；platform/arch/profile 来自编译目标与 debug 断言。
fn app_info_payload() -> Value {
    json!({
        "name": "wxlike",
        "version": env!("CARGO_PKG_VERSION"),
        "platform": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "build_profile": if cfg!(debug_assertions) { "debug" } else { "release" },
        "commit": option_env!("WXLIKE_GIT_SHA").unwrap_or("unknown"),
        "built_at": iso_ms(option_env!("WXLIKE_BUILD_TIME").and_then(|t| t.parse().ok()).unwrap_or(0)),
        "licenses": [
            { "name": "wxlike", "license": "AGPL-3.0-only" },
            { "name": "tauri", "license": "MIT/Apache-2.0" },
            { "name": "quinn (QUIC)", "license": "MIT/Apache-2.0" },
        ],
    })
}

fn act_app_info<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    Ok(app_info_payload())
}

/// `app.update.check`：当前没有桌面发布源，也没有 tauri-plugin-updater，
/// 诚实返回 NOT_IMPLEMENTED（结构化错误码），不伪造 latest/available，不做静默下载安装。
fn act_app_update_check<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core, req);
    // 本仓没有配置任何发布清单 URL（无 server 侧 /api/releases、无 updater 插件），
    // 因此 manifest 恒为 None；保留纯函数决策入口，未来接入发布源时只需传入清单。
    update_check_manifest_decision(env!("CARGO_PKG_VERSION"), None)
}

/// 发布清单决策（纯函数，便于 tests.inc 覆盖"有清单/无清单"两条路径）。
/// `manifest = None` 表示没有发布源：NOT_IMPLEMENTED 并写明缺什么；
/// 有清单时比对版本，返回 `{current, latest, available, download_url}`。
fn update_check_manifest_decision(
    current: &str,
    manifest: Option<&Value>,
) -> Result<Value, BridgeError> {
    let Some(manifest) = manifest else {
        return Err(BridgeError::NotImpl(
            "应用内更新不可用：1) 未集成 tauri-plugin-updater（Cargo.toml/Cargo.lock 均无此依赖，离线环境不允许新增 crate），无法做签名校验与静默下载安装；2) 服务端未提供桌面版本发布源（无 /api/releases 或版本清单接口）。需要集成 tauri-plugin-updater、配置更新签名公钥与发布清单端点后才能接真；当前不做任何下载或安装。".into(),
        ));
    };
    let latest = manifest["latest"].as_str().unwrap_or_default();
    let download_url = manifest["download_url"].as_str().unwrap_or_default();
    if latest.is_empty() {
        return Err(BridgeError::Other("发布清单缺少 latest 版本字段".into()));
    }
    let available = compare_semver(current, latest) == std::cmp::Ordering::Less;
    Ok(json!({
        "current": current,
        "latest": latest,
        "available": available,
        "download_url": if available { download_url } else { "" },
    }))
}

/// 极简 semver 比较：按 `.`/`-`/`+` 分段取前导数字比较，非数字段按 0 处理（无新依赖）。
fn compare_semver(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(v: &str) -> Vec<u64> {
        v.split(['.', '-', '+'])
            .filter_map(|seg| {
                seg.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse()
                    .ok()
            })
            .collect()
    }
    let pa = parts(a);
    let pb = parts(b);
    for i in 0..pa.len().max(pb.len()) {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    std::cmp::Ordering::Equal
}

// ---------------------------------------------------------------------------
// 钱包（#293）：认证传输 + 域处理器
//
// 这七条 action 是"核心是唯一会话归属地"的第一块竖切：React 侧的钱包/商务页
// 过去直接 `fetch(baseUrl() + "/api/wallet/…")`，而 `setBaseUrl`/`saveSession`
// 没有任何调用点，所以那些请求**根本没带凭据**（#293 的缺陷本体）。改由桥代持
// 会话之后，webview 不再发 HTTP，token 也不出 Rust。
// ---------------------------------------------------------------------------
