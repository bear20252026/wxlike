//! 窗口 chrome：自定义标题栏（decorations:false）所需的置顶 / 最小化 / 最大化 /
//! 关闭 / 全屏，以及窗口尺寸与位置的记忆（重启后恢复，越界自动回中）。
//!
//! 为什么放在宿主层：前端只能 `invoke("win_control")`；真正的 window API 在
//! Rust 侧，WebView 不需要 `core:window:*` 权限，capabilities 保持最小面。

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager as _, WebviewWindow};

use crate::win_size;

const FILE: &str = "window-state.json";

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

fn state_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_data_dir().ok().map(|d| d.join(FILE))
}

pub fn load(app: &AppHandle) -> Option<Bounds> {
    let p = state_path(app)?;
    let raw = fs::read_to_string(p).ok()?;
    let b: Bounds = serde_json::from_str(&raw).ok()?;
    Some(Bounds {
        w: b.w.max(win_size::MIN_LOGICAL_W as u32),
        h: b.h.max(win_size::MIN_LOGICAL_H as u32),
        ..b
    })
}

pub fn save(app: &AppHandle) {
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
pub fn restore(app: &AppHandle) {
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

#[tauri::command]
pub fn win_control(
    app: AppHandle,
    window: WebviewWindow,
    action: String,
    #[allow(non_snake_case)] on: Option<bool>,
    width: Option<f64>,
    height: Option<f64>,
) -> Result<serde_json::Value, String> {
    let on = on.unwrap_or(true);
    match action.as_str() {
        "pin" => {
            // macOS 标题栏由系统 traffic lights 接管，无置顶按钮语义：静默成功。
            #[cfg(target_os = "macos")]
            {
                let _ = on;
            }
            #[cfg(not(target_os = "macos"))]
            window.set_always_on_top(on).map_err(|e| e.to_string())?;
        }
        "minimize" => window.minimize().map_err(|e| e.to_string())?,
        // macOS：maximize 与 zoom 都走原生 zoom（tao 在 macOS 把 maximize/unmaximize
        // 映射到 NSWindow zoom:）；Windows 保持最大化/还原切换。
        "maximize" | "zoom" => {
            if window.is_maximized().unwrap_or(false) {
                window.unmaximize().map_err(|e| e.to_string())?
            } else {
                window.maximize().map_err(|e| e.to_string())?
            }
        }
        "close" => {
            save(&app);
            window.close().map_err(|e| e.to_string())?
        }
        "fullscreen" => {
            let target = !window.is_fullscreen().unwrap_or(false);
            window.set_fullscreen(target).map_err(|e| e.to_string())?
        }
        // 逻辑尺寸 resize（注意 DPI scale_factor，换算与策略见 win_size）；
        // pin 时返回 ok:false/rejected，绝不偷偷改置顶窗口。
        "resize" => {
            let (Some(w), Some(h)) = (width, height) else {
                return Err("resize 缺少 width/height（逻辑像素）".to_string());
            };
            return win_size::apply_resize(&window, w, h);
        }
        "show" => {
            let _ = window.show();
        }
        // 已登录启动恢复：尊重上次主窗尺寸；未登录由前端走 resize 紧凑档。
        "restore" => restore(&app),
        "center" => window.center().map_err(|e| e.to_string())?,
        other => return Err(format!("unknown window action: {other}")),
    }
    let size = window.inner_size().unwrap_or_default();
    Ok(serde_json::json!({
        "ok": true,
        "pinned": window.is_always_on_top().unwrap_or(false),
        "maximized": window.is_maximized().unwrap_or(false),
        "w": size.width,
        "h": size.height,
    }))
}
