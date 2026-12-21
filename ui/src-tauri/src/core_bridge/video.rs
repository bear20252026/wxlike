use super::*;

// ---------------------------------------------------------------------------
// 视频/直播域（D6 逐域退役）：控制面经认证桥，播放面保持匿名。
//
// 服务端把两面分开（crates/video/src/lib.rs，issue #7）：播放面（meta/清单/
// 分片/mp4/缩略图）匿名可用——<video> 与 HLS 播放器不会带 Authorization；控制面
// （上传/作业/直播）才认调用者。本桥只退役**控制面里读旧会话的那部分**：
// meta/stats/view/feed 与 live 六条。上传（multipart 二进制）与播放 URL 不经过
// 这里——前者在消费侧显式阻塞（无流式提供者），后者是匿名播放面，按设计保留。
//
// 凭据口径与钱包/通话域相同：authed_json 是唯一认证出口，Bearer 不出 Rust。
// live.start 回的 ingest_token 是**推流凭据**（给推流端用），不是会话 Bearer。
// ---------------------------------------------------------------------------

pub(crate) fn video_id_param(req: &CoreRequest) -> Result<String, BridgeError> {
    param_path_id(&req.params, "video_id")
}

pub(crate) fn live_channel_param(req: &CoreRequest) -> Result<String, BridgeError> {
    param_path_id(&req.params, "channel")
}

/// meta：服务端播放面匿名可读，形状原样透传（VideoMeta）。
pub(crate) fn act_video_meta<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = video_id_param(req)?;
    authed_json(state, "GET", &format!("/api/video/{id}"), None, None)
}

/// stats：{views, viewers, ...} 原样透传。
pub(crate) fn act_video_stats<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = video_id_param(req)?;
    authed_json(state, "GET", &format!("/api/video/{id}/stats"), None, None)
}

/// view：{viewer, watched_ms}。viewer 是客户端自报标识（服务端点播面不鉴权，
/// 见 crates/video/src/stats.rs），桥只校验非空，不把它当可信身份。
pub(crate) fn act_video_view<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = video_id_param(req)?;
    let params = &req.params;
    let viewer = param_str(params, "viewer")?;
    let watched = params
        .get("watched_ms")
        .and_then(Value::as_i64)
        .ok_or_else(|| missing_param("watched_ms"))?;
    let body = json!({ "viewer": viewer, "watched_ms": watched.max(1) });
    authed_json(
        state,
        "POST",
        &format!("/api/video/{id}/view"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// feed：mode=follow|hot|recommend，cursor/limit 可选（POST body）；
/// 旧 platform 视频信息流出口（PR2.4 删除）迁到 content 动作面 `channel.feed`，
/// 信封 `{items,next_cursor,has_more}` 原样透传。
pub(crate) fn act_video_feed<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let params = &req.params;
    // mode 原样透传：服务端 channel.feed 白名单 follow/hot/recommend，非法值由服务端 400。
    let mode = params.get("mode").and_then(Value::as_str).unwrap_or("hot");
    let mut body = json!({ "mode": mode });
    if let Some(cursor) = params.get("cursor").filter(|v| !v.is_null()) {
        body["cursor"] = cursor.clone();
    }
    if let Some(limit) = params.get("limit").and_then(Value::as_i64) {
        body["limit"] = json!(limit);
    }
    g05_action_call_body(state, "content", "channel.feed", body, None)
}

/// live.state：LiveState 原样透传。
pub(crate) fn act_live_state<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let channel = live_channel_param(req)?;
    authed_json(state, "GET", &format!("/api/live/{channel}"), None, None)
}

/// live.start：{recording} → {session, ingest_url, ingest_token}。
pub(crate) fn act_live_start<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let channel = live_channel_param(req)?;
    let recording = req
        .params
        .get("recording")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let body = json!({ "recording": recording });
    authed_json(
        state,
        "POST",
        &format!("/api/live/{channel}/start"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// live.stop：204 → {}。
pub(crate) fn act_live_stop<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let channel = live_channel_param(req)?;
    authed_json(
        state,
        "POST",
        &format!("/api/live/{channel}/stop"),
        None,
        req.idempotency_key.as_deref(),
    )
}

/// live.join：{viewers}。
pub(crate) fn act_live_join<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let channel = live_channel_param(req)?;
    authed_json(
        state,
        "POST",
        &format!("/api/live/{channel}/join"),
        None,
        req.idempotency_key.as_deref(),
    )
}

/// live.leave：{viewers}。
pub(crate) fn act_live_leave<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let channel = live_channel_param(req)?;
    authed_json(
        state,
        "POST",
        &format!("/api/live/{channel}/leave"),
        None,
        req.idempotency_key.as_deref(),
    )
}

/// live.danmaku：{text} → {delivered}。
pub(crate) fn act_live_danmaku<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let channel = live_channel_param(req)?;
    let text = param_str(&req.params, "text")?;
    let body = json!({ "text": text });
    authed_json(
        state,
        "POST",
        &format!("/api/live/{channel}/danmaku"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}
