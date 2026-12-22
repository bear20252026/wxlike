use super::*;

// app 域：服务器地址配置与连接状态。
//
// - `app.server.config.get/set`：基址优先级 本地 SQLite kv `server.base_url`
//   > 环境变量 `WXLIKE_SERVER` > 常量 `AppState::DEFAULT_BASE_URL`。
// - `app.connection.status`：只反映真实连接尝试（connect_hub / 收包泵断流 /
//   重连），从没尝试过报 `unknown`，绝不凭空报 `online`。
// - `app.connection.reconnect`：后台线程真实走 `/endpoints` + QUIC 握手 +
//   收包泵，立即返回 `connecting`；结果通过 `core://event` 与 status 反映。

pub(crate) fn act_app_server_config_get<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<serde_json::Value, BridgeError> {
    Ok(serde_json::json!({
        "base_url": state.http_base(),
        "default_base_url": AppState::DEFAULT_BASE_URL,
        "source": state.server_source(),
        "configurable": true,
    }))
}

pub(crate) fn act_app_server_config_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<serde_json::Value, BridgeError> {
    let raw = required_str(&req.params, "base_url")?;
    // 校验：仅 http:// / https:// 前缀，去尾斜杠；非法 → VALIDATION。
    let base_url = AppState::normalize_base_url(&raw).map_err(BridgeError::Validation)?;

    let data_dir = app.path().app_data_dir().ok();
    // 先记下旧基址：换服务器后要清掉旧服务器对应的持久事件水位（不同服务器事件流不混）。
    let old_base = state.http_base();
    // 必须在 set_server 之前捕获旧账号（账号投影在 CoreState，set_server 不动它，
    // 但契约要求在切换前固化）；随后清 (old_server, account) 与 (new_server, account) 两个 key。
    let old_account = core.account_user_id();
    // 先持久化，失败就不重建内存基址（避免“内存改了但重启丢失”的假成功）。
    state.persist_server_base_url(&base_url, data_dir.as_deref())?;

    // 重建 Http 基址（内部会清掉绑定旧服务器的持久化身份）。
    state.set_server(&base_url);
    // 断开旧 hub：清 client/地址槽、抬泵代次让旧收包泵退场。
    state.disconnect_hub_for_server_switch();
    // 清旧服务器与新服务器 × 当前账号两个精确 scope key：旧服务器的游标不能带到新服务器，
    // 新 key 也确保无跨服务器/跨账号残留。必须在下面 reconnecting 事件落盘之前完成。
    let old_key = persist_scope_key(&old_base, old_account.as_deref());
    let new_key = persist_scope_key(&base_url, old_account.as_deref());
    clear_persisted_scope(app, &old_key);
    clear_persisted_scope(app, &new_key);
    state.set_server_source("saved");

    // 通知前端进入重连中。
    emit_core(
        app,
        "app.connection",
        "connection",
        serde_json::json!({"state": "reconnecting", "base_url": base_url}),
    );

    Ok(serde_json::json!({"base_url": base_url, "applied": true}))
}

pub(crate) fn act_app_connection_status<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<serde_json::Value, BridgeError> {
    let mut snap = state.conn_snapshot();
    if let Some(obj) = snap.as_object_mut() {
        obj.insert(
            "base_url".to_string(),
            serde_json::Value::String(state.http_base()),
        );
    }
    Ok(snap)
}

pub(crate) fn act_app_connection_reconnect<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<serde_json::Value, BridgeError> {
    // 真实尝试开始：记账 + 事件。后台线程跑阻塞的 /endpoints 与 QUIC 握手，
    // 避免卡住 core_dispatch 命令线程；状态由 conn 记账与事件回传。
    state.record_connect_attempt();
    let base_url = state.http_base();
    emit_core(
        app,
        "app.connection",
        "connection",
        serde_json::json!({"state": "connecting", "base_url": base_url}),
    );

    let app2 = app.clone();
    std::thread::spawn(move || {
        // Q-26：后台重连线程拿不到 AppState 时直接退出（NOT_READY），不 panic。
        let Ok(state) = app2.bridge_state::<AppState>() else {
            eprintln!("[app.connection] 重连线程启动时 AppState 未就绪，放弃本次重连（NOT_READY）");
            return;
        };
        let data_dir = match std::env::var("WXLIKE_DATA_DIR") {
            Ok(dir) if !dir.trim().is_empty() => std::path::PathBuf::from(dir),
            _ => app2
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("wxlike-ui")),
        };
        // 复用既有 best-effort 连接路径（/endpoints → connect_hub → 起收发泵），
        // 不另起一套下载/连接逻辑。
        connect_hub_best_effort(&app2, &state, &data_dir);

        if state.is_connected() && state.hub_is_alive() {
            state.record_hub_connected();
            emit_core(
                &app2,
                "app.connection",
                "connection",
                serde_json::json!({"state": "online", "base_url": state.http_base()}),
            );
        } else {
            state.record_hub_disconnected(
                "重连后仍未建立 hub 连接（/endpoints 或 QUIC 握手失败；未登录时无 token 也会失败）",
            );
            emit_core(
                &app2,
                "app.connection",
                "connection",
                serde_json::json!({"state": "offline", "base_url": state.http_base()}),
            );
        }
    });

    Ok(serde_json::json!({"state": "connecting"}))
}

/// `app.connection.watermark.clear`：显式清理本地持久游标水位（锁定时 allow，只动本地游标，
/// 不含用户数据）。`scope=current`（默认）清"当前服务器 × 当前账号"精确 key（scopes=1）；
/// `scope=all` 清全部 scope（等价登出/换号边界，server/account=null，scopes=真实数）；
/// `scope=account` 清指定账号在所有 server 上的 scope（`params.account` 缺省当前账号，
/// 账号未知 → VALIDATION；server=null、account=<id>，scopes=真实 distinct 数）。
/// 回执冻结为 `{cleared, scope, server, account, watermarks, events, scopes}`；
/// 持久层不可用/写失败由 `clear_watermarks_for_request` 回 NOT_IMPLEMENTED。
pub(crate) fn act_app_connection_watermark_clear<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<serde_json::Value, BridgeError> {
    let scope = req
        .params
        .get("scope")
        .and_then(serde_json::Value::as_str)
        .unwrap_or("current");
    if !matches!(scope, "current" | "all" | "account") {
        return Err(BridgeError::Validation(format!(
            "scope 只支持 current/all/account，收到：{scope}"
        )));
    }
    // account 模式优先用 params.account（登出/换号时前端传"切换前的旧账号 id"）；
    // 缺省回退当前账号；仍未知则由 clear_watermarks_for_request 回 VALIDATION。
    let target_account: Option<String> = if scope == "account" {
        match req
            .params
            .get("account")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            Some(id) => Some(id.to_string()),
            None => core.account_user_id(),
        }
    } else {
        core.account_user_id()
    };
    clear_watermarks_for_request(state, target_account.as_deref(), scope)
}
