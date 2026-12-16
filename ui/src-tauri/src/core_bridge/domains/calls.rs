use super::super::*;

// ---------------------------------------------------------------------------
// G09 通话/直播域桥侧处理器碎片（desktop-bridge-contract.md 第七节注册协议）。
//
// 所有权：本文件由 G09 域代理**新建**，只允许 R1 在 `dispatch.inc` /
// `core_bridge.rs` 里登记 include 与路由臂；G09 不修改 dispatch.inc、
// support_state.inc、shell/**。
//
// 签名与 dispatch.inc 现有 `act_*` 完全一致：
//   fn act_g09_xxx<R: tauri::Runtime>(app, state, core, req) -> Result<Value, BridgeError>
//
// 诚实口径（禁止伪造连通/已接通）：
// * 服务端已规划的 calls-v1 控制面（/api/calls、/api/live、/api/devices、
//   /api/turn、/api/recordings）一律走 [`authed_json`]；服务端未挂载时 404/501
//   由 status_error 如实回错，桥不折成空成功。
// * 纯本地能力（设备枚举、本地轨道枚举、E2EE 状态）在原生桥/密钥通道未接入前
//   直接返回 [`BridgeError::NotImpl`] 并带原因，绝不返回空列表/假状态。
//
// 待 R1 注册（详见 docs/plan/calls.md「待注册」与汇报）：
//   1. core_bridge.rs 在 dispatch.inc 之后 `include!("domains/calls.inc");`
//   2. route_for 增加 `("rtc", _) => g09_calls_router::<R>`；
//   3. call_router 增加 call.invite/accept/reject/cancel/end/session.state/
//      records.list/track.mute/track.switch/camera/track.list/live.watch/
//      live.leave/live.stop 臂，委托本文件 act_g09_*；
//   4. video_router 增加 live.watch 臂（与 call.live.watch 同处理器）；
//   5. IMPLEMENTED_ACTIONS / catalog 登记上述 action_id 与 params/data 形状。
//
// 注意：call.start / call.state / call.mute / live.stop 四个 id 已被旧 D6 臂占用
// （见 dispatch.inc call_router/video_router），本碎片**不重复定义同名 match 臂**
// （重复臂会产生 unreachable_patterns 与 catalog_drift）。G09 用无冲突的
// call.invite / call.session.state / call.track.mute / call.live.stop；若 R1 决定
// 把旧臂改指向本碎片，可直接把旧臂目标换成对应 act_g09_*。
// ---------------------------------------------------------------------------

/// call_id 进 URL 路径，先做安全校验（与 call.inc 的 call_conv 同口径）。
pub(crate) fn g09_call_id(req: &CoreRequest) -> Result<String, BridgeError> {
    param_path_id(&req.params, "call_id")
}

pub(crate) fn g09_stream_id(req: &CoreRequest) -> Result<String, BridgeError> {
    param_path_id(&req.params, "stream_id")
}

pub(crate) fn g09_recording_id(req: &CoreRequest) -> Result<String, BridgeError> {
    param_path_id(&req.params, "recording_id")
}

/// 可选布尔参数；缺省返回 None（不替调用方编默认值）。
pub(crate) fn g09_opt_bool(params: &Value, field: &str) -> Result<Option<bool>, BridgeError> {
    opt_bool_param(params, field)
}

// ===== G09-02 呼叫信令与成员状态机（calls-v1） ==============================

/// 呼出/发起呼叫：POST /api/calls（服务端 G09-02 裁决，G00 接线挂载）。
pub(crate) fn act_g09_call_invite<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let params = &req.params;
    let call_id = param_str(params, "call_id")?;
    let conv_id = param_str(params, "conv_id")?;
    let callee = param_str(params, "callee")?;
    let caller_device = param_str(params, "caller_device")?;
    let callee_devices = params
        .get("callee_devices")
        .filter(|v| v.is_array())
        .cloned()
        .ok_or_else(|| missing_param("callee_devices"))?;
    let video = params
        .get("video")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let body = json!({
        "call_id": call_id,
        "conv_id": conv_id,
        "callee": callee,
        "caller_device": caller_device,
        "callee_devices": callee_devices,
        "video": video,
    });
    authed_json(
        state,
        "POST",
        "/api/calls",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 被叫接听：POST /api/calls/{call_id}/accept。
pub(crate) fn act_g09_call_accept<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    let device = param_str(&req.params, "device")?;
    let body = json!({ "device": device });
    authed_json(
        state,
        "POST",
        &format!("/api/calls/{call_id}/accept"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 被叫拒接：POST /api/calls/{call_id}/reject。
pub(crate) fn act_g09_call_reject<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    let device = param_str(&req.params, "device")?;
    let body = json!({ "device": device });
    authed_json(
        state,
        "POST",
        &format!("/api/calls/{call_id}/reject"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 主叫撤回振铃：POST /api/calls/{call_id}/cancel。
pub(crate) fn act_g09_call_cancel<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    authed_json(
        state,
        "POST",
        &format!("/api/calls/{call_id}/cancel"),
        None,
        req.idempotency_key.as_deref(),
    )
}

/// 挂断/结束（幂等）：POST /api/calls/{call_id}/hangup。
pub(crate) fn act_g09_call_end<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    authed_json(
        state,
        "POST",
        &format!("/api/calls/{call_id}/hangup"),
        None,
        req.idempotency_key.as_deref(),
    )
}

/// 会话状态投影：GET /api/calls/{call_id}（服务端 G09-02 状态；G00 挂载）。
pub(crate) fn act_g09_call_session_state<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    authed_json(state, "GET", &format!("/api/calls/{call_id}"), None, None)
}

/// 通话记录（最近）：GET /api/calls/recent?limit=n。
pub(crate) fn act_g09_call_records_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let mut path = "/api/calls/recent".to_string();
    if let Some(limit) = req.params.get("limit").and_then(Value::as_i64) {
        if limit > 0 {
            path.push_str(&format!("?limit={limit}"));
        }
    }
    authed_json(state, "GET", &path, None, None)
}

// ===== G09-03 媒体轨 / 设备 / TURN ==========================================

/// 静音/取消静音：POST /api/calls/{call_id}/tracks/mute {kind,muted}。
pub(crate) fn act_g09_call_track_mute<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    let kind = param_str(&req.params, "kind")?;
    let muted = req
        .params
        .get("muted")
        .and_then(Value::as_bool)
        .ok_or_else(|| missing_param("muted"))?;
    let body = json!({ "kind": kind, "muted": muted });
    authed_json(
        state,
        "POST",
        &format!("/api/calls/{call_id}/tracks/mute"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 切换媒体源（摄像头/麦克风）：POST /api/calls/{call_id}/tracks/switch。
pub(crate) fn act_g09_call_track_switch<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    let source_id = param_str(&req.params, "source_id")?;
    let mut body = json!({ "source_id": source_id });
    if let Some(kind) = req.params.get("kind").and_then(Value::as_str) {
        body["kind"] = json!(kind);
    }
    authed_json(
        state,
        "POST",
        &format!("/api/calls/{call_id}/tracks/switch"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 摄像头开关：复用 tracks/mute（kind=video，muted=!enabled）；可带 source_id 切换。
pub(crate) fn act_g09_call_camera<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    let enabled = req
        .params
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| missing_param("enabled"))?;
    let mut body = json!({ "kind": "video", "muted": !enabled });
    if let Some(source_id) = req.params.get("source_id").and_then(Value::as_str) {
        body["source_id"] = json!(source_id);
    }
    authed_json(
        state,
        "POST",
        &format!("/api/calls/{call_id}/tracks/mute"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 本地轨道枚举：桌面桥尚未接入原生媒体轨（G09-03 采集桥 G10/G12），
/// 明确 NOT_IMPLEMENTED，不返回伪造的空轨道列表。
pub(crate) fn act_g09_call_track_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    Err(BridgeError::NotImpl(format!(
        "call.track.list（call_id={call_id}）：桌面端本地媒体轨枚举未接入（G09-03 原生采集桥 G10/G12 未挂载）；\
         不能伪造轨道列表，待原生桥与 wxlike-rtc 媒体面接线后实现"
    )))
}

/// 设备枚举（本地）：G10/G12 原生桥未挂载，明确 NOT_IMPLEMENTED。
pub(crate) fn act_g09_rtc_device_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    Err(BridgeError::NotImpl(
        "rtc.device.list：系统设备枚举依赖 G10/G12 原生采集桥（cpal/系统媒体 API），当前桌面桥未挂载；\
         不能把空列表当作“无设备”上报。请在设备面板展示该真实原因"
            .to_string(),
    ))
}

/// 设备选择：POST /api/devices/select {kind, device_id}（G09-03 契约）。
pub(crate) fn act_g09_rtc_device_select<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let kind = param_str(&req.params, "kind")?;
    let device_id = param_str(&req.params, "device_id")?;
    let body = json!({ "kind": kind, "device_id": device_id });
    authed_json(
        state,
        "POST",
        "/api/devices/select",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// TURN 凭据注入：POST /api/turn/credentials {call_id, ttl_secs?}。
/// 服务端未配置 TURN secret 时会如实报错；桥不伪造 ICE 服务器。
pub(crate) fn act_g09_rtc_turn_credentials<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = param_str(&req.params, "call_id")?;
    let mut body = json!({ "call_id": call_id });
    if let Some(ttl) = req.params.get("ttl_secs").and_then(Value::as_i64) {
        if ttl > 0 {
            body["ttl_secs"] = json!(ttl);
        }
    }
    authed_json(
        state,
        "POST",
        "/api/turn/credentials",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

// ===== G09-04 E2EE 与录制权限门 ==============================================

/// E2EE 状态（本地）：成员认证密钥分发通道 REQ-G00-key-distribution 未合入，
/// 明确 NOT_IMPLEMENTED；UI 不得展示“端到端加密已开启”。
pub(crate) fn act_g09_rtc_e2ee_status<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    Err(BridgeError::NotImpl(
        "rtc.e2ee.status：E2EE 密钥分发通道（REQ-G00-key-distribution）未合入，桌面桥无法报告真实 E2EE 状态；\
         在密钥协商与成员认证通道就绪前，不展示端到端加密承诺"
            .to_string(),
    ))
}

/// E2EE 密钥轮换：POST /api/calls/{call_id}/keys/rotate {epoch?}。
pub(crate) fn act_g09_rtc_e2ee_key_rotate<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    let mut body = json!({});
    if let Some(epoch) = req.params.get("epoch").and_then(Value::as_i64) {
        body["epoch"] = json!(epoch);
    }
    authed_json(
        state,
        "POST",
        &format!("/api/calls/{call_id}/keys/rotate"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 发起录制（权限门 + 成员同意前置）：POST /api/calls/{call_id}/recording。
pub(crate) fn act_g09_rtc_recording_request<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let call_id = g09_call_id(req)?;
    let participants = req
        .params
        .get("participants")
        .filter(|v| v.is_array())
        .cloned()
        .ok_or_else(|| missing_param("participants"))?;
    let e2ee = req
        .params
        .get("e2ee")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let body = json!({ "participants": participants, "e2ee": e2ee });
    authed_json(
        state,
        "POST",
        &format!("/api/calls/{call_id}/recording"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 录制成员同意：POST /api/recordings/{recording_id}/consent {granted}。
pub(crate) fn act_g09_rtc_recording_consent<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let recording_id = g09_recording_id(req)?;
    let granted = req
        .params
        .get("granted")
        .and_then(Value::as_bool)
        .ok_or_else(|| missing_param("granted"))?;
    let body = json!({ "granted": granted });
    authed_json(
        state,
        "POST",
        &format!("/api/recordings/{recording_id}/consent"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 停止录制：POST /api/recordings/{recording_id}/stop。
pub(crate) fn act_g09_rtc_recording_stop<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let recording_id = g09_recording_id(req)?;
    authed_json(
        state,
        "POST",
        &format!("/api/recordings/{recording_id}/stop"),
        None,
        req.idempotency_key.as_deref(),
    )
}

// ===== G09-05 直播观看/恢复 ==================================================

/// 观众观看直播：POST /api/live/{stream_id}/watch {device, require_gesture?}。
/// 媒体平面缺失时由服务端/桥返回真实错误；本处理器不伪造播放状态。
pub(crate) fn act_g09_live_watch<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let stream_id = g09_stream_id(req)?;
    let device = param_str(&req.params, "device")?;
    let require_gesture = g09_opt_bool(&req.params, "require_gesture")?.unwrap_or(false);
    let body = json!({ "device": device, "require_gesture": require_gesture });
    authed_json(
        state,
        "POST",
        &format!("/api/live/{stream_id}/watch"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 观众离开直播：POST /api/live/{stream_id}/leave。
pub(crate) fn act_g09_live_leave<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let stream_id = g09_stream_id(req)?;
    let device = param_str(&req.params, "device")?;
    let body = json!({ "device": device });
    authed_json(
        state,
        "POST",
        &format!("/api/live/{stream_id}/leave"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 停止直播（主播/管理员）：POST /api/live/{stream_id}/stop。
pub(crate) fn act_g09_live_stop<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let stream_id = g09_stream_id(req)?;
    authed_json(
        state,
        "POST",
        &format!("/api/live/{stream_id}/stop"),
        None,
        req.idempotency_key.as_deref(),
    )
}

/// G09 通话/直播/rtc 域总路由。R1 可在 `route_for` 增加
/// `("rtc", _) => g09_calls_router::<R>`，并在 call_router/video_router 中
/// 把对应臂委托到这里的 `act_g09_*`。
pub(crate) fn g09_calls_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        // G09-02 呼叫信令
        "call.invite" => act_g09_call_invite(app, state, core, req),
        "call.accept" => act_g09_call_accept(app, state, core, req),
        "call.reject" => act_g09_call_reject(app, state, core, req),
        "call.cancel" => act_g09_call_cancel(app, state, core, req),
        "call.end" => act_g09_call_end(app, state, core, req),
        "call.session.state" => act_g09_call_session_state(app, state, core, req),
        "call.records.list" => act_g09_call_records_list(app, state, core, req),
        // G09-03 媒体轨/设备/TURN
        "call.track.mute" => act_g09_call_track_mute(app, state, core, req),
        "call.track.switch" => act_g09_call_track_switch(app, state, core, req),
        "call.camera" => act_g09_call_camera(app, state, core, req),
        "call.track.list" => act_g09_call_track_list(app, state, core, req),
        "rtc.device.list" => act_g09_rtc_device_list(app, state, core, req),
        "rtc.device.select" => act_g09_rtc_device_select(app, state, core, req),
        "rtc.turn.credentials" => act_g09_rtc_turn_credentials(app, state, core, req),
        // G09-04 E2EE/录制
        "rtc.e2ee.status" => act_g09_rtc_e2ee_status(app, state, core, req),
        "rtc.e2ee.key.rotate" => act_g09_rtc_e2ee_key_rotate(app, state, core, req),
        "rtc.recording.request" => act_g09_rtc_recording_request(app, state, core, req),
        "rtc.recording.consent" => act_g09_rtc_recording_consent(app, state, core, req),
        "rtc.recording.stop" => act_g09_rtc_recording_stop(app, state, core, req),
        // G09-05 直播观看
        "call.live.watch" | "live.watch" => act_g09_live_watch(app, state, core, req),
        "call.live.leave" => act_g09_live_leave(app, state, core, req),
        "call.live.stop" => act_g09_live_stop(app, state, core, req),
        _ => Err(BridgeError::NotImpl(format!(
            "g09 calls 碎片未登记 action：{}（需 R1 在 dispatch 路由臂/IMPLEMENTED 注册）",
            req.action_id
        ))),
    }
}
