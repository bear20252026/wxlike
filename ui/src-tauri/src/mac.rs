//! macOS 平台层（M1 宿主/壳）：原生菜单栏与菜单生命周期。
//! 偏好/Dock badge/外观/聚焦已收进 core_dispatch 的 `platform.mac.*` action，
//! 本文件不再注册 raw Tauri 命令。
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

use tauri::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Emitter, Manager, WebviewWindow};

/// setup 阶段调用：activation policy、原生菜单与菜单事件。
pub fn setup(app: &mut tauri::App) -> tauri::Result<()> {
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
