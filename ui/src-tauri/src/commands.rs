//! Tauri 命令面：前端 invoke 的全部入口（G00-02 自 lib.rs 内联模块转文件模块）。
//! 原为嵌套模块以规避根级命令名与文本定义的 E0255 冲突；转文件模块后
//! `crate::commands` 路径不变，外部调用方零改动。

use super::*;
use crate::core_bridge::BridgeStateExt as _;

// -- G01-02：新 UI（apps/desktop-web，契约 v1）的三个宿主入口 ----------------
//
// 与上面的同步命令不同，这三个走 async：Tauri 把 async 命令丢到自己的
// runtime 工作线程执行，阻塞式 HTTP/QUIC 调用不再冻结窗口主线程。
// （存量命令的全面 async 化是独立工作项，见审计 R5-B1。）

/// 新 UI 的唯一业务入口：ActionRequest 进，ActionResponse 出。
#[tauri::command]
pub async fn core_dispatch(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    core: tauri::State<'_, crate::core_bridge::CoreState>,
    request: crate::core_bridge::CoreRequest,
) -> Result<crate::core_bridge::CoreReply, String> {
    // 签名保留 Tauri 注入；真正的同步阻塞工作（HTTP/QUIC/SQLite/keyring）放到
    // 阻塞线程池执行，避免在 Tokio async worker 上直接阻塞（issue #637 P1-4）。
    let _ = (&state, &core);
    let app_blocking = app.clone();
    let reply = tauri::async_runtime::spawn_blocking(move || {
        let state = tauri::Manager::state::<AppState>(&app_blocking);
        let core = tauri::Manager::state::<crate::core_bridge::CoreState>(&app_blocking);
        crate::core_bridge::dispatch(&app_blocking, &state, &core, request)
    })
    .await
    .map_err(|join_err| format!("core_dispatch 阻塞任务执行失败：{join_err}"))?;
    Ok(reply)
}

/// 订阅事件并按游标补发（resume）。
///
/// 旧实现只是 `json!({"subscribed": true, "cursor": cursor})` 把游标原样回显，
/// 断线重连的客户端拿不到任何漏掉的事件（#296）。现在委托
/// [`crate::core_bridge::subscribe`]：同进程内按环形日志真补发（带去重），
/// 跨重启补不出的部分如实返回 `gap`/`reason`/`refetch`，让调用方重拉全量投影。
///
/// 状态从 `app` 里取而不是走 `tauri::State<'_, _>` 入参：tauri 的 async 命令
/// 只要签名里带引用入参就必须返回 `Result`，这里保持原有的裸 `Value` 返回，
/// 前端 `invoke("core_subscribe", { cursor })` 一个字节都不用改。
#[tauri::command]
pub async fn core_subscribe(
    app: tauri::AppHandle,
    cursor: Option<serde_json::Value>,
) -> serde_json::Value {
    // Q-26：状态缺失时回 NOT_READY 错误信封（本命令返回裸 Value，不能 panic/abort）。
    // 同步阻塞的订阅/补发放到阻塞线程池，避免卡住 Tokio worker（issue #637 P1-4）。
    let app_blocking = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let core = match app_blocking.bridge_state::<crate::core_bridge::CoreState>() {
            Ok(core) => core,
            Err(err) => return crate::core_bridge::CoreReply::bridge_error_to_value(&err, ""),
        };
        crate::core_bridge::subscribe(&app_blocking, &core, cursor)
    })
    .await
    .unwrap_or_else(|join_err| {
        serde_json::json!({"ok": false, "error": format!("core_subscribe 阻塞任务执行失败：{join_err}")})
    })
}

/// 能力上报：如实列出已实现的 action，未列出的返回 NOT_IMPLEMENTED。
///
/// `platform` 段与顶层 `secrets_os_backed` 由 CoreState 里的运行时探测缓存决定
/// （首次 core_capabilities 时 `ensure_platform_caps` 懒探测写入），不是硬编码 true。
#[tauri::command]
pub async fn core_capabilities(
    app: tauri::AppHandle,
    core: tauri::State<'_, crate::core_bridge::CoreState>,
) -> Result<serde_json::Value, String> {
    // 首次调用懒探测（插件 setup 已完成、托盘后端可用）；keyring 后台探测回填。
    crate::core_bridge::ensure_platform_caps(&app, &core);
    Ok(crate::core_bridge::capabilities(&core))
}
