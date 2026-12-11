// platform 域：窗口 / 通知 / 开机自启 / 全局快捷键 / 托盘角标 / 钥匙串 /
// 文件对话框与分块读取 / 剪贴板。
//
// 接线原则（契约 desktop-bridge-contract.md §platform）：
// - 优先真实 Tauri 2 API：窗口走 `get_webview_window` core API；托盘走
//   `tauri` 的 `tray-icon` feature；通知/自启/快捷键/对话框/剪贴板走对应
//   `tauri-plugin-*` 的 Rust API（lib.rs Builder 上 init，不走 capabilities IPC）。
// - 钥匙串走 `keyring`（macOS Keychain / Windows Credential Manager /
//   Linux Secret Service）；不可用时**如实**降级到应用数据目录里的 AEAD 加密文件
//   （ChaCha20Poly1305，主密钥存独立 0600 密钥文件），并在每个 action 的
//   `data.storage` 里写 `"file"`，绝不谎报 `os_keychain`，也绝不回退明文。
// - 当前平台/运行时拿不到能力时返回 `NOT_IMPLEMENTED`，原因写进 `message`；
//   用户在原生对话框取消返回 `CANCELLED`。绝不 catch 错误后返回 ok。

use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_clipboard_manager::ClipboardExt as _;
use tauri_plugin_dialog::DialogExt as _;
use tauri_plugin_global_shortcut::GlobalShortcutExt as _;
use tauri_plugin_notification::NotificationExt as _;
use base64::Engine as _;

const PLATFORM_SECRET_SERVICE: &str = "wxlike-desktop";
const PLATFORM_BLOB_MAX: usize = 8 * 1024 * 1024;

// ---- 开机自启的系统机制（tauri-plugin-autostart → auto-launch crate）----
// 插件真实写入：macOS `~/Library/LaunchAgents/com.wxlike.desktop.plist`；
// Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`；
// Linux `~/.config/autostart/*.desktop`。下面的纯函数把"实际管理的工件路径/键"
// 暴露给 UI 与单测；测试用可注入 home，绝不真改用户系统。
fn autostart_home_dir() -> Option<std::path::PathBuf> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(std::path::PathBuf::from)
}

/// macOS LaunchAgent plist 路径（与 auto-launch 的 macos 实现同文件名）。
#[allow(dead_code)] // 非 macOS 构建下仅用于单测/文档对账
fn autostart_launch_agent_path(home: &std::path::Path) -> std::path::PathBuf {
    home.join("Library/LaunchAgents/com.wxlike.desktop.plist")
}

/// Windows 当前用户 Run 注册表键（与 auto-launch 的 windows 实现同键）。
#[allow(dead_code)] // 非 Windows 构建下仅用于单测/文档对账
fn autostart_windows_run_key() -> &'static str {
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"
}

fn autostart_mechanism_info() -> (&'static str, String) {
    #[cfg(target_os = "macos")]
    {
        let artifact = autostart_home_dir()
            .map(|h| autostart_launch_agent_path(&h).to_string_lossy().into_owned())
            .unwrap_or_else(|| "~/Library/LaunchAgents/com.wxlike.desktop.plist".to_string());
        (
            "tauri-plugin-autostart（auto-launch）→ macOS LaunchAgent",
            artifact,
        )
    }
    #[cfg(target_os = "windows")]
    {
        (
            "tauri-plugin-autostart（auto-launch）→ Windows 注册表 Run",
            autostart_windows_run_key().to_string(),
        )
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let artifact = autostart_home_dir()
            .map(|h| {
                h.join(".config/autostart/wxlike.desktop")
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_else(|| "~/.config/autostart/wxlike.desktop".to_string());
        (
            "tauri-plugin-autostart（auto-launch）→ XDG 自启 .desktop",
            artifact,
        )
    }
}

// ---- 本地密钥兜底：AEAD 加密文件（无 Secret Service 时）----
/// 加密数据文件（信封 JSON，只存 nonce+密文，明文 map 不落盘）。
const SECRETS_DATA_FILE: &str = "secrets-file.json";
/// 独立主密钥文件（32 字节原始随机密钥，write_private 0600，与数据文件分开）。
const SECRETS_KEY_FILE: &str = "secrets-file.key";
const SECRETS_AEAD_ALG: &str = "ChaCha20Poly1305";
const SECRETS_KEY_BYTES: usize = 32;
const SECRETS_NONCE_BYTES: usize = 12;
/// AEAD 附加认证数据：绑定用途/版本，防止密文被挪用到别的上下文。
const SECRETS_AAD: &[u8] = b"wxlike-desktop-secrets-v1";

pub(crate) fn platform_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<serde_json::Value, BridgeError> {
    match req.action_id.as_str() {
        // ---- 窗口控制（core API，无插件）----
        "platform.window.minimize" => {
            let win = platform_main_window(app)?;
            win.minimize()
                .map_err(platform_window_err)?;
            Ok(serde_json::json!({"minimized": true}))
        }
        "platform.window.toggle_maximize" => {
            let win = platform_main_window(app)?;
            let maximized = win.is_maximized().unwrap_or(false);
            if maximized {
                win.unmaximize().map_err(platform_window_err)?;
                Ok(serde_json::json!({"maximized": false}))
            } else {
                win.maximize().map_err(platform_window_err)?;
                Ok(serde_json::json!({"maximized": true}))
            }
        }
        "platform.window.close" => {
            let win = platform_main_window(app)?;
            win.close().map_err(platform_window_err)?;
            Ok(serde_json::json!({"closed": true}))
        }
        "platform.window.fullscreen" => {
            let enabled = req
                .params
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .ok_or_else(|| BridgeError::Validation("缺少 enabled（bool）".into()))?;
            let win = platform_main_window(app)?;
            win.set_fullscreen(enabled).map_err(platform_window_err)?;
            Ok(serde_json::json!({"fullscreen": enabled}))
        }

        // ---- 通知 ----
        // 契约：插件/平台不可用时 permission/request 回 state:"unsupported"（不是错误信封）。
        "platform.notification.permission" => {
            let state = match app.notification().permission_state() {
                Ok(state) => notif_permission_str(state),
                Err(_) => "unsupported",
            };
            Ok(serde_json::json!({"state": state}))
        }
        "platform.notification.request" => {
            let state = match app.notification().request_permission() {
                Ok(state) => notif_permission_str(state),
                Err(_) => "unsupported",
            };
            Ok(serde_json::json!({"state": state}))
        }
        "platform.notification.show" => {
            let title = required_str(&req.params, "title")?;
            let body = req
                .params
                .get("body")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let silent = req
                .params
                .get("silent")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            let mut notification = app.notification().builder().title(title).body(body);
            if silent {
                notification = notification.silent();
            }
            notification
                .show()
                .map_err(|e| platform_plugin_err("弹出通知", e))?;
            Ok(serde_json::json!({"shown": true}))
        }

        // ---- 开机自启（tauri-plugin-autostart 真插件：macOS LaunchAgent / Windows Run）----
        "platform.autostart.get" => {
            // 契约：supported=false 不是报错（当前平台/插件不可用时如实上报）。
            let (mechanism, artifact) = autostart_mechanism_info();
            match app.autolaunch().is_enabled() {
                Ok(enabled) => Ok(serde_json::json!({
                    "enabled": enabled,
                    "supported": true,
                    "mechanism": mechanism,
                    "artifact": artifact,
                })),
                Err(_) => Ok(serde_json::json!({
                    "enabled": false,
                    "supported": false,
                    "mechanism": mechanism,
                    "artifact": artifact,
                })),
            }
        }
        "platform.autostart.set" => {
            let enabled = req
                .params
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .ok_or_else(|| BridgeError::Validation("缺少 enabled（bool）".into()))?;
            if enabled {
                app.autolaunch()
                    .enable()
                    .map_err(|e| platform_plugin_err("开启开机自启", e))?;
            } else {
                app.autolaunch()
                    .disable()
                    .map_err(|e| platform_plugin_err("关闭开机自启", e))?;
            }
            Ok(serde_json::json!({"enabled": enabled}))
        }

        // ---- 全局快捷键 ----
        "platform.shortcut.register" => {
            let accelerator = required_str(&req.params, "accelerator")?;
            let registered = accelerator.clone();
            app.global_shortcut()
                .on_shortcut(accelerator.as_str(), move |a, _shortcut, event| {
                    use tauri_plugin_global_shortcut::ShortcutState;
                    if event.state == ShortcutState::Pressed {
                        // 触发时发 core://event，event_type="platform.shortcut"。
                        emit_core(
                            a,
                            "platform.shortcut",
                            "platform",
                            serde_json::json!({"accelerator": registered}),
                        );
                    }
                })
                .map_err(|e| platform_plugin_err("注册全局快捷键", e))?;
            Ok(serde_json::json!({"registered": true}))
        }
        "platform.shortcut.unregister" => {
            let accelerator = required_str(&req.params, "accelerator")?;
            app.global_shortcut()
                .unregister(accelerator.as_str())
                .map_err(|e| platform_plugin_err("注销全局快捷键", e))?;
            Ok(serde_json::json!({"registered": false}))
        }

        // ---- 托盘角标 ----
        "platform.tray.set_badge" => {
            let count = req
                .params
                .get("count")
                .and_then(serde_json::Value::as_i64)
                .ok_or_else(|| BridgeError::Validation("缺少 count（整数）".into()))?;
            platform_tray_set_badge(app, count)
        }

        // ---- 钥匙串 ----
        "platform.secrets.get" => {
            let key = required_str(&req.params, "key")?;
            platform_secret_get(app, &key)
        }
        "platform.secrets.set" => {
            let key = required_str(&req.params, "key")?;
            let value = required_str(&req.params, "value")?;
            platform_secret_set(app, &key, &value)
        }
        "platform.secrets.delete" => {
            let key = required_str(&req.params, "key")?;
            platform_secret_delete(app, &key)
        }

        // ---- 文件（P0 安全修复：open 句柄令牌 + 允许根白名单，read_chunk 只认句柄）----
        "platform.file.pick" => {
            let accept = req
                .params
                .get("accept")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            let multiple = req
                .params
                .get("multiple")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            platform_file_pick(app, state, accept.as_deref(), multiple)
        }
        "platform.file.open" => {
            let path = required_str(&req.params, "path")?;
            platform_file_open(app, state, &path)
        }
        "platform.file.read_chunk" => {
            // 破坏性契约变更（breaking）：旧入参 {path,offset,length} 不再接受。
            // 调用方必须先 platform.file.open 拿 handle，再 {handle,offset,length}。
            // 仍传 path 时显式 VALIDATION，避免静默按旧语义读任意路径。
            if req.params.get("path").is_some() {
                return Err(BridgeError::Validation(
                    "path 字段不再接受：请先调用 platform.file.open 获取 handle，再用 handle 分块读取".into(),
                ));
            }
            let handle = req
                .params
                .get("handle")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| {
                    BridgeError::Validation("缺少 handle（u64）：请先调用 platform.file.open".into())
                })?;
            let offset = req
                .params
                .get("offset")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as usize;
            let length = req
                .params
                .get("length")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(PLATFORM_BLOB_MAX as u64) as usize;
            platform_file_read_chunk(app, state, handle, offset, length)
        }
        "platform.file.close" => {
            let handle = req
                .params
                .get("handle")
                .and_then(serde_json::Value::as_u64)
                .ok_or_else(|| BridgeError::Validation("缺少 handle（u64）".into()))?;
            platform_file_close(state, handle)
        }
        "platform.file.save" => {
            let suggested_name = required_str(&req.params, "suggested_name")?;
            let mime = req
                .params
                .get("mime")
                .and_then(serde_json::Value::as_str)
                .map(str::to_string);
            let base64 = required_str(&req.params, "base64")?;
            platform_file_save(app, state, &suggested_name, mime.as_deref(), &base64)
        }

        // ---- 剪贴板 ----
        "platform.clipboard.write" => {
            let text = required_str(&req.params, "text")?;
            app.clipboard()
                .write_text(text)
                .map_err(|e| platform_plugin_err("写入剪贴板", e))?;
            Ok(serde_json::json!({"written": true}))
        }

        other => Err(BridgeError::NotImpl(format!(
            "platform 域未实现 action：{other}"
        ))),
    }
}

// ============================ 窗口 ============================

fn platform_main_window<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<tauri::WebviewWindow<R>, BridgeError> {
    app.get_webview_window("main")
        .or_else(|| app.webview_windows().into_values().next())
        .ok_or_else(|| {
            BridgeError::NotImpl(
                "当前没有可用的主窗口（get_webview_window(\"main\") 与 webview_windows() 均为空），窗口控制无法执行"
                    .into(),
            )
        })
}

fn platform_window_err(e: tauri::Error) -> BridgeError {
    BridgeError::NotImpl(format!("窗口控制失败（当前平台/运行时可能不支持）：{e}"))
}

fn platform_plugin_err<E: std::fmt::Display>(what: &str, e: E) -> BridgeError {
    BridgeError::NotImpl(format!("{what}失败（插件未初始化或当前平台不支持）：{e}"))
}

fn notif_permission_str(state: tauri::plugin::PermissionState) -> &'static str {
    match state {
        tauri::plugin::PermissionState::Granted => "granted",
        tauri::plugin::PermissionState::Denied => "denied",
        tauri::plugin::PermissionState::Prompt => "prompt",
        tauri::plugin::PermissionState::PromptWithRationale => "prompt_with_rationale",
    }
}

// ============================ 托盘 ============================

fn platform_tray_set_badge<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    count: i64,
) -> Result<serde_json::Value, BridgeError> {
    // tauri 2 核心托盘没有跨平台的原生角标计数 API：macOS 用状态栏标题显示数字，
    // Linux 最佳努力（部分面板显示标题），Windows 不支持时 set_title 报错——
    // 报错就如实 NOT_IMPLEMENTED，不伪造成功。
    let tray = match app.tray_by_id("wxlike-main") {
        Some(tray) => tray,
        None => {
            let mut builder = tauri::tray::TrayIconBuilder::with_id("wxlike-main");
            if let Some(icon) = app.default_window_icon() {
                builder = builder.icon(icon.clone());
            }
            builder.build(app).map_err(|e| {
                BridgeError::NotImpl(format!("创建托盘图标失败（当前平台可能无托盘支持）：{e}"))
            })?
        }
    };
    let title = if count <= 0 { None } else { Some(count.to_string()) };
    tray.set_title(title).map_err(|e| {
        BridgeError::NotImpl(format!(
            "当前平台托盘不支持角标计数（tauri 2 核心托盘 set_title 失败）：{e}"
        ))
    })?;
    Ok(serde_json::json!({"count": count}))
}

// ============================ 钥匙串 ============================

fn platform_secret_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
) -> Result<serde_json::Value, BridgeError> {
    let core = app.bridge_state::<CoreState>()?;
    let mut os_reachable = false;
    if let Ok(entry) = keyring::Entry::new(PLATFORM_SECRET_SERVICE, key) {
        match entry.get_password() {
            Ok(value) => {
                core.record_secrets_backend(SecretsBackend::OsKeychain);
                return Ok(serde_json::json!({"value": value, "storage": "os_keychain"}));
            }
            Err(keyring::Error::NoEntry) => {
                // 钥匙串后端可达，只是没有这条；继续查本地加密文件（历史降级写入）。
                os_reachable = true;
            }
            Err(e) => {
                // 后端不可用（如 Linux 无 Secret Service / 凭据库锁定）：降级 AEAD 文件。
                // Q-27：keyring 错误 Display 可能内嵌 key（手机号/邮箱/token），先脱敏再落日志。
                eprintln!(
                    "[platform.secrets] keyring 读取失败，降级加密文件存储 key={} err={}",
                    redact_log_value(key),
                    redact_log_text(&e.to_string())
                );
            }
        }
    }
    match secrets_file_get(app, key) {
        Ok(Some(value)) => {
            core.record_secrets_backend(SecretsBackend::EncryptedFile);
            Ok(serde_json::json!({"value": value, "storage": "file"}))
        }
        Ok(None) => {
            if os_reachable {
                // keyring 后端可达但无此键：如实报 os_keychain。
                core.record_secrets_backend(SecretsBackend::OsKeychain);
                Ok(serde_json::json!({"value": serde_json::Value::Null, "storage": "os_keychain"}))
            } else {
                // 尚无成功读写：用运行时状态（unknown/file/none），不乐观报 file。
                let storage = secrets_backend_status(app, &core).as_str();
                if storage == SecretsBackend::None.as_str() {
                    return Err(BridgeError::NotImpl(
                        "系统钥匙串不可用且应用数据目录不可用，无法读取密钥".into(),
                    ));
                }
                Ok(serde_json::json!({"value": serde_json::Value::Null, "storage": storage}))
            }
        }
        Err(e) => Err(e),
    }
}

fn platform_secret_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
    value: &str,
) -> Result<serde_json::Value, BridgeError> {
    let core = app.bridge_state::<CoreState>()?;
    if let Ok(entry) = keyring::Entry::new(PLATFORM_SECRET_SERVICE, key) {
        match entry.set_password(value) {
            Ok(()) => {
                core.record_secrets_backend(SecretsBackend::OsKeychain);
                return Ok(serde_json::json!({"stored": true, "storage": "os_keychain"}));
            }
            Err(e) => {
                // Q-27：只记录脱敏后的 key 与错误；绝不能把 value（密钥原文）写进日志。
                eprintln!(
                    "[platform.secrets] keyring 写入失败，降级 AEAD 加密文件存储 key={} err={}",
                    redact_log_value(key),
                    redact_log_text(&e.to_string())
                );
            }
        }
    }
    // 无 keyring 时走加密文件；密钥文件建不出来会在这里硬失败（NOT_IMPLEMENTED），
    // 绝不退回明文。secrets_file_set 成功后会记账 EncryptedFile。
    secrets_file_set(app, key, value)?;
    Ok(serde_json::json!({"stored": true, "storage": "file"}))
}

fn platform_secret_delete<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
) -> Result<serde_json::Value, BridgeError> {
    let core = app.bridge_state::<CoreState>()?;
    let mut os_deleted = false;
    if let Ok(entry) = keyring::Entry::new(PLATFORM_SECRET_SERVICE, key) {
        match entry.delete_credential() {
            Ok(()) => {
                core.record_secrets_backend(SecretsBackend::OsKeychain);
                return Ok(serde_json::json!({"deleted": true}));
            }
            Err(keyring::Error::NoEntry) => {
                os_deleted = true; // 本来就不存在，视为已删；继续清文件兜底。
            }
            Err(e) => {
                // Q-27：删除失败错误可能内嵌 key，脱敏后再记录（短 opaque id 保留关联）。
                eprintln!(
                    "[platform.secrets] keyring 删除失败，继续清文件存储 key={} err={}",
                    redact_log_value(key),
                    redact_log_text(&e.to_string())
                );
            }
        }
    }
    match secrets_file_delete(app, key) {
        Ok(true) => Ok(serde_json::json!({"deleted": true})),
        Ok(false) => Ok(serde_json::json!({"deleted": os_deleted})),
        Err(e) => Err(e),
    }
}

/// 密钥存储后端四态（`data.storage` 与 `secrets.status` 共用同一口径）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SecretsBackend {
    /// 系统钥匙串（启动 keyring 探针成功，或本次 keyring 读写成功）。
    OsKeychain,
    /// 应用数据目录内的 AEAD 加密文件（主密钥存独立 keys/ 目录的 0600 密钥文件）。
    EncryptedFile,
    /// 尚未成功读写：不乐观报 file，先报 unknown（首次成功写入/读取后才确认 file）。
    Unknown,
    /// 既无系统钥匙串、数据目录也不可用（无法安全持久化）。
    None,
}

impl SecretsBackend {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            SecretsBackend::OsKeychain => "os_keychain",
            SecretsBackend::EncryptedFile => "file",
            SecretsBackend::Unknown => "unknown",
            SecretsBackend::None => "none",
        }
    }
}

/// `secrets.status` / `data.storage` 用的后端状态（运行时真实结果，不乐观臆测）：
/// 1. 启动 keyring 探测成功 → os_keychain；
/// 2. 本进程已成功读写过文件后端 → file（CoreState.secrets_runtime 记账）；
/// 3. 尚未成功读写但数据目录可解析 → unknown（密钥文件可能还没生成，不能提前报 file）；
/// 4. 数据目录都不可解析 → none。
pub(crate) fn secrets_backend_status<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    core: &CoreState,
) -> SecretsBackend {
    if core.platform_caps().secrets_os_backed {
        return SecretsBackend::OsKeychain;
    }
    if let Some(runtime) = core.secrets_runtime() {
        return runtime;
    }
    if secrets_data_dir(app).is_some() {
        SecretsBackend::Unknown
    } else {
        SecretsBackend::None
    }
}

fn secrets_data_dir<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<std::path::PathBuf> {
    if let Ok(dir) = std::env::var("WXLIKE_DATA_DIR") {
        if !dir.trim().is_empty() {
            return Some(std::path::PathBuf::from(dir));
        }
    }
    app.path().app_data_dir().ok()
}

fn secrets_file_path<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<std::path::PathBuf> {
    secrets_data_dir(app).map(|dir| dir.join(SECRETS_DATA_FILE))
}

/// 主密钥文件放在**独立子目录** `<app_config_dir>/keys/secrets-file.key`（目录 0700），
/// 密文 `secrets-file.json` 留在数据目录；两处都走 write_private（unix 0600）。
/// 同根不同目录 + 权限隔离：密钥与密文分离，避免同目录被整体打包带走。
fn secrets_key_file_path<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Option<std::path::PathBuf> {
    secrets_data_dir(app).map(|dir| dir.join("keys").join(SECRETS_KEY_FILE))
}

/// 取（或首次创建）32 字节 AEAD 主密钥；密钥文件必须恰好 32 字节。
/// `create=false` 时缺失即报错（解密路径不允许临时造密钥）。
/// 新建密钥后做目录/ACL 加固，结果记账进 CoreState（Windows ACL 失败不假装生效）。
fn secrets_master_key(
    path: &std::path::Path,
    create: bool,
    core: Option<&CoreState>,
) -> Result<[u8; SECRETS_KEY_BYTES], BridgeError> {
    match std::fs::read(path) {
        Ok(bytes) if bytes.len() == SECRETS_KEY_BYTES => {
            let mut key = [0u8; SECRETS_KEY_BYTES];
            key.copy_from_slice(&bytes);
            Ok(key)
        }
        Ok(_) => Err(BridgeError::NotImpl(
            "密钥文件长度非法（应为 32 字节），拒绝使用".into(),
        )),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound && create => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| BridgeError::NotImpl(format!("创建密钥目录失败：{e}")))?;
                // unix：keys/ 目录 0700（密文目录不收紧到 0700，仅文件 0600）。
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt as _;
                    let _ = std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
                }
            }
            let mut key = [0u8; SECRETS_KEY_BYTES];
            rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut key);
            crate::write_private(path, &key).map_err(|e| {
                BridgeError::NotImpl(format!("无法安全持久化密钥（密钥文件写入失败）：{e}"))
            })?;
            // Windows：icacls 收紧 DACL 到当前用户并去掉继承；失败记账，不假装 ACL 生效。
            harden_key_file(path, core);
            Ok(key)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(BridgeError::NotImpl(
            "密钥文件缺失，已有密文无法解密；不会覆盖或重置".into(),
        )),
        Err(e) => Err(BridgeError::NotImpl(format!("读取密钥文件失败：{e}"))),
    }
}

/// 密钥文件权限加固：Windows 用 icacls 去掉继承并只授予当前用户完全控制；
/// 其它平台在创建分支已用 0600 文件 + 0700 目录，这里无需动作。
fn harden_key_file(path: &std::path::Path, core: Option<&CoreState>) {
    #[cfg(target_os = "windows")]
    {
        match apply_windows_key_acl(path) {
            Ok(()) => {
                if let Some(c) = core {
                    c.record_secrets_acl(SecretsAclStatus { ok: true, error: String::new() });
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
fn apply_windows_key_acl(path: &std::path::Path) -> Result<(), String> {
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
fn secrets_encrypt_map(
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
        .encrypt(Nonce::from_slice(&nonce), Payload { msg: &plain, aad: SECRETS_AAD })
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
fn secrets_decrypt_map(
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
        .decrypt(Nonce::from_slice(&nonce), Payload { msg: &ct, aad: SECRETS_AAD })
        .map_err(|_| {
            BridgeError::NotImpl("密文损坏或密钥不匹配；不会覆盖或重置（AEAD 校验失败）".into())
        })?;
    serde_json::from_slice(&plain)
        .map_err(|_| BridgeError::NotImpl("解密后的密钥库不是 JSON 对象；不会覆盖或重置".into()))
}

/// 读本地密钥库：新密文信封走 AEAD；旧明文 map 读出来后**立刻就地加密迁移**。
/// 格式不明 / 解密失败 / 密钥缺失都返回错误，绝不返回空 map 覆盖用户数据。
fn secrets_file_load<R: tauri::Runtime>(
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
fn secrets_file_save_encrypted(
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

fn secrets_file_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
) -> Result<Option<String>, BridgeError> {
    let (Some(data_path), Some(key_path)) =
        (secrets_file_path(app), secrets_key_file_path(app))
    else {
        return Ok(None);
    };
    let map = secrets_file_load(app, &data_path, &key_path)?;
    Ok(map.get(key).and_then(serde_json::Value::as_str).map(str::to_string))
}

fn secrets_file_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
    value: &str,
) -> Result<(), BridgeError> {
    let (Some(data_path), Some(key_path)) =
        (secrets_file_path(app), secrets_key_file_path(app))
    else {
        return Err(BridgeError::NotImpl(
            "系统钥匙串不可用且应用数据目录不可用，无法安全持久化密钥".into(),
        ));
    };
    let core = app.bridge_state::<CoreState>()?;
    let mut map = secrets_file_load(app, &data_path, &key_path)?;
    map.insert(key.to_string(), serde_json::Value::String(value.to_string()));
    let master = secrets_master_key(&key_path, true, Some(&core))?;
    secrets_file_save_encrypted(&data_path, &master, &map)?;
    // 成功写入即确认文件后端可用（首次成功前 status 报 unknown，不乐观报 file）。
    core.record_secrets_backend(SecretsBackend::EncryptedFile);
    Ok(())
}

fn secrets_file_delete<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
) -> Result<bool, BridgeError> {
    let (Some(data_path), Some(key_path)) =
        (secrets_file_path(app), secrets_key_file_path(app))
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

fn platform_file_pick<R: tauri::Runtime>(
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
fn platform_file_allowed_roots<R: tauri::Runtime>(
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
fn platform_file_open<R: tauri::Runtime>(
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
fn platform_file_read_chunk<R: tauri::Runtime>(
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
fn platform_file_close(state: &AppState, handle: u64) -> Result<serde_json::Value, BridgeError> {
    let closed = state.file_handles().close(handle);
    Ok(serde_json::json!({"handle": handle, "closed": closed}))
}

/// 句柄表语义错误 → 桥契约错误码（Permission→FORBIDDEN，禁 NotImpl）。
fn file_handle_err(e: crate::app_state::FileHandleError) -> BridgeError {
    use crate::app_state::FileHandleError;
    match e {
        FileHandleError::Permission(m) => BridgeError::Permission(m),
        FileHandleError::NotFound(m) => BridgeError::NotFound(m),
        FileHandleError::Validation(m) => BridgeError::Validation(m),
        FileHandleError::Io(m) => BridgeError::Io(m),
    }
}

/// 本地文件 IO 错误 → 语义化桥错误：NotFound/Permission/Io，**禁止 NotImpl**。
fn io_err_to_bridge(e: std::io::Error) -> BridgeError {
    match e.kind() {
        std::io::ErrorKind::NotFound => BridgeError::NotFound(format!("文件不存在：{e}")),
        std::io::ErrorKind::PermissionDenied => {
            BridgeError::Permission(format!("没有文件访问权限：{e}"))
        }
        _ => BridgeError::Io(format!("文件 IO 失败：{e}")),
    }
}

/// 按偏移/长度从磁盘读一块并 base64 编码；offset 越界 → VALIDATION。
fn read_chunk_from_disk(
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

fn platform_file_save<R: tauri::Runtime>(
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

fn file_path_to_string(fp: &tauri_plugin_dialog::FilePath) -> String {
    match fp {
        tauri_plugin_dialog::FilePath::Path(p) => p.to_string_lossy().to_string(),
        tauri_plugin_dialog::FilePath::Url(u) => u
            .to_file_path()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| u.to_string()),
    }
}

/// 把 accept 字符串（`.png,.jpg` / `image/png` / `image/*`）解析成对话框扩展名列表。
fn parse_accept_extensions(accept: &str) -> Vec<String> {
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

fn mime_from_path(path: &str) -> String {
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

fn mime_to_ext(mime: &str) -> Option<&'static str> {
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
pub(crate) fn ensure_platform_caps<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    core: &CoreState,
) {
    if core.caps_probed.swap(true, Ordering::SeqCst) {
        return;
    }
    // 同步项先写一份（keyring 字段先 false，后台探测完成后回填）。
    core.set_platform_caps(probe_platform_caps_sync(app));
    spawn_keyring_probe(app.clone());
}

/// 同步探测非 keyring 能力（通知/自启/快捷键/对话框/剪贴板/托盘）。
fn probe_platform_caps_sync<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> PlatformCaps {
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
    let file_picker = app
        .try_state::<tauri_plugin_dialog::Dialog<R>>()
        .is_some();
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
fn spawn_keyring_probe<R: tauri::Runtime>(app: tauri::AppHandle<R>) {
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
fn probe_keyring_os_backed() -> bool {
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
    let readable = entry.get_password().is_ok();
    // 清理探针键；删除失败不影响探测结论（键名固定且非用户数据）。
    let _ = entry.delete_credential();
    readable
}

/// Linux 会话总线预检：既无 DBUS_SESSION_BUS_ADDRESS 也无系统总线套接字时，
/// Secret Service 基本不可用，直接跳过 keyring 探测，避免 D-Bus 连接卡死启动。
#[cfg(target_os = "linux")]
fn keyring_dbus_precheck() -> bool {
    std::env::var("DBUS_SESSION_BUS_ADDRESS").is_ok()
        || std::path::Path::new("/run/dbus/system_bus_socket").exists()
}

#[cfg(not(target_os = "linux"))]
fn keyring_dbus_precheck() -> bool {
    true
}

/// 托盘后端探针：把 build+drop 派到主线程执行并带 2s 超时，成功才报 true。
/// tauri 2.13 `TrayIconBuilder::build` 内部 `build_inner` 调 `icon.register`，
/// 底层 tray-icon 在 Linux 有主线程亲和性；在 IPC/探测线程直接 build 不保证合法。
fn probe_tray_icon<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let app2 = app.clone();
    if app.run_on_main_thread(move || {
        let ok = build_tray_probe(&app2);
        let _ = tx.send(ok);
    }).is_err() {
        return false;
    }
    match rx.recv_timeout(std::time::Duration::from_secs(2)) {
        Ok(ok) => ok,
        Err(_) => false,
    }
}

/// 在主线程上真正 build 一个临时托盘图标并立即 drop（TrayIcon 引用计数，drop 即移除）。
fn build_tray_probe<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    let mut builder = tauri::tray::TrayIconBuilder::with_id("wxlike-cap-probe");
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    match builder.build(app) {
        Ok(tray) => {
            drop(tray);
            true
        }
        Err(_) => false,
    }
}
