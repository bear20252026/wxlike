use super::super::*;

/// 托盘后端探针：把 build+drop 派到主线程执行并带 2s 超时，成功才报 true。
/// tauri 2.13 `TrayIconBuilder::build` 内部 `build_inner` 调 `icon.register`，
/// 底层 tray-icon 在 Linux 有主线程亲和性；在 IPC/探测线程直接 build 不保证合法。
pub(crate) fn probe_tray_icon<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let app2 = app.clone();
    if app
        .run_on_main_thread(move || {
            let ok = build_tray_probe(&app2);
            let _ = tx.send(ok);
        })
        .is_err()
    {
        return false;
    }
    match rx.recv_timeout(std::time::Duration::from_secs(2)) {
        Ok(ok) => ok,
        Err(_) => false,
    }
}

/// 在主线程上真正 build 一个临时托盘图标并立即 drop（TrayIcon 引用计数，drop 即移除）。
pub(crate) fn build_tray_probe<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> bool {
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
