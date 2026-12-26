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

// 密钥后端机制（OS keyring 优先 + AEAD secrets-file.json + Windows icacls + 启动探针）
// 已在 #685 迁入 wxlike_client_native::secrets；本文件只保留 Tauri 命令薄委托与
// CoreState 状态/ACL 记账，不再保留第二份实现或漂移逻辑。

pub(crate) fn platform_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<serde_json::Value, BridgeError> {
    if let Some(out) = platform_window_mac_router(app, core, req)? {
        return Ok(out);
    }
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

/// 窗口控制与 macOS 宿主动作：原 `win_control`/`win_state`/`mac_*` raw IPC 的
/// 唯一 core_dispatch 入口。`platform.window.control` 内部再做锁定态白名单
/// （只放行锁屏所需的 state/show/resize/center），不在 lock-policy 里一刀切。
fn platform_window_mac_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Option<Value>, BridgeError> {
    let outcome: Result<Value, BridgeError> = match req.action_id.as_str() {
        "platform.window.control" => {
            let action = required_str(&req.params, "action")?;
            let on = req.params.get("on").and_then(Value::as_bool);
            let width = req.params.get("width").and_then(Value::as_f64);
            let height = req.params.get("height").and_then(Value::as_f64);
            window_control(app, core, &action, on, width, height)
        }
        "platform.mac.prefs" => Ok(mac_prefs_value(core)),
        "platform.mac.set_appearance" => {
            let mode = required_str(&req.params, "mode")?;
            platform_mac_set_appearance(app, core, &mode)
        }
        "platform.mac.set_badge" => {
            let count = req
                .params
                .get("count")
                .and_then(Value::as_i64)
                .ok_or_else(|| BridgeError::Validation("缺少 count（整数）".into()))?;
            platform_mac_set_badge(app, core, count)
        }
        "platform.mac.focus_window" => platform_mac_focus_window(app),
        _ => return Ok(None),
    };
    Ok(Some(outcome?))
}

fn mac_prefs_value(core: &CoreState) -> Value {
    let prefs = core
        .mac_prefs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    serde_json::to_value(prefs).unwrap_or_else(|_| serde_json::json!({}))
}

fn platform_mac_set_appearance<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    core: &CoreState,
    mode: &str,
) -> Result<Value, BridgeError> {
    if !matches!(mode, "system" | "light" | "dark") {
        return Err(BridgeError::Validation(format!(
            "invalid appearance mode: {mode}"
        )));
    }
    core.mac_prefs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .appearance = mode.to_string();
    #[cfg(target_os = "macos")]
    if let Ok(win) = platform_main_window(app) {
        let theme = match mode {
            "light" => Some(tauri::Theme::Light),
            "dark" => Some(tauri::Theme::Dark),
            _ => None,
        };
        win.set_theme(theme).map_err(platform_window_err)?;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
    Ok(serde_json::json!({"ok": true}))
}

fn platform_mac_set_badge<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    core: &CoreState,
    count: i64,
) -> Result<Value, BridgeError> {
    let count = count.max(0);
    core.mac_prefs
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .unread = count;
    #[cfg(target_os = "macos")]
    if let Ok(win) = platform_main_window(app) {
        let badge = if count > 0 { Some(count) } else { None };
        win.set_badge_count(badge).map_err(platform_window_err)?;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
    Ok(serde_json::json!({"ok": true}))
}

fn platform_mac_focus_window<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<Value, BridgeError> {
    if let Ok(win) = platform_main_window(app) {
        let _ = win.show();
        let _ = win.set_focus();
    }
    Ok(serde_json::json!({"ok": true}))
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
    let secrets = build_os_secrets(app);
    let read = secrets.read(key).map_err(secret_err_to_bridge)?;
    if let Some(vault) = secrets.vault() {
        record_vault_acl(&core, vault);
    }
    use wxlike_client_native::secrets::SecretRead;
    match read {
        SecretRead::OsFound(value) => {
            core.record_secrets_backend(SecretsBackend::OsKeychain);
            Ok(serde_json::json!({
                "value": String::from_utf8_lossy(&value).into_owned(),
                "storage": "os_keychain"
            }))
        }
        SecretRead::FileFound(value) => {
            core.record_secrets_backend(SecretsBackend::EncryptedFile);
            Ok(serde_json::json!({
                "value": String::from_utf8_lossy(&value).into_owned(),
                "storage": "file"
            }))
        }
        SecretRead::OsMissing => {
            // keyring 后端可达但无此键：如实报 os_keychain。
            core.record_secrets_backend(SecretsBackend::OsKeychain);
            Ok(serde_json::json!({"value": serde_json::Value::Null, "storage": "os_keychain"}))
        }
        SecretRead::Unavailable => {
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
}

pub(crate) fn platform_secret_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
    value: &str,
) -> Result<serde_json::Value, BridgeError> {
    let core = app.bridge_state::<CoreState>()?;
    let secrets = build_os_secrets(app);
    // keyring 持久化成功时 native 侧已同步清理回退文件（失败上抛）；否则降级 AEAD 文件。
    let backend = secrets.write(key, value).map_err(secret_err_to_bridge)?;
    if let Some(vault) = secrets.vault() {
        record_vault_acl(&core, vault);
    }
    match backend {
        SecretsBackend::OsKeychain => {
            core.record_secrets_backend(SecretsBackend::OsKeychain);
            Ok(serde_json::json!({"stored": true, "storage": "os_keychain"}))
        }
        SecretsBackend::EncryptedFile => {
            core.record_secrets_backend(SecretsBackend::EncryptedFile);
            Ok(serde_json::json!({"stored": true, "storage": "file"}))
        }
        other => Err(BridgeError::NotImpl(format!(
            "密钥写入返回未知后端：{}",
            other.as_str()
        ))),
    }
}

pub(crate) fn platform_secret_delete<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    key: &str,
) -> Result<serde_json::Value, BridgeError> {
    let core = app.bridge_state::<CoreState>()?;
    let secrets = build_os_secrets(app);
    // native 侧无论 keyring 成功/NoEntry/失败都会继续清回退文件，文件错误上抛。
    let outcome = secrets.erase(key).map_err(secret_err_to_bridge)?;
    // ACL 记账独立于 keyring 成败：文件主密钥 ACL 结果在操作后取走。
    if let Some(vault) = secrets.vault() {
        record_vault_acl(&core, vault);
    }
    if outcome.keyring_deleted {
        core.record_secrets_backend(SecretsBackend::OsKeychain);
    }
    delete_receipt_or_error(&outcome)
}

/// 删除回执：keyring **明确失败**（非 NoEntry、未成功删除）时不得报完全成功。
///
/// 回退加密文件此时已被 native 清理，但 OS 钥匙串可能仍残留旧凭据；若只回
/// `deleted:true` 会造成"已删除"的假成功。这里返回 `DEPENDENCY_UNAVAILABLE`
/// 可重试错误（原因已在 native 侧脱敏，不含 secret value），让调用方重试删除。
/// keyring 成功或 NoEntry（本来就不存在）都视为删除完成。
fn delete_receipt_or_error(
    outcome: &wxlike_client_native::secrets::EraseOutcome,
) -> Result<serde_json::Value, BridgeError> {
    if let Some(reason) = outcome.keyring_error.as_deref() {
        return Err(BridgeError::Dependency(format!(
            "系统钥匙串删除失败，回退加密文件已清理；为避免钥匙串残留旧凭据请重试删除（keyring：{reason}）"
        )));
    }
    Ok(serde_json::json!({"deleted": outcome.existed}))
}

/// 密钥存储后端四态（`data.storage` 与 `secrets.status` 共用同一口径）。
/// 实现已迁入 client-native，这里经 glob 再导出，保持 `platform::SecretsBackend`
/// 与 `core_bridge::SecretsBackend` 既有路径不变。
pub(crate) use wxlike_client_native::secrets::SecretsBackend;

/// 把 client-native 密钥错误映射为桥错误（错误文案已在 native 侧结构化/脱敏）。
fn secret_err_to_bridge(err: wxlike_client_native::secrets::SecretError) -> BridgeError {
    BridgeError::NotImpl(err.to_string())
}

/// 构造统一密钥后端：数据目录解析与 Tauri 句柄仍在 ui 侧，机制全在 client-native。
fn build_os_secrets<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> wxlike_client_native::secrets::OsSecrets {
    let data_dir = secrets_data_dir(app);
    wxlike_client_native::secrets::OsSecrets::new(PLATFORM_SECRET_SERVICE, data_dir.as_deref())
}

/// 取走文件后端最近一次主密钥创建的 ACL 结果并记账（Windows 失败告警不假装生效）。
fn record_vault_acl(core: &CoreState, vault: &wxlike_client_native::secrets::SecretVault) {
    match vault.take_last_acl() {
        Some(wxlike_client_native::secrets::KeyAclResult::Applied) => {
            core.record_secrets_acl(SecretsAclStatus {
                ok: true,
                error: String::new(),
            });
        }
        Some(wxlike_client_native::secrets::KeyAclResult::Failed(error)) => {
            eprintln!("[secrets] Windows 密钥文件 ACL 收紧失败（不假装生效）：{error}");
            core.record_secrets_acl(SecretsAclStatus { ok: false, error });
        }
        Some(wxlike_client_native::secrets::KeyAclResult::NotApplicable) | None => {}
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

#[cfg(test)]
mod issue653_fallback_credential_cleanup {
    //! issue #653 问题3：keyring 成功/删除时必须同步清理回退 secrets-file.json，
    //! 防登出后旧 token 从加密文件复活。测试用 WXLIKE_DATA_DIR 隔离到临时目录，
    //! 不写用户真实 AppData；进程级 env 用全局锁串行化。
    //!
    //! 机制实现已迁入 `wxlike_client_native::secrets`（含确定性 mock 单测），
    //! 这里保留 ui 薄委托入口（`platform_secret_*` + CoreState 记账）的集成覆盖。
    use super::*;
    use std::sync::Mutex;
    use wxlike_client_native::secrets::{SecretVault, SECRETS_DATA_FILE, SECRETS_KEY_FILE};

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
                eprintln!(
                    "[issue653 test] 清理临时目录失败 {}: {e}",
                    self.dir.display()
                );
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

    /// 测试侧直接操作 native 加密文件后端播种/断言（与 ui 入口共享同一批文件）。
    fn test_vault(dir: &std::path::Path) -> SecretVault {
        SecretVault::new(
            dir.join(SECRETS_DATA_FILE),
            dir.join("keys").join(SECRETS_KEY_FILE),
        )
    }

    #[test]
    fn delete_clears_encrypted_fallback_residual() {
        let (guard, _lock) = EnvDirGuard::new("delete");
        let (_app, handle) = mock_app_with_core();
        let vault = test_vault(&guard.dir);

        // 模拟历史降级写入：回退加密文件里有旧 token（落盘必须是密文）。
        vault
            .set("auth_token", "old-fallback-secret-653")
            .expect("seed fallback");
        assert_eq!(
            vault.get("auth_token").expect("get"),
            Some("old-fallback-secret-653".to_string())
        );
        let data_path = guard.dir.join(SECRETS_DATA_FILE);
        let seeded = std::fs::read(&data_path).expect("read seeded file");
        assert!(
            !String::from_utf8_lossy(&seeded).contains("old-fallback-secret-653"),
            "回退文件落盘必须加密，不得含明文"
        );

        // 走生产删除入口。native 编排无论 keyring 成功/NoEntry/失败都会先清回退文件；
        // keyring 明确失败时命令返回可重试 Dependency 错误（不得假成功），但文件残留
        // 仍必须已清。headless 测试环境的 keyring 结局（NoEntry/Failed）不固定，故这里
        // 同时接受 Ok 回执与 keyring 失败 Err，核心断言是文件层无残留。
        let first = platform_secret_delete(&handle, "auth_token");
        match &first {
            Ok(out) => assert_eq!(out["deleted"], true),
            Err(err) => assert!(
                matches!(err, BridgeError::Dependency(_)),
                "keyring 失败应报 Dependency：{err:?}"
            ),
        }

        // 解密读取为 None，且文件字节不含旧明文。
        assert_eq!(vault.get("auth_token").expect("get after delete"), None);
        let after = std::fs::read(&data_path).expect("read after delete");
        assert!(
            !String::from_utf8_lossy(&after).contains("old-fallback-secret-653"),
            "删除后回退文件不得残留旧 token 明文"
        );

        // 重复删除幂等：文件层仍为 None；命令要么 Ok 回执，要么 keyring 失败 Err，均不得 panic。
        let second = platform_secret_delete(&handle, "auth_token");
        match second {
            Ok(out) => assert_eq!(out["deleted"], true),
            Err(_) => {}
        }
        assert_eq!(
            vault.get("auth_token").expect("get after second delete"),
            None
        );
    }

    #[test]
    fn set_then_delete_removes_fallback_value() {
        let (guard, _lock) = EnvDirGuard::new("set");
        let (_app, handle) = mock_app_with_core();
        let vault = test_vault(&guard.dir);

        vault.set("refresh_token", "old-refresh-653").expect("seed");
        let data_path = guard.dir.join(SECRETS_DATA_FILE);

        // 新值写入：headless 无持久 keyring 时走加密文件后端；若测试环境 keyring
        // 原生可达且回读持久，则走 os_keychain 并删除回退文件。两种结局都必须安全。
        let out = platform_secret_set(&handle, "refresh_token", "new-refresh-653").expect("set");
        assert_eq!(out["stored"], true);

        // 生产读入口应能读回新值（与具体后端无关）。
        let got = platform_secret_get(&handle, "refresh_token").expect("get after set");
        assert_eq!(got["value"], "new-refresh-653");

        // 安全不变量：回退文件若仍存在，字节里绝不能残留旧/新明文（文件层必须加密）。
        if data_path.exists() {
            let bytes = std::fs::read(&data_path).expect("read fallback file");
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                !text.contains("old-refresh-653"),
                "set 后旧值不得残留在回退文件"
            );
            assert!(
                !text.contains("new-refresh-653"),
                "文件层必须加密，不得明文落盘"
            );
        }

        // 删除后无论哪个后端，生产读入口都应为 null（keyring 与文件都已清）。
        // keyring 明确失败时命令返回 Dependency Err（文件已清），同样不得假成功。
        let del = platform_secret_delete(&handle, "refresh_token");
        match &del {
            Ok(out) => assert_eq!(out["deleted"], true),
            Err(err) => assert!(
                matches!(err, BridgeError::Dependency(_)),
                "keyring 失败应报 Dependency：{err:?}"
            ),
        }
        let after = platform_secret_get(&handle, "refresh_token").expect("get after delete");
        assert!(after["value"].is_null(), "删除后读取应为 null：{after}");
    }
}

#[cfg(test)]
mod delete_receipt_tests {
    //! 纯函数回执判定：keyring 明确失败不得被 `existed` 掩盖成假成功。
    use super::*;
    use wxlike_client_native::secrets::EraseOutcome;

    fn outcome(
        existed: bool,
        keyring_deleted: bool,
        keyring_no_entry: bool,
        file_deleted: bool,
        keyring_error: Option<String>,
    ) -> EraseOutcome {
        EraseOutcome {
            existed,
            keyring_deleted,
            keyring_no_entry,
            file_deleted,
            keyring_error,
        }
    }

    #[test]
    fn keyring_failure_is_not_reported_as_full_success() {
        // 窗口：keyring 删除失败 + 回退文件删除成功。必须返回 Err 而非 deleted:true。
        let out = outcome(
            true,
            false,
            false,
            true,
            Some("keychain locked".to_string()),
        );
        let err = delete_receipt_or_error(&out).expect_err("keyring 失败必须可观测");
        assert!(matches!(err, BridgeError::Dependency(_)), "{err:?}");
        let msg = err.message();
        assert!(msg.contains("钥匙串"), "错误应说明 keyring 残留风险：{msg}");
        assert!(msg.contains("keychain locked"), "应带脱敏原因：{msg}");
        // 错误文案不得携带 secret value（这里用一个模拟 secret 断言未被拼接）。
        assert!(!msg.contains("super-secret-value"));
    }

    #[test]
    fn keyring_deleted_or_no_entry_reports_deleted_receipt() {
        let deleted = outcome(true, true, false, true, None);
        let value = delete_receipt_or_error(&deleted).expect("keyring 删除成功应回执");
        assert_eq!(value["deleted"], true);

        let no_entry = outcome(true, false, true, true, None);
        let value = delete_receipt_or_error(&no_entry).expect("NoEntry 视为已删");
        assert_eq!(value["deleted"], true);

        // 两端都不存在（existed=false）也正常回执 false，不报错。
        let empty = outcome(false, false, true, false, None);
        let value = delete_receipt_or_error(&empty).expect("空删除应回执");
        assert_eq!(value["deleted"], false);
    }
}
