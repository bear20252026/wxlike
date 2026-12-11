//! 窗口 chrome：自定义标题栏（decorations:false）所需的置顶 / 最小化 / 最大化 /
//! 关闭 / 全屏，以及窗口尺寸与位置的记忆（重启后恢复，越界自动回中）。
//!
//! 为什么放在宿主层：前端只能 `invoke("win_control")`；真正的 window API 在
//! Rust 侧，WebView 不需要 `core:window:*` 权限，capabilities 保持最小面。
//!
//! Q-21：`win_control` 是独立第二命令面，必须与 `core_dispatch` 共用同一份锁
//! 真值（[`crate::core_bridge::CoreState::is_locked`]）与同一个 [`CoreReply`]
//! 错误信封；锁定态只放行只读 `state`，其余变更类 action 一律 `FORBIDDEN`。

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::{AppHandle, Manager as _, Runtime, WebviewWindow};

use crate::core_bridge::{CoreReply, CoreState};
use crate::win_size;

const FILE: &str = "window-state.json";
/// `win_control` 信封里的稳定 request_id（该命令无请求信封，用命令名占位）。
const REQUEST_ID: &str = "win_control";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub maximized: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct WinState {
    pub pinned: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    pub width: u32,
    pub height: u32,
}

fn state_path<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join(FILE))
}

pub fn load<R: Runtime>(app: &AppHandle<R>) -> Option<Bounds> {
    let p = state_path(app)?;
    let raw = fs::read_to_string(p).ok()?;
    let b: Bounds = serde_json::from_str(&raw).ok()?;
    Some(Bounds {
        w: b.w.max(win_size::MIN_LOGICAL_W as u32),
        h: b.h.max(win_size::MIN_LOGICAL_H as u32),
        ..b
    })
}

pub fn save<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let Ok(size) = win.inner_size() else { return };
    let maximized = win.is_maximized().unwrap_or(false);
    let (x, y) = if maximized {
        match load(app) {
            Some(b) => (b.x, b.y),
            None => (100, 100),
        }
    } else {
        match win.outer_position() {
            Ok(p) => (p.x, p.y),
            Err(_) => (100, 100),
        }
    };
    // 最大化时 inner_size 是全屏尺寸，不能覆盖"还原尺寸"——保留旧尺寸。
    let (w, h) = if maximized {
        match load(app) {
            Some(b) => (b.w, b.h),
            None => (size.width, size.height),
        }
    } else {
        (size.width, size.height)
    };
    let b = Bounds {
        x,
        y,
        w,
        h,
        maximized,
    };
    if let Some(p) = state_path(app) {
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string_pretty(&b) {
            let _ = fs::write(p, s);
        }
    }
}

/// 启动恢复（仅已登录场景由前端经 `win_control` 的 "restore" 动作调用）。
///
/// 存档是主窗级尺寸 → 恢复上次位置/尺寸/最大化；无存档、或存档是登录态紧凑
/// 尺寸（440×620，低于主窗阈值）→ 落到默认主窗 1180×760 并居中。这样登录态
/// 窗口绝不会被"上次保存的紧凑尺寸"恢复成小窗，也不会把未登录时的 1180×760
/// 大窗存档在登录前闪出来（未登录走 compact resize，不调用本函数）。
pub fn restore<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let Some(b) = load(app) else {
        let _ = win.set_size(tauri::LogicalSize::new(win_size::MAIN_W, win_size::MAIN_H));
        let _ = win.center();
        return;
    };
    win_size::apply_startup_restore(&win, b.w, b.h, b.x, b.y);
    if b.maximized {
        let _ = win.maximize();
    }
}

#[tauri::command]
pub fn win_state(window: WebviewWindow) -> WinState {
    let size = window.inner_size().unwrap_or_default();
    WinState {
        pinned: window.is_always_on_top().unwrap_or(false),
        maximized: window.is_maximized().unwrap_or(false),
        fullscreen: window.is_fullscreen().unwrap_or(false),
        width: size.width,
        height: size.height,
    }
}

/// Q-21：锁定态窗口控制的**唯一**动作策略。
///
/// 锁真值复用 [`CoreState::is_locked`]（与 `core_dispatch` 同一份锁状态，本命令
/// 不另造真值）；本函数只回答"锁定时该窗口动作是否必须拒绝"：除只读 `state`
/// （锁屏需要查询窗口状态以渲染自身）外，所有会改变窗口可见性/尺寸/层级/位置
/// 的变更类 action（`resize`/`show`/`restore`/`max`/`fullscreen`/`minimize`/
/// `close`/`center`/`pin` 等，含未知 action）一律拒绝（fail-closed）。
pub(crate) fn lock_denies(action: &str) -> bool {
    !matches!(action, "state")
}

/// 锁定态闸门：返回 `Err(CoreReply)` 表示必须直接拒绝（与 `core_dispatch` 同一
/// `FORBIDDEN` 信封/错误码）；`Ok(())` 表示放行进入窗口操作。
fn win_control_gate(core: &CoreState, action: &str) -> Result<(), CoreReply> {
    if core.is_locked() && lock_denies(action) {
        return Err(CoreReply::error(
            "FORBIDDEN",
            format!("应用已锁定，窗口控制动作 `{action}` 被拒绝（解锁后可用）"),
            REQUEST_ID,
        ));
    }
    Ok(())
}

/// 窗口当前状态快照（成功回执与 `state` 只读查询共用同一形状）。
fn window_snapshot<R: Runtime>(window: &WebviewWindow<R>) -> serde_json::Value {
    let size = window.inner_size().unwrap_or_default();
    json!({
        "pinned": window.is_always_on_top().unwrap_or(false),
        "maximized": window.is_maximized().unwrap_or(false),
        "fullscreen": window.is_fullscreen().unwrap_or(false),
        "w": size.width,
        "h": size.height,
    })
}

/// 允许的 action 白名单（解锁态入参校验用；锁定态由 [`win_control_gate`] 先拦）。
const KNOWN_ACTIONS: &[&str] = &[
    "state",
    "pin",
    "minimize",
    "maximize",
    "zoom",
    "close",
    "fullscreen",
    "resize",
    "show",
    "restore",
    "center",
];

/// 窗口操作内层：不做锁判定（锁闸门在命令层），只执行真实窗口 API。
/// 泛型 `R: Runtime` 以便 `cargo test --lib` 用 mock runtime 建窗覆盖成功路径。
fn win_control_inner<R: Runtime>(
    app: &AppHandle<R>,
    window: &WebviewWindow<R>,
    action: &str,
    on: Option<bool>,
    width: Option<f64>,
    height: Option<f64>,
) -> Result<serde_json::Value, String> {
    let on = on.unwrap_or(true);
    match action {
        "state" => Ok(window_snapshot(window)),
        "pin" => {
            // macOS 标题栏由系统 traffic lights 接管，无置顶按钮语义：静默成功。
            #[cfg(target_os = "macos")]
            {
                let _ = on;
            }
            #[cfg(not(target_os = "macos"))]
            window.set_always_on_top(on).map_err(|e| e.to_string())?;
            Ok(window_snapshot(window))
        }
        "minimize" => {
            window.minimize().map_err(|e| e.to_string())?;
            Ok(window_snapshot(window))
        }
        // macOS：maximize 与 zoom 都走原生 zoom（tao 在 macOS 把 maximize/unmaximize
        // 映射到 NSWindow zoom:）；Windows 保持最大化/还原切换。
        "maximize" | "zoom" => {
            if window.is_maximized().unwrap_or(false) {
                window.unmaximize().map_err(|e| e.to_string())?;
            } else {
                window.maximize().map_err(|e| e.to_string())?;
            }
            Ok(window_snapshot(window))
        }
        "close" => {
            save(app);
            window.close().map_err(|e| e.to_string())?;
            Ok(json!({ "closed": true }))
        }
        "fullscreen" => {
            let target = !window.is_fullscreen().unwrap_or(false);
            window.set_fullscreen(target).map_err(|e| e.to_string())?;
            Ok(window_snapshot(window))
        }
        // 逻辑尺寸 resize（注意 DPI scale_factor，换算与策略见 win_size）；
        // pin 时返回 ok:false/rejected，绝不偷偷改置顶窗口。
        "resize" => {
            let (Some(w), Some(h)) = (width, height) else {
                return Err("resize 缺少 width/height（逻辑像素）".to_string());
            };
            win_size::apply_resize(window, w, h)
        }
        "show" => {
            let _ = window.show();
            Ok(window_snapshot(window))
        }
        // 已登录启动恢复：尊重上次主窗尺寸；未登录由前端走 resize 紧凑档。
        "restore" => {
            restore(app);
            Ok(window_snapshot(window))
        }
        "center" => {
            window.center().map_err(|e| e.to_string())?;
            Ok(window_snapshot(window))
        }
        other => Err(format!("unknown window action: {other}")),
    }
}

#[tauri::command]
pub fn win_control(
    app: AppHandle,
    window: WebviewWindow,
    core: tauri::State<'_, CoreState>,
    action: String,
    #[allow(non_snake_case)] on: Option<bool>,
    width: Option<f64>,
    height: Option<f64>,
) -> CoreReply {
    // Q-21：锁定态先过锁闸门，拒绝走与 core_dispatch 相同的 CoreReply 信封与
    // FORBIDDEN 错误码，不再返回裸 Err(String)。
    if let Err(reply) = win_control_gate(&core, &action) {
        return reply;
    }
    if action == "resize" && (width.is_none() || height.is_none()) {
        return CoreReply::error(
            "VALIDATION",
            "resize 缺少 width/height（逻辑像素）".to_string(),
            REQUEST_ID,
        );
    }
    if !KNOWN_ACTIONS.contains(&action.as_str()) {
        return CoreReply::error(
            "VALIDATION",
            format!("unknown window action: {action}"),
            REQUEST_ID,
        );
    }
    match win_control_inner(&app, &window, &action, on, width, height) {
        Ok(data) => CoreReply::ok(data),
        Err(message) => CoreReply::error("INTERNAL", message, REQUEST_ID),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core_bridge::CoreState;
    use serde_json::Value;
    use tauri::test::{mock_app, MockRuntime};

    fn build_mock_window(handle: &AppHandle<MockRuntime>) -> WebviewWindow<MockRuntime> {
        tauri::WebviewWindowBuilder::new(
            handle,
            "main",
            tauri::WebviewUrl::App("win.html".into()),
        )
        .build()
        .expect("mock main window")
    }

    fn reply_json(reply: &CoreReply) -> Value {
        serde_json::to_value(reply).expect("CoreReply serializes")
    }

    #[test]
    fn lock_denies_is_fail_closed_except_readonly_state() {
        // 锁定态：所有变更类 action（含未知 action）都拒绝。
        for action in [
            "resize", "show", "restore", "max", "maximize", "zoom", "fullscreen",
            "minimize", "close", "center", "pin", "unknown-xyz",
        ] {
            assert!(lock_denies(action), "锁定态必须拒绝变更类 action: {action}");
        }
        // 只读 state 查询放行（锁屏自身需要读窗口状态）。
        assert!(!lock_denies("state"));
    }

    #[test]
    fn locked_resize_gate_returns_stable_forbidden_envelope() {
        let core = CoreState::new();
        core.set_locked_for_test(true);

        let reply = win_control_gate(&core, "resize").expect_err("锁定态 resize 必须被拒");
        let v = reply_json(&reply);
        assert_eq!(v["ok"], false);
        assert_eq!(v["error"]["code"], "FORBIDDEN");
        assert_eq!(v["error"]["request_id"], REQUEST_ID);
        assert!(
            v["error"]["message"].as_str().unwrap_or("").contains("锁定"),
            "拒绝消息应说明锁定原因: {v}"
        );
    }

    #[test]
    fn locked_state_is_readable_and_unlocked_gate_passes() {
        let locked = CoreState::new();
        locked.set_locked_for_test(true);
        // 锁定态 state 只读查询放行。
        assert!(win_control_gate(&locked, "state").is_ok());

        let unlocked = CoreState::new();
        // 解锁态变更类 action 放行（进入真实窗口操作）。
        assert!(win_control_gate(&unlocked, "resize").is_ok());
        assert!(win_control_gate(&unlocked, "show").is_ok());
        assert!(win_control_gate(&unlocked, "state").is_ok());
    }

    #[test]
    fn locked_unknown_action_fails_closed() {
        let core = CoreState::new();
        core.set_locked_for_test(true);
        let reply = win_control_gate(&core, "bogus-action").expect_err("未知 action 锁定态也必须拒绝");
        assert_eq!(reply_json(&reply)["error"]["code"], "FORBIDDEN");
    }

    #[test]
    fn unlocked_state_and_resize_succeed_through_inner() {
        // mock runtime 建窗：不起真实 GUI，覆盖解锁态成功路径（state 只读 + resize）。
        let app = mock_app();
        let handle = app.handle().clone();
        let window = build_mock_window(&handle);

        let state = win_control_inner::<MockRuntime>(&handle, &window, "state", None, None, None)
            .expect("解锁态 state 应成功");
        assert_eq!(state["pinned"], false);
        assert!(state.get("w").is_some() && state.get("h").is_some());

        let resize = win_control_inner::<MockRuntime>(
            &handle,
            &window,
            "resize",
            None,
            Some(800.0),
            Some(600.0),
        )
        .expect("解锁态 resize 应成功");
        assert_eq!(resize["ok"], true);
    }

    #[test]
    fn locked_state_inner_returns_snapshot_when_gate_allows() {
        // 闸门放行 state 后，内层返回窗口快照（锁屏可据此渲染）。
        let app = mock_app();
        let handle = app.handle().clone();
        let window = build_mock_window(&handle);
        let snapshot = win_control_inner::<MockRuntime>(&handle, &window, "state", None, None, None)
            .expect("state 内层应返回快照");
        assert!(snapshot.get("maximized").is_some());
        assert!(snapshot.get("fullscreen").is_some());
    }
}
