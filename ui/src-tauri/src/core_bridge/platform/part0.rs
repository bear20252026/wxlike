use super::super::*;
use tauri_plugin_autostart::ManagerExt as AutostartExt;
use tauri_plugin_clipboard_manager::ClipboardExt as _;
use tauri_plugin_global_shortcut::GlobalShortcutExt as _;
use tauri_plugin_notification::NotificationExt as _;

pub(crate) const PLATFORM_SECRET_SERVICE: &str = "wxlike-desktop";
pub(crate) const PLATFORM_BLOB_MAX: usize = 8 * 1024 * 1024;

// ---- 开机自启的系统机制（tauri-plugin-autostart → auto-launch crate）----
// 插件真实写入：macOS `~/Library/LaunchAgents/com.wxlike.desktop.plist`；
// Windows `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`；
// Linux `~/.config/autostart/*.desktop`。下面的纯函数把"实际管理的工件路径/键"
// 暴露给 UI 与单测；测试用可注入 home，绝不真改用户系统。
pub(crate) fn autostart_home_dir() -> Option<std::path::PathBuf> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .map(std::path::PathBuf::from)
}

/// macOS LaunchAgent plist 路径（与 auto-launch 的 macos 实现同文件名）。
#[allow(dead_code)] // 非 macOS 构建下仅用于单测/文档对账
pub(crate) fn autostart_launch_agent_path(home: &std::path::Path) -> std::path::PathBuf {
    home.join("Library/LaunchAgents/com.wxlike.desktop.plist")
}

/// Windows 当前用户 Run 注册表键（与 auto-launch 的 windows 实现同键）。
#[allow(dead_code)] // 非 Windows 构建下仅用于单测/文档对账
pub(crate) fn autostart_windows_run_key() -> &'static str {
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run"
}

pub(crate) fn autostart_mechanism_info() -> (&'static str, String) {
    #[cfg(target_os = "macos")]
    {
        let artifact = autostart_home_dir()
            .map(|h| {
                autostart_launch_agent_path(&h)
                    .to_string_lossy()
                    .into_owned()
            })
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
pub(crate) const SECRETS_DATA_FILE: &str = "secrets-file.json";
/// 独立主密钥文件（32 字节原始随机密钥，write_private 0600，与数据文件分开）。
pub(crate) const SECRETS_KEY_FILE: &str = "secrets-file.key";
pub(crate) const SECRETS_AEAD_ALG: &str = "ChaCha20Poly1305";
pub(crate) const SECRETS_KEY_BYTES: usize = 32;
pub(crate) const SECRETS_NONCE_BYTES: usize = 12;
/// AEAD 附加认证数据：绑定用途/版本，防止密文被挪用到别的上下文。
pub(crate) const SECRETS_AAD: &[u8] = b"wxlike-desktop-secrets-v1";

pub(crate) fn platform_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<serde_json::Value, BridgeError> {
    if let Some(out) = platform_group_0_router(app, state, req)? {
        return Ok(out);
    }
    if let Some(out) = platform_group_1_router(app, state, req)? {
        return Ok(out);
    }
    if let Some(out) = platform_group_2_router(app, state, req)? {
        return Ok(out);
    }
    if let Some(out) = platform_group_3_router(app, state, req)? {
        return Ok(out);
    }
    let other = req.action_id.as_str();
    Err(BridgeError::NotImpl(format!(
        "platform 域未实现 action：{other}"
    )))
}

fn platform_group_0_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    req: &CoreRequest,
) -> Result<Option<Value>, BridgeError> {
    let outcome: Result<Value, BridgeError> = match req.action_id.as_str() {
        // ---- 窗口控制（core API，无插件）----
        "platform.window.minimize" => {
            let win = platform_main_window(app)?;
            win.minimize().map_err(platform_window_err)?;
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
        _ => return Ok(None),
    };
    Ok(Some(outcome?))
}

fn platform_group_1_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    req: &CoreRequest,
) -> Result<Option<Value>, BridgeError> {
    let outcome: Result<Value, BridgeError> = match req.action_id.as_str() {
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
        _ => return Ok(None),
    };
    Ok(Some(outcome?))
}

fn platform_group_2_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    req: &CoreRequest,
) -> Result<Option<Value>, BridgeError> {
    let outcome: Result<Value, BridgeError> = match req.action_id.as_str() {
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
                    BridgeError::Validation(
                        "缺少 handle（u64）：请先调用 platform.file.open".into(),
                    )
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
        _ => return Ok(None),
    };
    Ok(Some(outcome?))
}

fn platform_group_3_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    req: &CoreRequest,
) -> Result<Option<Value>, BridgeError> {
    let outcome: Result<Value, BridgeError> = match req.action_id.as_str() {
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
        _ => return Ok(None),
    };
    Ok(Some(outcome?))
}

// ============================ 窗口 ============================

pub(crate) fn platform_main_window<R: tauri::Runtime>(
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

pub(crate) fn platform_window_err(e: tauri::Error) -> BridgeError {
    BridgeError::NotImpl(format!("窗口控制失败（当前平台/运行时可能不支持）：{e}"))
}

pub(crate) fn platform_plugin_err<E: std::fmt::Display>(what: &str, e: E) -> BridgeError {
    BridgeError::NotImpl(format!("{what}失败（插件未初始化或当前平台不支持）：{e}"))
}

pub(crate) fn notif_permission_str(state: tauri::plugin::PermissionState) -> &'static str {
    match state {
        tauri::plugin::PermissionState::Granted => "granted",
        tauri::plugin::PermissionState::Denied => "denied",
        tauri::plugin::PermissionState::Prompt => "prompt",
        tauri::plugin::PermissionState::PromptWithRationale => "prompt_with_rationale",
    }
}

// ============================ 托盘 ============================

pub(crate) fn platform_tray_set_badge<R: tauri::Runtime>(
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
    let title = if count <= 0 {
        None
    } else {
        Some(count.to_string())
    };
    tray.set_title(title).map_err(|e| {
        BridgeError::NotImpl(format!(
            "当前平台托盘不支持角标计数（tauri 2 核心托盘 set_title 失败）：{e}"
        ))
    })?;
    Ok(serde_json::json!({"count": count}))
}

// ============================ 钥匙串 ============================

pub(crate) fn platform_secret_get<R: tauri::Runtime>(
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

pub(crate) fn platform_secret_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
    value: &str,
) -> Result<serde_json::Value, BridgeError> {
    let core = app.bridge_state::<CoreState>()?;
    if let Ok(entry) = keyring::Entry::new(PLATFORM_SECRET_SERVICE, key) {
        match entry.set_password(value) {
            Ok(()) => {
                // 回读校验必须用**新的 Entry**：Linux 上未启用原生 keyring feature 时
                // keyring 回退到进程内 mock，同一个 Entry 能读回但跨 Entry/重启即丢失。
                // 仅当全新 Entry 能读回同一值时才认定钥匙串真正持久化，否则降级加密文件。
                let durable = keyring::Entry::new(PLATFORM_SECRET_SERVICE, key)
                    .and_then(|fresh| fresh.get_password())
                    .is_ok_and(|stored| stored == value);
                if durable {
                    core.record_secrets_backend(SecretsBackend::OsKeychain);
                    // keyring 已持久化新值；同步移除回退加密文件里的同名旧值，
                    // 防止历史降级写入的旧 token 在 keyring 不可用/被删时从文件复活
                    // （issue #653 问题3）。文件删除失败必须上抛，不得静默保留旧密文；
                    // keyring 新值已写成功，重试本操作幂等。
                    secrets_file_delete(app, key)?;
                    return Ok(serde_json::json!({"stored": true, "storage": "os_keychain"}));
                }
                eprintln!(
                    "[platform.secrets] keyring 写入不可持久回读，降级 AEAD 加密文件存储 key={}",
                    redact_log_value(key)
                );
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

pub(crate) fn platform_secret_delete<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
) -> Result<serde_json::Value, BridgeError> {
    let core = app.bridge_state::<CoreState>()?;
    let mut os_deleted = false;
    let mut keyring_deleted = false;
    if let Ok(entry) = keyring::Entry::new(PLATFORM_SECRET_SERVICE, key) {
        match entry.delete_credential() {
            Ok(()) => {
                keyring_deleted = true;
                core.record_secrets_backend(SecretsBackend::OsKeychain);
                // 不能在此提前 return：keyring 与回退 secrets-file.json 可能各存一份，
                // 必须继续清文件，否则登出后旧 token 从加密文件复活（issue #653 问题3）。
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
    // 无论 keyring 成功 / 不存在 / 失败，都同步清回退加密文件；
    // 文件删除错误必须上抛，不能用 Ok(false) 静默保留旧密文。
    let file_deleted = secrets_file_delete(app, key)?;
    Ok(serde_json::json!({
        "deleted": keyring_deleted || os_deleted || file_deleted
    }))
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

pub(crate) fn secrets_data_dir<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Option<std::path::PathBuf> {
    if let Ok(dir) = std::env::var("WXLIKE_DATA_DIR") {
        if !dir.trim().is_empty() {
            return Some(std::path::PathBuf::from(dir));
        }
    }
    app.path().app_data_dir().ok()
}

pub(crate) fn secrets_file_path<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Option<std::path::PathBuf> {
    secrets_data_dir(app).map(|dir| dir.join(SECRETS_DATA_FILE))
}

/// 主密钥文件放在**独立子目录** `<app_config_dir>/keys/secrets-file.key`（目录 0700），
/// 密文 `secrets-file.json` 留在数据目录；两处都走 write_private（unix 0600）。
/// 同根不同目录 + 权限隔离：密钥与密文分离，避免同目录被整体打包带走。
pub(crate) fn secrets_key_file_path<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Option<std::path::PathBuf> {
    secrets_data_dir(app).map(|dir| dir.join("keys").join(SECRETS_KEY_FILE))
}

/// 取（或首次创建）32 字节 AEAD 主密钥；密钥文件必须恰好 32 字节。
/// `create=false` 时缺失即报错（解密路径不允许临时造密钥）。
/// 新建密钥后做目录/ACL 加固，结果记账进 CoreState（Windows ACL 失败不假装生效）。
pub(crate) fn secrets_master_key(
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
                    let _ =
                        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700));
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

#[cfg(test)]
mod issue653_fallback_credential_cleanup {
    //! issue #653 问题3：keyring 成功/删除时必须同步清理回退 secrets-file.json，
    //! 防登出后旧 token 从加密文件复活。测试用 WXLIKE_DATA_DIR 隔离到临时目录，
    //! 不写用户真实 AppData；进程级 env 用全局锁串行化。
    use super::*;
    use std::sync::Mutex;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct EnvDirGuard {
        dir: std::path::PathBuf,
    }

    impl EnvDirGuard {
        fn new(tag: &str) -> (Self, std::sync::MutexGuard<'static, ()>) {
            let lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let mut dir = std::env::temp_dir();
            dir.push(format!(
                "wxlike-653-fallback-{}-{}-{}",
                tag,
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
            std::fs::create_dir_all(&dir).expect("create temp data dir");
            std::env::set_var("WXLIKE_DATA_DIR", &dir);
            (Self { dir }, lock)
        }
    }

    impl Drop for EnvDirGuard {
        fn drop(&mut self) {
            std::env::remove_var("WXLIKE_DATA_DIR");
            // 测试临时目录清理失败只记录，不影响断言；这里显式处理而非静默丢弃。
            if let Err(e) = std::fs::remove_dir_all(&self.dir) {
                eprintln!("[issue653 test] 清理临时目录失败 {}: {e}", self.dir.display());
            }
        }
    }

    fn mock_app_with_core() -> (
        tauri::App<tauri::test::MockRuntime>,
        tauri::AppHandle<tauri::test::MockRuntime>,
    ) {
        let app = tauri::test::mock_app();
        let handle = app.handle().clone();
        app.manage(CoreState::new());
        (app, handle)
    }

    #[test]
    fn delete_clears_encrypted_fallback_residual() {
        let (guard, _lock) = EnvDirGuard::new("delete");
        let (_app, handle) = mock_app_with_core();

        // 模拟历史降级写入：回退加密文件里有旧 token（落盘必须是密文）。
        secrets_file_set(&handle, "auth_token", "old-fallback-secret-653")
            .expect("seed fallback");
        assert_eq!(
            secrets_file_get(&handle, "auth_token").expect("get"),
            Some("old-fallback-secret-653".to_string())
        );
        let data_path = guard.dir.join(SECRETS_DATA_FILE);
        let seeded = std::fs::read(&data_path).expect("read seeded file");
        assert!(
            !String::from_utf8_lossy(&seeded).contains("old-fallback-secret-653"),
            "回退文件落盘必须加密，不得含明文"
        );

        // 走生产删除入口（无 keyring 后端的测试环境会落到文件清理；
        // keyring 成功分支在生产代码中同样无条件调用 secrets_file_delete）。
        let out = platform_secret_delete(&handle, "auth_token").expect("delete");
        assert_eq!(out["deleted"], true);

        // 解密读取为 None，且文件字节不含旧明文。
        assert_eq!(
            secrets_file_get(&handle, "auth_token").expect("get after delete"),
            None
        );
        let after = std::fs::read(&data_path).expect("read after delete");
        assert!(
            !String::from_utf8_lossy(&after).contains("old-fallback-secret-653"),
            "删除后回退文件不得残留旧 token 明文"
        );

        // 重复删除幂等且不报错（keyring NoEntry 也视为已删）；文件层仍为 None。
        platform_secret_delete(&handle, "auth_token").expect("idempotent delete");
        assert_eq!(
            secrets_file_get(&handle, "auth_token").expect("get after second delete"),
            None
        );
    }

    #[test]
    fn set_then_delete_removes_fallback_value() {
        let (guard, _lock) = EnvDirGuard::new("set");
        let (_app, handle) = mock_app_with_core();

        secrets_file_set(&handle, "refresh_token", "old-refresh-653").expect("seed");
        let data_path = guard.dir.join(SECRETS_DATA_FILE);

        // 新值写入：headless 无持久 keyring 时走加密文件后端；若测试环境 keyring
        // 原生可达且回读持久，则走 os_keychain 并删除回退文件。两种结局都必须安全。
        let out = platform_secret_set(&handle, "refresh_token", "new-refresh-653")
            .expect("set");
        assert_eq!(out["stored"], true);

        // 安全不变量（与 keyring 后端无关）：回退文件若仍存在，字节里绝不能残留旧明文，
        // 且文件层必须加密（无新值明文）；文件后端还应能回读新值。
        if data_path.exists() {
            let bytes = std::fs::read(&data_path).expect("read fallback file");
            let text = String::from_utf8_lossy(&bytes);
            assert!(!text.contains("old-refresh-653"), "set 后旧值不得残留在回退文件");
            assert!(!text.contains("new-refresh-653"), "文件层必须加密，不得明文落盘");
            assert_eq!(
                secrets_file_get(&handle, "refresh_token").expect("get after set"),
                Some("new-refresh-653".to_string()),
                "文件后端应回读新值"
            );
        } else {
            assert_eq!(
                secrets_file_get(&handle, "refresh_token").expect("get after set"),
                None,
                "keyring 持久化分支应已删除回退文件"
            );
        }

        // 删除后无论哪个后端，回退文件中的键都必须消失。
        let del = platform_secret_delete(&handle, "refresh_token").expect("delete");
        assert_eq!(del["deleted"], true);
        assert_eq!(
            secrets_file_get(&handle, "refresh_token").expect("get after delete"),
            None
        );
    }
}
