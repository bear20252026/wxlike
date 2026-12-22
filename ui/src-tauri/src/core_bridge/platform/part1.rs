use super::super::*;
use base64::Engine as _;
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_dialog::DialogExt as _;
use tauri_plugin_notification::NotificationExt as _;

// Windows icacls DACL 收紧、AEAD secrets-file 读写、keyring 探针均已在 #685 迁入
// `wxlike_client_native::secrets`（acl/vault/os 子模块）；ui 侧只保留下面的
// 启动能力探测线程与文件/窗口等平台机制，不再保留第二份密钥实现。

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
/// 探针机制（含 D-Bus 预检与全新 Entry 回读）已迁入
/// `wxlike_client_native::secrets::probe_keyring_os_backed`（#685）。
pub(crate) fn spawn_keyring_probe<R: tauri::Runtime>(app: tauri::AppHandle<R>) {
    std::thread::spawn(move || {
        let backed =
            wxlike_client_native::secrets::probe_keyring_os_backed(PLATFORM_SECRET_SERVICE);
        if let Some(core) = app.try_state::<CoreState>() {
            core.set_secrets_os_backed(backed);
        }
    });
}
