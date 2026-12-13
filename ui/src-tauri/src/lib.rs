//! wxlike UI backend (WP-11): Tauri commands bridging the webview to the
//! wxlike server.
//!
//! Architecture rule (task book §0.1.1): all business logic lives in Rust.
//! The frontend only renders and calls `invoke(...)` — it never opens an
//! HTTP connection or a QUIC socket itself. Every server interaction is a
//! command in this crate:
//!
//! * platform data plane (accounts, friends, groups, wallet, media) over
//!   HTTP ([`http`]);
//! * message transport over the QUIC hub ([`wxlike_net::Client`]), with
//!   WP-12 TOFU certificate pinning — first connect pins the hub cert
//!   fingerprint under the app data dir, a changed cert is refused.
//!
//! Command handlers are thin wrappers; the real logic lives in inherent
//! methods on [`AppState`], which the integration tests drive against a
//! **real** in-process server (platform + hub) — mocks are not allowed at
//! this boundary.

// the MSVC linker prints localized progress lines on non-English Windows;
// rustc surfaces that as a lint which is pure noise here
#![allow(linker_messages)]

use std::io::{Read as _, Write as _};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use tauri::Manager as _;
use wxlike_core::custom_kind;
use wxlike_core::e2ee::{Crypto, DEVICE_KEY_BYTES};
use wxlike_core::{Envelope, MsgBody, MsgId};
use wxlike_net::Client;

pub mod callrtc;

pub use wxlike_client::{direct_conv_id, Http};

/// 把 `host:port` / `host` 拆开。IPv6 的 `[::1]:80` 也认。
// ── G00-02 纯移动拆分（feat/FP-G00-02）：内容原样搬出，签名零改动 ──
// 本文件保留组合根（run）与测试；其余内容经 pub(crate) 再导出，
// 子模块与测试的 `use super::*` 一次引入，外部路径（crate::AppState 等）不变。
mod app_state;
pub mod commands;
pub mod core_bridge;
pub mod realtime;
mod render;
mod store;
pub mod translate_local;
mod util;
pub mod win;
mod win_size;
// macOS 平台层（原生菜单 / mac_* 命令 / 生命周期）；Windows 构建整体 cfg 掉。
#[cfg(target_os = "macos")]
pub mod mac;

pub use app_state::AppState;
pub use core_bridge::CoreState;

/// 读本地库 kv（e2e/运维用：直接证明某键已持久化，不经 AppState）。
pub fn local_kv(path: &std::path::Path, key: &str) -> Option<String> {
    let store = store::LocalStore::open(path).ok()?;
    store.kv_get(key)
}
pub(crate) use render::*;
pub(crate) use store::*;
pub(crate) use util::*;

/// Q-26：Tauri 托管状态的**唯一注册点**（组合根）。
///
/// 读取侧统一走 [`core_bridge::bridge_state`]（缺失回 `NOT_READY`，不 panic）；
/// 这里每个类型恰好注册一次。命令面/桥层禁止再 `.manage` 兜底——那会把装配遗漏
/// 伪装成"已就绪"，属 admin bypass。Tauri 的 `manage` 一次只接收一个状态，故
/// 三个不同类型各占一行，集中在本函数内。
fn register_managed_states(app: &tauri::App, state: AppState) {
    app.manage(core_bridge::CoreState::new());
    app.manage(callrtc::CallEngine::default());
    app.manage(state);
    // 客户端直连混元翻译（第二轮）：进程内 Rust 客户端，默认 local_direct。
    app.manage(translate_local::TranslationState::new());
}

/// Runs the app. Kept in the library so `main.rs` stays a two-liner and the
/// command registry is testable next to the code it calls.
pub fn run() -> Result<(), tauri::Error> {
    // platform 域的原生能力插件：全部是 Rust 侧直接调用（core_dispatch 内
    // `app.notification()` 等），不经过 IPC，因此不需要改 capabilities JSON。
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--wxlike-autostart"]),
        ))
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        // Q-26：CoreState/CallEngine/AppState 统一在 build 之后由
        // [`register_managed_states`] 注册（组合根唯一注册点）；读取侧只走
        // `BridgeStateExt::bridge_state`（`app.bridge_state::<T>()`），缺失回
        // NOT_READY，不做惰性 manage 兜底。
        .invoke_handler(handlers())
        .setup(|app| {
            // 主窗在 tauri.conf.json 中声明为 create:false，这里用 from_config
            // 显式创建，以便在窗口创建时注入平台标记 init script
            // （window.__WXLIKE_PLATFORM，前端 platform.ts 优先读取）。
            let window_cfg = app
                .config()
                .app
                .windows
                .first()
                .cloned()
                .ok_or("missing main window config in tauri.conf.json")?;
            let builder = tauri::WebviewWindowBuilder::from_config(app.handle(), &window_cfg)?;
            builder
                .initialization_script(platform_init_script())
                // 与 tauri.conf.json 的 visible:false 双保险：窗口先隐藏创建，
                // 等前端 auth restore 判定后由 win_control resize/show 再显示，
                // 避免启动先闪一个大窗再缩。
                .visible(false)
                .build()?;
            // 启动尺寸/位置恢复改由前端 auth restore 判定后经 win_control "restore"
            // 命令驱动（已登录才恢复上次主窗尺寸；未登录走紧凑档），setup 阶段不再
            // 无条件 restore，避免登录态窗口被恢复成 1180×760。
            #[cfg(target_os = "macos")]
            mac::setup(app)?;
            Ok(())
        })
        .build(tauri::generate_context!())?;

    // 平台能力探测改为首次 core_capabilities 时懒执行（见 platform.inc::ensure_platform_caps）：
    // global-shortcut/dialog/clipboard 的托管状态在各插件 setup 钩子里才 manage，
    // 托盘 build 也需事件循环/主线程；run 前探测会误报 false。keyring 探测在后台线程回填。

    // 控制面基址：本地 SQLite kv `server.base_url` > 环境变量 WXLIKE_SERVER
    // > AppState::DEFAULT_BASE_URL（唯一默认常量，不再在装配处写死）。
    let data_dir = app.path().app_data_dir().ok();
    let (state, _server_source) = AppState::bootstrap(data_dir.as_deref());
    register_managed_states(&app, state);
    // messaging.send 客户端幂等的跨进程/重启持久层（WXLIKE_DATA_DIR 覆盖，与
    // messages.db 同源；失败降级纯内存，不阻断发送）。
    core_bridge::install_send_dedupe_store(&app);

    app.run(|app_handle, event| {
        if let tauri::RunEvent::WindowEvent { label, event, .. } = &event {
            if label == "main" {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    win::save(app_handle);
                    // macOS：关窗只隐藏窗口、不退出进程；Cmd+Q / 菜单 Quit 才 exit。
                    #[cfg(target_os = "macos")]
                    {
                        api.prevent_close();
                        if let Some(win) = app_handle.get_webview_window("main") {
                            let _ = win.hide();
                        }
                    }
                    // Windows：保持默认关闭行为（decorations:false 自绘按钮走 close）。
                    #[cfg(not(target_os = "macos"))]
                    let _ = api;
                }
            }
        }
        // macOS Dock 点击重开（RunEvent::Reopen）：显示并聚焦主窗。
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = &event {
            if let Some(win) = app_handle.get_webview_window("main") {
                let _ = win.show();
                let _ = win.set_focus();
            }
        }
    });
    Ok(())
}

/// 窗口创建时注入的平台标记 init script（文档启动前执行）。
/// 前端 `platform.ts` 优先读 `window.__WXLIKE_PLATFORM`，UA 仅作兜底。
fn platform_init_script() -> &'static str {
    if cfg!(target_os = "macos") {
        "window.__WXLIKE_PLATFORM='macos';"
    } else {
        "window.__WXLIKE_PLATFORM='windows';"
    }
}

/// 命令注册表单独成函数：`run` 只保留装配逻辑，注册列表本身不再撑长它。
fn handlers() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        // Retired raw-IPC surface: only the single typed core bridge remains.
        commands::core_dispatch,
        commands::core_subscribe,
        commands::core_capabilities,
        // 自定义标题栏（decorations:false）：置顶/最小化/最大化/关闭/全屏 + 状态查询
        win::win_control,
        win::win_state,
        // macOS 平台层命令（仅 mac 编译；Windows 前端不会调用）
        #[cfg(target_os = "macos")]
        mac::mac_prefs,
        #[cfg(target_os = "macos")]
        mac::mac_set_appearance,
        #[cfg(target_os = "macos")]
        mac::mac_set_badge,
        #[cfg(target_os = "macos")]
        mac::mac_focus_window,
        // 客户端直连混元翻译（第二轮）：Rust command 内 spawn_blocking 调同步内核，JS 不碰 token
        translate_local::translate_local,
        translate_local::translate_consent_status,
        translate_local::translate_consent_grant,
        translate_local::translate_consent_revoke,
        translate_local::translate_get_mode,
        translate_local::translate_set_mode,
        translate_local::translate_cancel,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `local_open` 的路径守卫：`..` 越界必须被挡，前缀相似但不同目录也要挡。
    #[test]
    fn normalize_path_blocks_traversal() {
        let base = normalize_path(std::path::Path::new("/data/app"));
        assert!(normalize_path(std::path::Path::new("/data/app/messages.db")).starts_with(&base));
        assert!(
            !normalize_path(std::path::Path::new("/data/app/../../etc/passwd")).starts_with(&base)
        );
        assert!(!normalize_path(std::path::Path::new("/data/application/x")).starts_with(&base));
    }

    /// 消失消息：只删到期的行，未到期和没设 TTL 的会话不动；TTL 能持久化。
    #[test]
    fn purge_expired_removes_only_due_messages() {
        let path = std::env::temp_dir().join(format!(
            "wxlike-purge-test-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let store = LocalStore::open(&path).expect("open");
        let row = |conv: &str, seq: i64, msg: &str, at: u64| {
            serde_json::json!({
                "conv_id": conv, "seq": seq, "msg_id": msg, "sender": "u1",
                "kind": "text", "text": "hi", "sent_at_ms": at
            })
        };
        let now = 10_000_000u64;
        store.append(&row("c1", 1, "old", now - 61_000)).unwrap();
        store.append(&row("c1", 2, "fresh", now - 1_000)).unwrap();
        store.append(&row("c2", 1, "other", now - 61_000)).unwrap();

        store.set_secret_ttl("c1", true, 60_000).unwrap();
        store.set_secret_ttl("c2", false, 0).unwrap();
        let ttls = store.load_secret_ttls().unwrap();
        assert_eq!(ttls.get("c1"), Some(&60_000));
        assert!(!ttls.contains_key("c2"));

        let removed = store
            .purge_expired(&[("c1".to_string(), 60_000)], now)
            .unwrap();
        assert_eq!(removed, 1);
        let left: Vec<Option<String>> = store
            .page("c1", 0, 10)
            .unwrap()
            .into_iter()
            .map(|r| r.msg_id)
            .collect();
        assert_eq!(left, vec![Some("fresh".to_string())]);
        assert_eq!(store.page("c2", 0, 10).unwrap().len(), 1);

        drop(store);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }
}
