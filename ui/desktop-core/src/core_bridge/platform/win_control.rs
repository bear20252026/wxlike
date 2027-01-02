//! 窗口控制：原 `ui/src-tauri` 的 `win_control` / `win_state` 第二命令面统一收进
//! `core_dispatch` 的 `platform.window.control` action。
//!
//! 窗口状态存档、两档尺寸策略（`win_size`）与锁定态动作白名单都只有这一份实现；
//! 前端 `win/bridge.ts` 经 typed CoreClient 调用，不再直连 raw `invoke`。

use super::super::*;
use super::win_size;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use tauri::{AppHandle, Runtime, WebviewWindow};

const FILE: &str = "window-state.json";

/// 锁定态可用的窗口动作（锁屏显示自身所需）；其余变更动作必须 FORBIDDEN。
const LOCKED_ALLOWED: &[&str] = &["state", "show", "resize", "center"];

/// 允许的 action 白名单（解锁态入参校验用；锁定态先过 [`LOCKED_ALLOWED`]）。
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

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub maximized: bool,
}

fn state_path<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join(FILE))
}

fn load_bounds<R: Runtime>(app: &AppHandle<R>) -> Option<Bounds> {
    let p = state_path(app)?;
    let raw = fs::read_to_string(p).ok()?;
    let b: Bounds = serde_json::from_str(&raw).ok()?;
    Some(Bounds {
        w: b.w.max(win_size::MIN_LOGICAL_W as u32),
        h: b.h.max(win_size::MIN_LOGICAL_H as u32),
        ..b
    })
}

/// 保存主窗尺寸/位置（CloseRequested 停机路径由宿主壳调用）。
pub fn window_save<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let Ok(size) = win.inner_size() else { return };
    let maximized = win.is_maximized().unwrap_or(false);
    let (x, y) = if maximized {
        match load_bounds(app) {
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
        match load_bounds(app) {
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

/// 已登录冷启动恢复：主窗级存档恢复物理尺寸/位置，否则落默认主窗并居中。
pub(crate) fn window_restore<R: Runtime>(app: &AppHandle<R>) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    let Some(b) = load_bounds(app) else {
        let _ = win.set_size(tauri::LogicalSize::new(win_size::MAIN_W, win_size::MAIN_H));
        let _ = win.center();
        return;
    };
    win_size::apply_startup_restore(&win, b.w, b.h, b.x, b.y);
    if b.maximized {
        let _ = win.maximize();
    }
}

fn window_snapshot<R: Runtime>(window: &WebviewWindow<R>) -> Value {
    let size = window.inner_size().unwrap_or_default();
    json!({
        "pinned": window.is_always_on_top().unwrap_or(false),
        "maximized": window.is_maximized().unwrap_or(false),
        "fullscreen": window.is_fullscreen().unwrap_or(false),
        "w": size.width,
        "h": size.height,
        "width": size.width,
        "height": size.height,
    })
}

fn window_control_inner<R: Runtime>(
    app: &AppHandle<R>,
    window: &WebviewWindow<R>,
    action: &str,
    on: Option<bool>,
    width: Option<f64>,
    height: Option<f64>,
) -> Result<Value, BridgeError> {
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
            window.set_always_on_top(on).map_err(platform_window_err)?;
            Ok(window_snapshot(window))
        }
        "minimize" => {
            window.minimize().map_err(platform_window_err)?;
            Ok(window_snapshot(window))
        }
        // macOS：maximize 与 zoom 都走原生 zoom（tao 在 macOS 把 maximize/unmaximize
        // 映射到 NSWindow zoom:）；Windows 保持最大化/还原切换。
        "maximize" | "zoom" => {
            let toggled = if window.is_maximized().unwrap_or(false) {
                window.unmaximize()
            } else {
                window.maximize()
            };
            toggled.map_err(platform_window_err)?;
            Ok(window_snapshot(window))
        }
        "close" => {
            window_save(app);
            window.close().map_err(platform_window_err)?;
            Ok(json!({ "closed": true }))
        }
        "fullscreen" => {
            let target = !window.is_fullscreen().unwrap_or(false);
            window.set_fullscreen(target).map_err(platform_window_err)?;
            Ok(window_snapshot(window))
        }
        "resize" => {
            let (Some(w), Some(h)) = (width, height) else {
                return Err(BridgeError::Validation(
                    "resize 缺少 width/height（逻辑像素）".to_string(),
                ));
            };
            win_size::apply_resize(window, w, h).map_err(BridgeError::Other)
        }
        "show" => {
            let _ = window.show();
            Ok(window_snapshot(window))
        }
        "restore" => {
            window_restore(app);
            Ok(window_snapshot(window))
        }
        "center" => {
            window.center().map_err(platform_window_err)?;
            Ok(window_snapshot(window))
        }
        other => Err(BridgeError::Validation(format!(
            "unknown window action: {other}"
        ))),
    }
}

/// `platform.window.control` 的入口：锁定闸门 → action 白名单 → 参数校验 → 窗口操作。
pub(crate) fn window_control<R: Runtime>(
    app: &AppHandle<R>,
    core: &CoreState,
    action: &str,
    on: Option<bool>,
    width: Option<f64>,
    height: Option<f64>,
) -> Result<Value, BridgeError> {
    if core.is_locked() && !LOCKED_ALLOWED.contains(&action) {
        return Err(BridgeError::Forbidden(format!(
            "应用已锁定，窗口控制动作 `{action}` 被拒绝（解锁后可用）"
        )));
    }
    if action == "resize" && width.zip(height).is_none() {
        return Err(BridgeError::Validation(
            "resize 缺少 width/height（逻辑像素）".to_string(),
        ));
    }
    if !KNOWN_ACTIONS.contains(&action) {
        return Err(BridgeError::Validation(format!(
            "unknown window action: {action}"
        )));
    }
    let window = platform_main_window(app)?;
    window_control_inner(app, &window, action, on, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tauri::test::{mock_app, MockRuntime};

    fn build_mock_window(handle: &AppHandle<MockRuntime>) -> WebviewWindow<MockRuntime> {
        tauri::WebviewWindowBuilder::new(handle, "main", tauri::WebviewUrl::App("win.html".into()))
            .build()
            .expect("mock main window")
    }

    #[test]
    fn locked_close_is_forbidden_and_state_is_allowed() {
        let core = CoreState::new();
        core.set_locked_for_test(true);
        let app = mock_app();
        let handle = app.handle().clone();
        let _window = build_mock_window(&handle);
        let err = window_control(&handle, &core, "close", None, None, None)
            .expect_err("锁定态 close 必须被拒");
        assert!(matches!(err, BridgeError::Forbidden(_)), "{err:?}");
        assert!(window_control(&handle, &core, "state", None, None, None).is_ok());
        for action in ["show", "resize", "center"] {
            if action == "resize" {
                assert!(
                    window_control(&handle, &core, action, None, Some(440.0), Some(620.0)).is_ok()
                );
            } else {
                assert!(window_control(&handle, &core, action, None, None, None).is_ok());
            }
        }
    }

    #[test]
    fn validation_errors_are_stable() {
        let core = CoreState::new();
        let app = mock_app();
        let handle = app.handle().clone();
        let _window = build_mock_window(&handle);
        assert!(matches!(
            window_control(&handle, &core, "bogus", None, None, None),
            Err(BridgeError::Validation(_))
        ));
        assert!(matches!(
            window_control(&handle, &core, "resize", None, Some(10.0), None),
            Err(BridgeError::Validation(_))
        ));
    }

    #[test]
    fn resize_state_and_pin_route_through_core() {
        let core = CoreState::new();
        let app = mock_app();
        let handle = app.handle().clone();
        let _window = build_mock_window(&handle);
        let state = window_control(&handle, &core, "state", None, None, None).expect("state");
        assert_eq!(state["pinned"], false);
        assert!(state.get("w").is_some() && state.get("h").is_some());
        let resized = window_control(&handle, &core, "resize", None, Some(800.0), Some(600.0))
            .expect("resize");
        assert_eq!(resized["ok"], true);
        let pinned = window_control(&handle, &core, "pin", Some(false), None, None).expect("pin");
        assert_eq!(pinned["pinned"], false);
    }
}
