//! macOS 平台层（M1 宿主/壳）：原生菜单栏、`mac_*` 宿主命令、Dock badge /
//! 窗口外观 / 聚焦。
//!
//! 契约：`docs/ui-v5-macos-spec.md` §2。
//!
//! 整个模块只在 `target_os = "macos"` 编译（见 `lib.rs` 的 `#[cfg]` 模块声明与
//! `generate_handler!` 条目级 cfg）。Windows 构建里这些符号不存在；前端只在
//! `isMac` 时调用，`invokeHost` 在宿主不可用/命令缺失时返回 `null`。
//!
//! 菜单点击统一 `app.emit("mac:menu", { id })` 广播给前端，由
//! `apps/desktop-web/src/win/main.tsx` 的 `onHostEvent("mac:menu", …)` 消费；
//! 窗口级动作（隐藏/最小化/全屏/缩放/退出）在 Rust 侧直接执行，保证前端未就绪时
//! 菜单仍可用。

use std::sync::Mutex;

use serde::Serialize;
use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, State, Theme, WebviewWindow};

/// macOS 宿主侧可变偏好（外观模式 / 未读数 / Dock badge 开关）。
#[derive(Default)]
pub struct MacState {
    prefs: Mutex<MacPrefs>,
}

/// `mac_prefs` 返回体；字段名按前端契约用 camelCase。
#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MacPrefs {
    /// `system` | `light` | `dark`
    pub appearance: String,
    /// 最近一次设置的 Dock badge 计数（0 表示清除）。
    pub unread: i64,
    /// macOS 支持 Dock badge，恒为 true（保留字段供前端统一渲染）。
    pub dock_badge: bool,
}

impl Default for MacPrefs {
    fn default() -> Self {
        Self {
            appearance: "system".to_string(),
            unread: 0,
            dock_badge: true,
        }
    }
}

/// setup 阶段调用：托管状态、activation policy、原生菜单与菜单事件。
pub fn setup(app: &mut tauri::App) -> tauri::Result<()> {
    app.manage(MacState::default());

    // Regular：Dock 图标 + 菜单栏常驻（不用 Accessory，否则没有菜单栏）。
    app.handle()
        .set_activation_policy(tauri::ActivationPolicy::Regular)?;

    let menu = build_menu(app.handle())?;
    app.handle().set_menu(menu)?;
    app.handle().on_menu_event(on_menu_event);
    Ok(())
}

/// 构建 App / File / Edit / View / Window / Help 六组原生菜单。
///
/// 业务动作（preferences/new_chat/find/close_window/hide/quit/…）用自定义
/// `MenuItem` 并显式指定 id，点击事件经 [`on_menu_event`] 广播；Edit 组使用系统
/// 标准角色（undo/redo/cut/copy/paste/select_all），保证 WKWebView 输入框的
/// 复制/粘贴/撤销走原生编辑链路。
fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    // ── App 菜单（macOS 惯例：应用名菜单，含 About / 设置 / 隐藏 / 退出） ──
    let about = MenuItem::with_id(app, "about", "关于 WxLike", true, None::<&str>)?;
    let preferences = MenuItem::with_id(app, "preferences", "设置…", true, Some("Cmd+,"))?;
    let hide = MenuItem::with_id(app, "hide", "隐藏 WxLike", true, Some("Cmd+H"))?;
    let quit = MenuItem::with_id(app, "quit", "退出 WxLike", true, Some("Cmd+Q"))?;
    let app_menu = Submenu::with_items(
        app,
        "WxLike",
        true,
        &[
            &about,
            &PredefinedMenuItem::separator(app)?,
            &preferences,
            &PredefinedMenuItem::separator(app)?,
            &hide,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    // ── File：新建会话 / 查找 / 关闭窗口 ──
    let new_chat = MenuItem::with_id(app, "new_chat", "新建会话", true, Some("Cmd+N"))?;
    let find = MenuItem::with_id(app, "find", "查找", true, Some("Cmd+F"))?;
    let close_window = MenuItem::with_id(app, "close_window", "关闭窗口", true, Some("Cmd+W"))?;
    let file_menu = Submenu::with_items(
        app,
        "文件",
        true,
        &[
            &new_chat,
            &find,
            &PredefinedMenuItem::separator(app)?,
            &close_window,
        ],
    )?;

    // ── Edit：系统标准角色（输入框复制粘贴可用） ──
    let undo = PredefinedMenuItem::undo(app, Some("撤销"))?;
    let redo = PredefinedMenuItem::redo(app, Some("重做"))?;
    let cut = PredefinedMenuItem::cut(app, Some("剪切"))?;
    let copy = PredefinedMenuItem::copy(app, Some("复制"))?;
    let paste = PredefinedMenuItem::paste(app, Some("粘贴"))?;
    let select_all = PredefinedMenuItem::select_all(app, Some("全选"))?;
    let edit_menu = Submenu::with_items(
        app,
        "编辑",
        true,
        &[
            &undo,
            &redo,
            &PredefinedMenuItem::separator(app)?,
            &cut,
            &copy,
            &paste,
            &PredefinedMenuItem::separator(app)?,
            &select_all,
        ],
    )?;

    // ── View：全屏（Ctrl+Cmd+F） ──
    let toggle_fullscreen = MenuItem::with_id(
        app,
        "toggle_fullscreen",
        "进入全屏",
        true,
        Some("Ctrl+Cmd+F"),
    )?;
    let view_menu = Submenu::with_items(app, "显示", true, &[&toggle_fullscreen])?;

    // ── Window：最小化 / 缩放（zoom） ──
    let minimize = MenuItem::with_id(app, "minimize", "最小化", true, Some("Cmd+M"))?;
    let zoom = MenuItem::with_id(app, "zoom", "缩放", true, None::<&str>)?;
    let window_menu = Submenu::with_items(
        app,
        "窗口",
        true,
        &[&minimize, &PredefinedMenuItem::separator(app)?, &zoom],
    )?;

    // ── Help ──
    let help = MenuItem::with_id(app, "help", "WxLike 帮助", true, None::<&str>)?;
    let help_menu = Submenu::with_items(app, "帮助", true, &[&help])?;

    Menu::with_items(
        app,
        &[
            &app_menu,
            &file_menu,
            &edit_menu,
            &view_menu,
            &window_menu,
            &help_menu,
        ],
    )
}

/// 菜单事件：先广播给前端，再执行窗口级原生动作。
pub fn on_menu_event(app: &AppHandle, event: MenuEvent) {
    let id = event.id().as_ref().to_string();

    // 前端 `onHostEvent("mac:menu", …)` 消费（Cmd+, / Cmd+N / Cmd+F / Cmd+W 等）。
    let _ = app.emit("mac:menu", serde_json::json!({ "id": id }));

    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    match id.as_str() {
        // Cmd+Q / 菜单退出：唯一真正结束进程的路径。
        "quit" => app.exit(0),
        // Cmd+H：隐藏主窗（macOS 惯例隐藏应用窗口）。
        "hide" => {
            let _ = win.hide();
        }
        // Cmd+M：最小化到 Dock。
        "minimize" => {
            let _ = win.minimize();
        }
        // Cmd+W：macOS 下只隐藏窗口、不退出进程（CloseRequested 也会拦截为隐藏）。
        "close_window" => {
            let _ = win.hide();
        }
        // Ctrl+Cmd+F：原生全屏切换。
        "toggle_fullscreen" => {
            let target = !win.is_fullscreen().unwrap_or(false);
            let _ = win.set_fullscreen(target);
        }
        // 窗口菜单「缩放」：tao 在 macOS 把 maximize/unmaximize 映射到原生 zoom。
        "zoom" => toggle_zoom(&win),
        // about / preferences / new_chat / find / help 与 Edit 标准角色：
        // 前者由前端消费 mac:menu，后者由系统编辑链路处理，这里无需动作。
        _ => {}
    }
}

/// macOS 原生 zoom 切换（最大化 ↔ 还原，tao 内部走 `NSWindow zoom:`）。
fn toggle_zoom(win: &WebviewWindow) {
    if win.is_maximized().unwrap_or(false) {
        let _ = win.unmaximize();
    } else {
        let _ = win.maximize();
    }
}

/// 宿主偏好读取：`{appearance, unread, dockBadge}`。
#[tauri::command]
pub fn mac_prefs(state: State<MacState>) -> MacPrefs {
    state.prefs.lock().map(|g| g.clone()).unwrap_or_default()
}

/// 设置窗口外观：`system` 清除覆盖跟随系统；`light`/`dark` 显式指定。
#[tauri::command]
pub fn mac_set_appearance(
    app: AppHandle,
    state: State<MacState>,
    mode: String,
) -> Result<serde_json::Value, String> {
    let mode = match mode.as_str() {
        "system" | "light" | "dark" => mode,
        other => return Err(format!("invalid appearance mode: {other}")),
    };
    if let Ok(mut prefs) = state.prefs.lock() {
        prefs.appearance = mode.clone();
    }
    if let Some(win) = app.get_webview_window("main") {
        let theme = match mode.as_str() {
            "light" => Some(Theme::Light),
            "dark" => Some(Theme::Dark),
            // system：None 表示清除窗口主题覆盖，跟随系统 appearance。
            _ => None,
        };
        win.set_theme(theme).map_err(|e| e.to_string())?;
    }
    Ok(serde_json::json!({ "ok": true }))
}

/// 设置 Dock badge 计数；`count <= 0` 清除 badge。
#[tauri::command]
pub fn mac_set_badge(
    app: AppHandle,
    state: State<MacState>,
    count: i64,
) -> Result<serde_json::Value, String> {
    let count = count.max(0);
    if let Ok(mut prefs) = state.prefs.lock() {
        prefs.unread = count;
    }
    if let Some(win) = app.get_webview_window("main") {
        let badge = if count > 0 { Some(count) } else { None };
        win.set_badge_count(badge).map_err(|e| e.to_string())?;
    }
    Ok(serde_json::json!({ "ok": true }))
}

/// 通知点击 / Dock 重开后聚焦主窗：先 show（可能处于隐藏态）再 set_focus。
#[tauri::command]
pub fn mac_focus_window(app: AppHandle) -> Result<serde_json::Value, String> {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
        let _ = win.set_focus();
    }
    Ok(serde_json::json!({ "ok": true }))
}
