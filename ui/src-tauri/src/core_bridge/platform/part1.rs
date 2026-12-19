use super::super::*;
use base64::Engine as _;
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_dialog::DialogExt as _;
use tauri_plugin_notification::NotificationExt as _;

/// 密钥文件权限加固：Windows 用 icacls 去掉继承并只授予当前用户完全控制；
/// 其它平台在创建分支已用 0600 文件 + 0700 目录，这里无需动作。
pub(crate) fn harden_key_file(path: &std::path::Path, core: Option<&CoreState>) {
    #[cfg(target_os = "windows")]
    {
        match apply_windows_key_acl(path) {
            Ok(()) => {
                if let Some(c) = core {
                    c.record_secrets_acl(SecretsAclStatus {
                        ok: true,
                        error: String::new(),
                    });
                }
            }
            Err(e) => {
                // Q-27：icacls/IO 错误可能内嵌用户名/路径，日志与能力状态都先脱敏。
                let safe_error = redact_log_text(&e);
                eprintln!("[secrets] Windows 密钥文件 ACL 收紧失败（不假装生效）：{safe_error}");
                if let Some(c) = core {
                    c.record_secrets_acl(SecretsAclStatus {
                        ok: false,
                        error: safe_error,
                    });
                }
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (path, core);
    }
}

/// Windows：`icacls <file> /inheritance:r /grant:r "<user>:F"`，把 DACL 收紧到当前用户。
#[cfg(target_os = "windows")]
pub(crate) fn apply_windows_key_acl(path: &std::path::Path) -> Result<(), String> {
    let user = std::env::var("USERNAME").unwrap_or_default();
    if user.trim().is_empty() {
        return Err("USERNAME 环境变量为空，无法定位当前用户".to_string());
    }
    let status = std::process::Command::new("icacls")
        .arg(path)
        .arg("/inheritance:r")
        .arg("/grant:r")
        .arg(format!("{user}:F"))
        .status()
        .map_err(|e| format!("启动 icacls 失败：{e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("icacls 退出码 {status}"))
    }
}

/// 把明文 map 用 ChaCha20Poly1305 加密成 `{v,alg,nonce,ct}` 信封字节。
pub(crate) fn secrets_encrypt_map(
    map: &serde_json::Map<String, serde_json::Value>,
    key: &[u8; SECRETS_KEY_BYTES],
) -> Result<Vec<u8>, BridgeError> {
    use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
    use chacha20poly1305::{ChaCha20Poly1305, Nonce};

    let plain = serde_json::to_vec(map)
        .map_err(|e| BridgeError::NotImpl(format!("序列化密钥库失败：{e}")))?;
    let cipher = ChaCha20Poly1305::new_from_slice(key)
        .map_err(|e| BridgeError::NotImpl(format!("初始化 AEAD 失败：{e}")))?;
    // 每次写入都用新的随机 nonce，绝不复用固定值。
    let mut nonce = [0u8; SECRETS_NONCE_BYTES];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut nonce);
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &plain,
                aad: SECRETS_AAD,
            },
        )
        .map_err(|e| BridgeError::NotImpl(format!("加密密钥库失败：{e}")))?;
    let envelope = serde_json::json!({
        "v": 1,
        "alg": SECRETS_AEAD_ALG,
        "nonce": base64::engine::general_purpose::STANDARD.encode(nonce),
        "ct": base64::engine::general_purpose::STANDARD.encode(ct),
    });
    serde_json::to_vec(&envelope)
        .map_err(|e| BridgeError::NotImpl(format!("编码密钥信封失败：{e}")))
}

/// 解密 `{v,alg,nonce,ct}` 信封；AEAD 校验失败（篡改/密钥不匹配）一律报错。
pub(crate) fn secrets_decrypt_map(
    envelope: &serde_json::Value,
    key: &[u8; SECRETS_KEY_BYTES],
) -> Result<serde_json::Map<String, serde_json::Value>, BridgeError> {
    use chacha20poly1305::aead::{Aead as _, KeyInit as _, Payload};
    use chacha20poly1305::{ChaCha20Poly1305, Nonce};

    if envelope.get("v").and_then(serde_json::Value::as_i64) != Some(1) {
        return Err(BridgeError::NotImpl("密文版本不认识（v!=1）".into()));
    }
    if envelope.get("alg").and_then(serde_json::Value::as_str) != Some(SECRETS_AEAD_ALG) {
        return Err(BridgeError::NotImpl("密文算法不支持".into()));
    }
    let nonce_b64 = envelope
        .get("nonce")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| BridgeError::NotImpl("密文缺少 nonce".into()))?;
    let ct_b64 = envelope
        .get("ct")
        .and_then(serde_json::Value::as_str)
        .ok_or_else(|| BridgeError::NotImpl("密文缺少 ct".into()))?;
    let nonce = base64::engine::general_purpose::STANDARD
        .decode(nonce_b64)
        .map_err(|_| BridgeError::NotImpl("密文 nonce 损坏".into()))?;
    if nonce.len() != SECRETS_NONCE_BYTES {
        return Err(BridgeError::NotImpl("密文 nonce 长度不对".into()));
    }
    let ct = base64::engine::general_purpose::STANDARD
        .decode(ct_b64)
        .map_err(|_| BridgeError::NotImpl("密文 ct 损坏".into()))?;
    let cipher = ChaCha20Poly1305::new_from_slice(key)
        .map_err(|e| BridgeError::NotImpl(format!("初始化 AEAD 失败：{e}")))?;
    let plain = cipher
        .decrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: &ct,
                aad: SECRETS_AAD,
            },
        )
        .map_err(|_| {
            BridgeError::NotImpl("密文损坏或密钥不匹配；不会覆盖或重置（AEAD 校验失败）".into())
        })?;
    serde_json::from_slice(&plain)
        .map_err(|_| BridgeError::NotImpl("解密后的密钥库不是 JSON 对象；不会覆盖或重置".into()))
}

/// 读本地密钥库：新密文信封走 AEAD；旧明文 map 读出来后**立刻就地加密迁移**。
/// 格式不明 / 解密失败 / 密钥缺失都返回错误，绝不返回空 map 覆盖用户数据。
pub(crate) fn secrets_file_load<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    data_path: &std::path::Path,
    key_path: &std::path::Path,
) -> Result<serde_json::Map<String, serde_json::Value>, BridgeError> {
    let core = app.bridge_state::<CoreState>()?;
    let bytes = match std::fs::read(data_path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(serde_json::Map::new()),
        Err(e) => return Err(BridgeError::NotImpl(format!("读取密钥文件失败：{e}"))),
    };
    let value: serde_json::Value = serde_json::from_slice(&bytes)
        .map_err(|e| BridgeError::NotImpl(format!("密钥文件不是合法 JSON：{e}")))?;

    // 新密文信封：同时带 alg/nonce/ct（v 由解密函数校验）。
    let is_envelope = value.is_object()
        && value.get("alg").is_some()
        && value.get("nonce").is_some()
        && value.get("ct").is_some();
    if is_envelope {
        // 密文在但密钥文件缺失：明确报错，绝不新建空密钥去"解密"或覆盖密文。
        if !key_path.exists() {
            return Err(BridgeError::NotImpl(
                "密钥文件缺失，已有密文无法解密；不会覆盖或重置".into(),
            ));
        }
        let key = secrets_master_key(key_path, false, Some(&core))?;
        return secrets_decrypt_map(&value, &key);
    }

    // 旧明文 map（{key: "value"}）：读得出来就立刻改写为加密格式（就地替换）。
    let legacy = value.as_object().ok_or_else(|| {
        BridgeError::NotImpl("密钥文件格式不认识（既非密文信封也非明文 map），拒绝覆盖".into())
    })?;
    // 先确保主密钥可用，再加密写回；任一步失败都不覆盖原明文文件。
    let key = secrets_master_key(key_path, true, Some(&core))?;
    secrets_file_save_encrypted(data_path, &key, legacy)?;
    Ok(legacy.clone())
}

/// 加密并原子写入数据文件（write_private 0600）。
pub(crate) fn secrets_file_save_encrypted(
    path: &std::path::Path,
    key: &[u8; SECRETS_KEY_BYTES],
    map: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), BridgeError> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| BridgeError::NotImpl(format!("创建密钥目录失败：{e}")))?;
    }
    let bytes = secrets_encrypt_map(map, key)?;
    crate::write_private(path, &bytes)
        .map_err(|e| BridgeError::NotImpl(format!("写入加密密钥文件失败：{e}")))
}

pub(crate) fn secrets_file_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
) -> Result<Option<String>, BridgeError> {
    let (Some(data_path), Some(key_path)) = (secrets_file_path(app), secrets_key_file_path(app))
    else {
        return Ok(None);
    };
    let map = secrets_file_load(app, &data_path, &key_path)?;
    Ok(map
        .get(key)
        .and_then(serde_json::Value::as_str)
        .map(str::to_string))
}

pub(crate) fn secrets_file_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
    value: &str,
) -> Result<(), BridgeError> {
    let (Some(data_path), Some(key_path)) = (secrets_file_path(app), secrets_key_file_path(app))
    else {
        return Err(BridgeError::NotImpl(
            "系统钥匙串不可用且应用数据目录不可用，无法安全持久化密钥".into(),
        ));
    };
    let core = app.bridge_state::<CoreState>()?;
    let mut map = secrets_file_load(app, &data_path, &key_path)?;
    map.insert(
        key.to_string(),
        serde_json::Value::String(value.to_string()),
    );
    let master = secrets_master_key(&key_path, true, Some(&core))?;
    secrets_file_save_encrypted(&data_path, &master, &map)?;
    // 成功写入即确认文件后端可用（首次成功前 status 报 unknown，不乐观报 file）。
    core.record_secrets_backend(SecretsBackend::EncryptedFile);
    Ok(())
}

pub(crate) fn secrets_file_delete<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
) -> Result<bool, BridgeError> {
    let (Some(data_path), Some(key_path)) = (secrets_file_path(app), secrets_key_file_path(app))
    else {
        return Ok(false);
    };
    let core = app.bridge_state::<CoreState>()?;
    let mut map = secrets_file_load(app, &data_path, &key_path)?;
    let existed = map.remove(key).is_some();
    if existed {
        let master = secrets_master_key(&key_path, true, Some(&core))?;
        secrets_file_save_encrypted(&data_path, &master, &map)?;
        core.record_secrets_backend(SecretsBackend::EncryptedFile);
    }
    Ok(existed)
}

// ============================ 文件 ============================

pub(crate) fn platform_file_pick<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    accept: Option<&str>,
    multiple: bool,
) -> Result<serde_json::Value, BridgeError> {
    let mut builder = app.dialog().file();
    if let Some(accept) = accept {
        let exts = parse_accept_extensions(accept);
        if !exts.is_empty() {
            let refs: Vec<&str> = exts.iter().map(String::as_str).collect();
            builder = builder.add_filter("选择的文件", &refs);
        }
    }
    let picked: Option<Vec<tauri_plugin_dialog::FilePath>> = if multiple {
        builder.blocking_pick_files()
    } else {
        builder.blocking_pick_file().map(|p| vec![p])
    };
    let Some(paths) = picked else {
        return Err(BridgeError::Cancelled("用户取消了文件选择".into()));
    };
    let mut files = Vec::with_capacity(paths.len());
    for fp in paths {
        let path = file_path_to_string(&fp);
        let (name, size, last_modified) = match std::fs::metadata(&path) {
            Ok(meta) => {
                let name = std::path::Path::new(&path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_string();
                let modified = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_millis() as i64);
                (name, meta.len(), modified)
            }
            Err(_) => (String::new(), 0, None),
        };
        files.push(serde_json::json!({
            "name": name,
            "size": size,
            "type": mime_from_path(&path),
            "last_modified": last_modified,
            "path": path,
        }));
        // 用户经系统对话框显式选择 = 授权该文件：登记 canonical 路径，
        // 之后 platform.file.open 才能在允许根之外合法打开它。
        state.file_handles().grant(&path);
    }
    Ok(serde_json::json!({"files": files}))
}

/// `platform.file.open` 的允许根：app data / app cache / 系统临时目录。
/// 全部 best-effort：某个目录解析失败（平台差异/未初始化）只跳过，不阻断其余根。
/// 用户经系统对话框显式选择的文件走 `FileHandleTable.authorized` 集合，不在此列。
pub(crate) fn platform_file_allowed_roots<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Vec<std::path::PathBuf> {
    let resolver = app.path();
    let mut roots = Vec::new();
    for resolved in [
        resolver.app_data_dir(),
        resolver.app_cache_dir(),
        resolver.temp_dir(),
    ] {
        if let Ok(dir) = resolved {
            roots.push(dir);
        }
    }
    roots
}

/// `platform.file.open {path}`：规范化 + 允许根/对话框授权校验，通过后发不透明句柄。
/// 安全边界在 Rust 侧：前端拦不住直接打 core_dispatch 的调用方。
pub(crate) fn platform_file_open<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    path: &str,
) -> Result<serde_json::Value, BridgeError> {
    let roots = platform_file_allowed_roots(app);
    let (handle, canonical) = state
        .file_handles()
        .open(path, &roots)
        .map_err(file_handle_err)?;
    let size = std::fs::metadata(&canonical).map(|m| m.len()).unwrap_or(0);
    Ok(serde_json::json!({
        "handle": handle,
        "path": canonical.to_string_lossy(),
        "size": size,
    }))
}

/// `platform.file.read_chunk {handle, offset, length}`：只认句柄，不再接受 path。
pub(crate) fn platform_file_read_chunk<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    handle: u64,
    offset: usize,
    length: usize,
) -> Result<serde_json::Value, BridgeError> {
    let roots = platform_file_allowed_roots(app);
    // 锁内只做句柄解析（含重新 canonicalize/授权），拿到路径后释放锁再做文件 IO。
    let path = state
        .file_handles()
        .resolve_for_read(handle, &roots)
        .map_err(file_handle_err)?;
    read_chunk_from_disk(&path, offset, length)
}

/// `platform.file.close {handle}`：注销句柄；未知句柄幂等返回 closed:false。
pub(crate) fn platform_file_close(
    state: &AppState,
    handle: u64,
) -> Result<serde_json::Value, BridgeError> {
    let closed = state.file_handles().close(handle);
    Ok(serde_json::json!({"handle": handle, "closed": closed}))
}

/// 句柄表语义错误 → 桥契约错误码（Permission→FORBIDDEN，禁 NotImpl）。
pub(crate) fn file_handle_err(e: crate::app_state::FileHandleError) -> BridgeError {
    use crate::app_state::FileHandleError;
    match e {
        FileHandleError::Permission(m) => BridgeError::Permission(m),
        FileHandleError::NotFound(m) => BridgeError::NotFound(m),
        FileHandleError::Validation(m) => BridgeError::Validation(m),
        FileHandleError::Io(m) => BridgeError::Io(m),
    }
}

/// 本地文件 IO 错误 → 语义化桥错误：NotFound/Permission/Io，**禁止 NotImpl**。
pub(crate) fn io_err_to_bridge(e: std::io::Error) -> BridgeError {
    match e.kind() {
        std::io::ErrorKind::NotFound => BridgeError::NotFound(format!("文件不存在：{e}")),
        std::io::ErrorKind::PermissionDenied => {
            BridgeError::Permission(format!("没有文件访问权限：{e}"))
        }
        _ => BridgeError::Io(format!("文件 IO 失败：{e}")),
    }
}

/// 按偏移/长度从磁盘读一块并 base64 编码；offset 越界 → VALIDATION。
pub(crate) fn read_chunk_from_disk(
    path: &std::path::Path,
    offset: usize,
    length: usize,
) -> Result<serde_json::Value, BridgeError> {
    use std::io::{Read, Seek};
    let mut file = std::fs::File::open(path).map_err(io_err_to_bridge)?;
    let total = file.metadata().map(|m| m.len()).map_err(io_err_to_bridge)?;
    if offset as u64 > total {
        return Err(BridgeError::Validation("offset 超出文件大小".into()));
    }
    file.seek(std::io::SeekFrom::Start(offset as u64))
        .map_err(io_err_to_bridge)?;
    let cap = length.min(PLATFORM_BLOB_MAX);
    let mut buf = vec![0u8; cap];
    let n = file.read(&mut buf).map_err(io_err_to_bridge)?;
    buf.truncate(n);
    let eof = (offset + n) as u64 >= total;
    Ok(serde_json::json!({
        "base64": base64::engine::general_purpose::STANDARD.encode(&buf),
        "eof": eof,
    }))
}

pub(crate) fn platform_file_save<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    suggested_name: &str,
    mime: Option<&str>,
    base64_text: &str,
) -> Result<serde_json::Value, BridgeError> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64_text)
        .map_err(|e| BridgeError::Validation(format!("base64 解码失败：{e}")))?;
    let mut builder = app.dialog().file().set_file_name(suggested_name);
    if let Some(mime) = mime {
        if let Some(ext) = mime_to_ext(mime) {
            builder = builder.add_filter("文件", &[ext]);
        }
    }
    let Some(fp) = builder.blocking_save_file() else {
        return Err(BridgeError::Cancelled("用户取消了保存".into()));
    };
    let path = file_path_to_string(&fp);
    std::fs::write(&path, &bytes).map_err(io_err_to_bridge)?;
    // 用户经保存对话框显式选择了写入位置 = 授权该文件，之后可经 open 句柄读回。
    state.file_handles().grant(&path);
    Ok(serde_json::json!({"path": path}))
}

pub(crate) fn file_path_to_string(fp: &tauri_plugin_dialog::FilePath) -> String {
    match fp {
        tauri_plugin_dialog::FilePath::Path(p) => p.to_string_lossy().to_string(),
        tauri_plugin_dialog::FilePath::Url(u) => u
            .to_file_path()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| u.to_string()),
    }
}

/// 把 accept 字符串（`.png,.jpg` / `image/png` / `image/*`）解析成对话框扩展名列表。
pub(crate) fn parse_accept_extensions(accept: &str) -> Vec<String> {
    let mut out = Vec::new();
    for part in accept.split(',') {
        let token = part.trim().trim_start_matches('.').trim();
        if token.is_empty() {
            continue;
        }
        if let Some(sub) = token.split('/').nth(1) {
            if sub == "*" || sub.is_empty() {
                continue; // 通配 MIME 无法映射成具体扩展名过滤
            }
            out.push(sub.to_string());
        } else {
            out.push(token.to_string());
        }
    }
    out
}

pub(crate) fn mime_from_path(path: &str) -> String {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "txt" => "text/plain",
        "json" => "application/json",
        "mp4" => "video/mp4",
        "mp3" => "audio/mpeg",
        _ => "",
    }
    .to_string()
}

pub(crate) fn mime_to_ext(mime: &str) -> Option<&'static str> {
    match mime.to_ascii_lowercase().as_str() {
        "image/png" => Some("png"),
        "image/jpeg" => Some("jpg"),
        "image/gif" => Some("gif"),
        "image/webp" => Some("webp"),
        "application/pdf" => Some("pdf"),
        "text/plain" => Some("txt"),
        "application/json" => Some("json"),
        "video/mp4" => Some("mp4"),
        "audio/mpeg" => Some("mp3"),
        _ => None,
    }
}

// ============================ 启动期能力探测 ============================

/// 启动时对平台原生能力做一次**真实**探测，结果写入 [`PlatformCaps`] 并由
/// `CoreState::set_platform_caps` 缓存；`capabilities()` 只读缓存，绝不硬编码 true。
///
/// 探测本身不残留用户数据：钥匙串用固定探针键 set/get/delete 后即清；托盘探针图标
/// build 后立即 drop（TrayIcon 引用计数，最后一个句柄 drop 时图标移除）；其余为只读
/// 状态/权限查询。某个子系统探测失败只把对应 flag 置 false，不影响其它项，也不 panic。
/// 首次 `core_capabilities` 时懒探测（此时 `app.run()` 已在跑、各插件 setup 已完成，
/// 托管状态与托盘后端都可用）。只跑一次；keyring 探测放后台线程，不阻塞能力回执。
///
/// 为什么不在 lib.rs 的 `.build()?` 之后、`app.run()` 之前探测：
/// - global-shortcut/dialog/clipboard 的状态是在各自插件的 `.setup()` 钩子里
///   `app.manage(...)` 的（见 registry 源码 tauri-plugin-global-shortcut-2.4.1/src/lib.rs:507、
///   tauri-plugin-dialog-2.9.0/src/desktop.rs:20、tauri-plugin-clipboard-manager-2.5.0/src/desktop.rs:22），
///   run 前 `try_state` 必为 None，会把好插件误报成 false；
/// - 托盘 `TrayIconBuilder::build` 底层在 Linux 依赖主线程/事件循环，run 前 build+drop
///   时机不保证合法。懒探测 + 主线程派发规避这两点。
pub(crate) fn ensure_platform_caps<R: tauri::Runtime>(app: &tauri::AppHandle<R>, core: &CoreState) {
    if core.caps_probed.swap(true, Ordering::SeqCst) {
        return;
    }
    // 同步项先写一份（keyring 字段先 false，后台探测完成后回填）。
    core.set_platform_caps(probe_platform_caps_sync(app));
    spawn_keyring_probe(app.clone());
}

/// 同步探测非 keyring 能力（通知/自启/快捷键/对话框/剪贴板/托盘）。
pub(crate) fn probe_platform_caps_sync<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> PlatformCaps {
    // 通知：插件调用成功且平台给出可用状态（Granted/Denied/Prompt）才算就绪；
    // Err 或 PermissionState::Unsupported（平台不支持）都报 false。
    let notifications = app
        .notification()
        .permission_state()
        .map(|state| {
            matches!(
                state,
                tauri::plugin::PermissionState::Granted
                    | tauri::plugin::PermissionState::Denied
                    | tauri::plugin::PermissionState::Prompt
            )
        })
        .unwrap_or(false);

    // 开机自启：插件 API 能返回 is_enabled 即视为就绪（无论当前是否已启用）。
    let autostart = app.autolaunch().is_enabled().is_ok();

    // 全局快捷键 / 文件对话框 / 剪贴板：插件 setup 成功后会把托管状态 manage 进 App，
    // try_state 命中即说明插件初始化成功；未命中（插件未注册/setup 失败）报 false。
    // 泛型参数就是插件 setup 时 manage 的状态类型（见各插件源码），无需额外 trait 约束：
    // GlobalShortcut<R>/Dialog<R>/Clipboard<R> 均为 Send + Sync + 'static。
    let global_shortcuts = app
        .try_state::<tauri_plugin_global_shortcut::GlobalShortcut<R>>()
        .is_some();
    let file_picker = app.try_state::<tauri_plugin_dialog::Dialog<R>>().is_some();
    let clipboard = app
        .try_state::<tauri_plugin_clipboard_manager::Clipboard<R>>()
        .is_some();

    // 托盘：真正 build 一个探针图标（主线程派发），成功（当前平台有托盘后端）才报 true。
    let tray = probe_tray_icon(app);

    PlatformCaps {
        // keyring 由后台线程探测后经 set_secrets_os_backed 回填；这里先保守 false。
        secrets_os_backed: false,
        tray,
        notifications,
        autostart,
        global_shortcuts,
        file_picker,
        clipboard,
    }
}

/// 后台线程探测 keyring，完成后回填 secrets_os_backed；不阻塞 capabilities 回执。
/// Linux 无 D-Bus/Secret Service 时探针可能阻塞在 D-Bus 握手，故必须离线程。
pub(crate) fn spawn_keyring_probe<R: tauri::Runtime>(app: tauri::AppHandle<R>) {
    std::thread::spawn(move || {
        let backed = probe_keyring_os_backed();
        if let Some(core) = app.try_state::<CoreState>() {
            core.set_secrets_os_backed(backed);
        }
    });
}

/// 钥匙串后端可达性探针：对固定探针键做 set→get→delete。
///
/// Linux 无 Secret Service/D-Bus 时 `keyring::Entry::new` 可能仍成功，但 `set_password`
/// 会阻塞/返回 Err（无可用后端）。先做无 D-Bus 预检快速失败，再在后台线程真探测；
/// 据此如实报 false，此时 `platform.secrets.*` 走应用数据目录 AEAD 文件兜底。
pub(crate) fn probe_keyring_os_backed() -> bool {
    if !keyring_dbus_precheck() {
        return false;
    }
    const PROBE_SERVICE: &str = "wxlike-desktop";
    const PROBE_KEY: &str = "__capability_probe__";
    let Ok(entry) = keyring::Entry::new(PROBE_SERVICE, PROBE_KEY) else {
        return false;
    };
    if entry.set_password("probe").is_err() {
        return false;
    }
    // 用全新 Entry 回读：仅同 Entry 可读说明是进程内 mock 后端，不算真实持久化钥匙串。
    let readable = keyring::Entry::new(PROBE_SERVICE, PROBE_KEY)
        .and_then(|fresh| fresh.get_password())
        .is_ok_and(|value| value == "probe");
    // 清理探针键；删除失败不影响探测结论（键名固定且非用户数据）。
    let _ = entry.delete_credential();
    readable
}

/// Linux 会话总线预检：既无 DBUS_SESSION_BUS_ADDRESS 也无系统总线套接字时，
/// Secret Service 基本不可用，直接跳过 keyring 探测，避免 D-Bus 连接卡死启动。
#[cfg(target_os = "linux")]
pub(crate) fn keyring_dbus_precheck() -> bool {
    std::env::var("DBUS_SESSION_BUS_ADDRESS").is_ok()
        || std::path::Path::new("/run/dbus/system_bus_socket").exists()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn keyring_dbus_precheck() -> bool {
    true
}
