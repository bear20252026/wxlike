use super::super::*;

// #684 Stage 3B-2：桌面扫码登录统一走服务端 `/api/qr/login`（PKCE 流）。
// verifier 用系统安全随机源生成 32 字节再 base64url 无填充（43 字符，落在服务端
// 43..=128 区间）；base64/rand 均为 ui crate 既有依赖。
use base64::Engine as _;

/// 桌面端在 bind/exchange 时上报的稳定设备标识（与 open_session 投影一致）。
const QR_DESKTOP_DEVICE_ID: &str = "desktop-tauri";
/// 服务端 identity 域允许的平台枚举（crates/features/identity/src/device.rs PLATFORMS）。
const QR_DESKTOP_PLATFORM: &str = "desktop";
const QR_DESKTOP_LABEL: &str = "桌面端";
/// 轮询间隔下限：服务端给的 poll_interval_ms 异常偏小时也不忙等。
const QR_POLL_INTERVAL_MIN_MS: u64 = 500;

pub(crate) fn act_identity_session_projection<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    session_projection(app, state, core)
}

/// 桥内登录/注册：走类型化 HTTP 出口，传输失败直接 OFFLINE（可重试），
/// 不经过 `AppState::login/register` 的 String 兜底。2xx 但缺 `token` 是服务端
/// 契约违约（INTERNAL），绝不存空凭据；成功后原地写入当前会话 token。
pub(crate) fn bridge_auth_post(
    state: &AppState,
    path: &str,
    body: &Value,
    what: &str,
) -> Result<Value, BridgeError> {
    let (status, value) = call_platform(state, "POST", path, Some(body), None)?;
    if !status.is_success() {
        return Err(status_error(status, value, path));
    }
    let token = value
        .get("token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| {
            BridgeError::Other(format!(
                "{what}失败：服务端响应里没有 token（响应 2xx 但没有签发凭据，不是网络问题；已拒绝保存空凭据）"
            ))
        })?;
    state.set_auth_token(token);
    Ok(value)
}

pub(crate) fn act_identity_session_login<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let username = param_str_or_empty(params, "username");
    let password = param_str_or_empty(params, "password");
    if username.trim().is_empty() || password.is_empty() {
        return Err(BridgeError::Validation("账号或口令为空".into()));
    }
    let body = json!({ "name": username, "password": password });
    bridge_auth_post(state, "/api/login", &body, "登录")?;
    open_session(app, state, core)
}

pub(crate) fn act_identity_session_register<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let username = param_str_or_empty(params, "username");
    let password = param_str_or_empty(params, "password");
    let display_name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if username.trim().is_empty() || password.len() < 6 {
        return Err(BridgeError::Validation(
            "账号不能为空，口令至少 6 位".into(),
        ));
    }
    let body = json!({ "name": username, "password": password });
    bridge_auth_post(state, "/api/register", &body, "注册")?;
    if !display_name.is_empty() {
        let _ = state.update_profile(Some(&display_name), None, None);
    }
    open_session(app, state, core)
}

pub(crate) fn act_identity_session_logout<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    // 台账第 2 条：以前这里 `let _ = state.logout();` 把服务端撤销的成败丢在地上，
    // 然后直接回 `{"revoked": true}`——token 在服务端照样能用。现在必须回查确证。
    sign_out_confirmed(app, state, core)?;
    Ok(json!({ "revoked": true, "server_revoked": true }))
}

pub(crate) fn act_identity_session_restore<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    ensure_local(app, state)?;
    let token = load_auth_token_secure(app, state);
    match token {
        Some(token) if !token.is_empty() => {
            state.set_auth_token(&token);
            // 设置过应用锁的账号，重启后先停在锁定态。**必须在 open_session 之前**
            // 置位：open_session 内部会广播 `authenticated` 并启动 hub/收包泵，
            // 若在其后才 `locked=true`，存在"事件已放行、泵已起但锁未生效"的绕过窗口。
            // restore 本身放行（解锁需要先恢复账号投影），但锁态先就位。
            let saved_passcode = with_local(state, |s| Ok(s.kv_get("lock_passcode_sha")))
                .ok()
                .flatten()
                .filter(|sha| !sha.is_empty());
            if saved_passcode.is_some() {
                let mut lock = core.lock_state();
                lock.passcode_sha = saved_passcode;
                lock.locked = true;
            }
            let result = open_session(app, state, core)?;
            Ok(result)
        }
        _ => Err(BridgeError::Unauth("没有可恢复的会话".into())),
    }
}

pub(crate) fn act_security_lock<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let account = core.account();
    if account.is_none() {
        return Err(BridgeError::Unauth("尚未登录".into()));
    }
    core.lock_state().locked = true;
    let projection = json!({ "phase": "locked", "account": account, "lock_reason": "manual" });
    emit_core(app, "session.state", "session", projection.clone());
    Ok(projection)
}

pub(crate) fn act_security_unlock<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let account = core.account();
    if account.is_none() {
        return Err(BridgeError::Unauth("会话已过期".into()));
    }
    let password = param_str_or_empty(params, "password");
    let expected = core.lock_state().passcode_sha.clone();
    if let Some(expected_sha) = expected {
        if !verify_passcode(&password, &expected_sha) {
            return Err(BridgeError::Unauth("口令不正确".into()));
        }
    }
    core.lock_state().locked = false;
    let projection = json!({ "phase": "authenticated", "account": account });
    emit_core(app, "session.state", "session", projection.clone());
    Ok(projection)
}

pub(crate) fn act_identity_qr_login_create<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    qr_create(app, state, core)
}

pub(crate) fn act_identity_qr_login_cancel<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    // 台账第 1 条：只停本地轮询 ≠ 取消。新契约下桌面创建者在未扫码阶段没有
    // 创建者撤票端点；唯一终止面 `POST /api/qr/login/{id}/reject` 要求**扫码者
    // 会话**且票据处于 scanned。所以取消必须以"服务端 reject 成功 + 有 verifier
    // 时回查 rejected"为准；做不到就报错并保留本地轮询，绝不回 cancelled: true。
    let target = qr_cancel_target(core, req)?;
    cancel_qr_ticket(state, &target)?;
    stop_qr_poll(core);
    emit_core(
        app,
        "qr.state",
        &target.qr_id,
        json!({ "challenge_id": target.qr_id, "state": "rejected" }),
    );
    Ok(json!({
        "cancelled": true,
        "server_revoked": true,
        "challenge_id": target.qr_id,
        "state": "rejected",
    }))
}

/// 取消目标：票据 id + 可选的本地 PKCE verifier（用于 reject 后回查）。
pub(crate) struct QrCancelTarget {
    pub qr_id: String,
    pub verifier: Option<String>,
}

/// 要取消哪张票据：参数点名优先，其次桥内记着的那张，两处都没有就报错。
///
/// 不许对着"空票据"发撤销请求（那正是 `unwrap_or_default()` 造出来的形状）。
/// 参数点名的 id 若正好是桥内活动票，顺带取出本地 verifier 供回查确证。
pub(crate) fn qr_cancel_target(
    core: &CoreState,
    req: &CoreRequest,
) -> Result<QrCancelTarget, BridgeError> {
    let active = core
        .qr_active
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    for key in ["challenge_id", "ticket_id"] {
        if let Ok(id) = required_str(&req.params, key) {
            // verifier 生产路径来自 CoreState 活动会话；这里额外接受显式参数，
            // 仅用于 reject 后的只读回查确证（webview 正常不会持有该密钥）。
            let param_verifier = opt_str(&req.params, "verifier")?;
            let verifier = if !param_verifier.trim().is_empty() {
                Some(param_verifier)
            } else {
                active
                    .as_ref()
                    .filter(|s| s.qr_id == id)
                    .map(|s| s.verifier.clone())
            };
            return Ok(QrCancelTarget {
                qr_id: id,
                verifier,
            });
        }
    }
    active
        .filter(|s| !s.qr_id.trim().is_empty())
        .map(|s| QrCancelTarget {
            qr_id: s.qr_id,
            verifier: Some(s.verifier),
        })
        .ok_or_else(|| {
            BridgeError::Validation(
                "没有可取消的扫码票据：参数 challenge_id 缺失，桥内也没有进行中的票据".into(),
            )
        })
}

/// 调新契约撤销面并如实分类（#684 Stage 3B-2）。
///
/// * 传输失败（请求没送到）→ `OFFLINE`，可重试，不碰本地轮询；
/// * 非 2xx（403/409/404：不是扫码者会话 / 票据未到 scanned / 路由缺失）→
///   `NOT_IMPLEMENTED`：桌面创建者在未扫码阶段没有创建者撤票端点，需要手机侧操作；
/// * 2xx：新服务端 reject 仅在条件 UPDATE（scanned→rejected 且 scanned_by=调用者）
///   成功后回 `{ok:true}`；有本地 verifier 时再 GET 轮询回查 `rejected` 确证，
///   回查不符 → `DEPENDENCY_UNAVAILABLE`（收了请求但状态没落地）。
pub(crate) fn cancel_qr_ticket(
    state: &AppState,
    target: &QrCancelTarget,
) -> Result<(), BridgeError> {
    let path = format!("/api/qr/login/{}/reject", target.qr_id);
    let (status, value) = match call_platform(state, "POST", &path, Some(&json!({})), None) {
        Ok(pair) => pair,
        Err(BridgeError::Offline(_)) => {
            return Err(BridgeError::Offline(format!(
                "撤销请求没送到服务端（POST {path}）；取消未生效，本地轮询也没停"
            )));
        }
        Err(other) => return Err(other),
    };
    if !status.is_success() {
        return Err(cancel_reject_failure(target, status, &value, state));
    }
    if let Some(verifier) = target.verifier.as_deref() {
        let poll_path = g02_append_query(
            &format!("/api/qr/login/{}", target.qr_id),
            &[("verifier", verifier.to_string())],
        );
        match call_platform(state, "GET", &poll_path, None, None) {
            Ok((poll_status, poll_value))
                if poll_status.is_success()
                    && qr_poll_state(poll_value.clone()).as_deref() == Some("rejected") =>
            {
                return Ok(());
            }
            Ok((poll_status, poll_value)) => {
                let observed = poll_value["state"].as_str().unwrap_or("unknown");
                return Err(BridgeError::Dependency(format!(
                    "服务端已接受撤销，但回查状态不是 rejected（HTTP {poll_status}，state={observed}）；取消未完全生效"
                )));
            }
            Err(err) => {
                return Err(BridgeError::Dependency(format!(
                    "撤销请求已被服务端接受，但回查票据状态失败：{err:?}"
                )));
            }
        }
    }
    // 无本地 verifier（参数点名的外部票据）：reject 2xx 是服务端条件更新成功后的
    // 权威回执，不再伪造一次需要 verifier 的回查。
    Ok(())
}

/// 撤销被服务端拒绝时按状态码说实话（台账第 1 条的新契约版本）。
fn cancel_reject_failure(
    target: &QrCancelTarget,
    status: http::StatusCode,
    value: &Value,
    state: &AppState,
) -> BridgeError {
    let server_msg = value
        .get("error")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("服务端拒绝了该请求");
    let polled = target
        .verifier
        .as_deref()
        .and_then(|v| qr_fetch_state(state, &target.qr_id, v));
    let current = polled.unwrap_or_else(|| "未知".to_string());
    let context = format!(
        "票据 {} 当前状态 {current}：手机侧仍可批准这次登录，取消未生效（本地轮询也没停）",
        target.qr_id
    );
    match status.as_u16() {
        404 | 403 | 409 => BridgeError::NotImpl(format!(
            "服务端撤销面不可用（HTTP {status}：{server_msg}）——/api/qr/login/{}/reject 要求扫码者会话且票据处于 scanned；桌面创建者在未扫码阶段没有创建者撤票端点，需要手机侧操作；{context}",
            target.qr_id
        )),
        code if (500..600).contains(&code) => BridgeError::Dependency(format!(
            "服务端撤销请求失败（HTTP {status}：{server_msg}）；{context}"
        )),
        _ => BridgeError::NotImpl(format!(
            "服务端拒绝撤销（HTTP {status}：{server_msg}）；{context}"
        )),
    }
}

/// 用 verifier 轮询一次票据状态（小写）；传输/非 2xx/缺字段都返回 None，不兜状态名。
fn qr_fetch_state(state: &AppState, qr_id: &str, verifier: &str) -> Option<String> {
    let path = g02_append_query(
        &format!("/api/qr/login/{qr_id}"),
        &[("verifier", verifier.to_string())],
    );
    let (status, value) = call_platform(state, "GET", &path, None, None).ok()?;
    if !status.is_success() {
        return None;
    }
    qr_poll_state(value)
}

/// 从轮询响应取小写 state（服务端契约为 pending/scanned/approved/rejected/expired）。
fn qr_poll_state(value: Value) -> Option<String> {
    value
        .get("state")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
}

pub(crate) fn act_identity_qr_login_switch_account<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = app;
    sign_out_confirmed(app, state, core)?;
    stop_qr_poll(core);
    Ok(json!({ "revoked": true, "server_revoked": true }))
}

pub(crate) fn act_sync_range_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    if core.account().is_none() {
        return Err(BridgeError::Unauth("尚未登录".into()));
    }
    let prefs = preferences_read(state);
    let days = prefs["sync_range_days"].as_i64().unwrap_or(7);
    Ok(json!({
        "days": days,
        "incremental_default_days": 7,
        "can_view_further": days != 7,
    }))
}

pub(crate) fn act_sync_range_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    if core.account().is_none() {
        return Err(BridgeError::Unauth("尚未登录".into()));
    }
    let days = params.get("days").and_then(Value::as_i64).unwrap_or(-1);
    if ![0, 7, SYNC_RANGE_MONTH_DAYS, SYNC_RANGE_ALL_DAYS].contains(&days) {
        return Err(BridgeError::Validation("同步范围不合法".into()));
    }
    let mut prefs = preferences_read(state);
    prefs["sync_range_days"] = json!(days);
    preferences_write(app, state, prefs)
}

pub(crate) fn stop_qr_poll(core: &CoreState) {
    core.qr_poll_generation.fetch_add(1, Ordering::SeqCst);
    *core
        .qr_active
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;
}

/// 生成 PKCE code_verifier：32 随机字节 → base64url 无填充（43 字符，服务端
/// `check_verifier` 要求 43..=128 且只允许 unreserved 字符）。
fn generate_qr_verifier() -> Result<String, BridgeError> {
    let mut raw = [0u8; 32];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut raw);
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(raw))
}

/// 桌面扫码登录建票（#684 Stage 3B-2，`POST /api/qr/login` + 本地 bind）。
///
/// 流程：复用未终态活动票（凭本地 verifier 回查）→ 建票拿 qr_id/secret/qr_content
/// → 本地生成 verifier 并 `POST /api/qr/login/{id}/bind` → 落 CoreState 活动会话 →
/// 起后台轮询线程。任何一步失败都如实报错，不回假成功。
pub(crate) fn qr_create<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
) -> Result<Value, BridgeError> {
    // 已有未结束的票据：凭本地 verifier 回查，非终态直接复用（fixture 同语义）。
    if let Some(challenge) = qr_reuse_active(state, core) {
        return Ok(challenge);
    }
    // 1) 建票（公开入口；device_id/platform 仅作限流与设备登记，服务端可选）。
    let ticket = qr_create_ticket(state)?;
    // 2) 本地生成 PKCE verifier 并绑定（公开，凭一次性 secret；verifier 不出本机）。
    let verifier = qr_bind_ticket(state, &ticket.qr_id, &ticket.secret)?;
    // 3) 落本地活动会话 + 起轮询线程（代次守卫：新 create/取消让旧线程退场）。
    Ok(qr_activate_session(app, core, ticket, verifier))
}

/// 复用本地未终态活动票：凭 verifier 回查，非终态直接返回建票挑战投影；
/// 无活动票 / 回查失败 / 已终态均返回 `None`，由调用方走新建票流程。
fn qr_reuse_active(state: &AppState, core: &CoreState) -> Option<Value> {
    let active = core
        .qr_active
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()?;
    let poll_path = g02_append_query(
        &format!("/api/qr/login/{}", active.qr_id),
        &[("verifier", active.verifier.clone())],
    );
    let Ok((status, reply)) = call_platform(state, "GET", &poll_path, None, None) else {
        return None;
    };
    if !status.is_success() {
        return None;
    }
    let observed = qr_poll_state(reply)?;
    if matches!(observed.as_str(), "approved" | "rejected" | "expired") {
        return None;
    }
    Some(qr_create_challenge(&active, &observed))
}

/// `POST /api/qr/login` 建票响应里解析出的服务端票据字段；`secret` 仅用于随后的
/// 本地绑定，不落入活动会话。
struct QrCreatedTicket {
    qr_id: String,
    secret: String,
    qr_content: String,
    expires_at_ms: i64,
    poll_interval_ms: u64,
}

/// 建票并解析 qr_id/secret/qr_content/过期时间/轮询间隔；404 与非成功状态沿用
/// 既有错误文案，缺字段如实报错。
fn qr_create_ticket(state: &AppState) -> Result<QrCreatedTicket, BridgeError> {
    let (status, reply) = call_platform(
        state,
        "POST",
        "/api/qr/login",
        Some(&json!({
            "device_id": QR_DESKTOP_DEVICE_ID,
            "platform": QR_DESKTOP_PLATFORM,
        })),
        None,
    )?;
    if status == http::StatusCode::NOT_FOUND {
        return Err(BridgeError::NotImpl(
            "服务端未挂载 /api/qr/login 扫码登录路由".into(),
        ));
    }
    if !status.is_success() {
        return Err(status_error(status, reply, "/api/qr/login"));
    }
    let qr_id = reply
        .get("qr_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            reply
                .get("ticket")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .ok_or_else(|| BridgeError::Other("服务端 /api/qr/login 响应缺少 qr_id/ticket".into()))?;
    let secret = reply
        .get("secret")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| BridgeError::Other("服务端 /api/qr/login 响应缺少一次性 secret".into()))?;
    let qr_content = reply
        .get("qr_content")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("wxlike://login?qr_id={qr_id}&secret={secret}"));
    let expires_at_ms = reply
        .get("expires_at")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| wxlike_core::types::now_ms() as i64 + 120_000);
    let poll_interval_ms = reply
        .get("poll_interval_ms")
        .and_then(Value::as_u64)
        .filter(|v| *v > 0)
        .unwrap_or(QR_POLL_INTERVAL_MS);
    Ok(QrCreatedTicket {
        qr_id,
        secret,
        qr_content,
        expires_at_ms,
        poll_interval_ms,
    })
}

/// 本地生成 PKCE verifier 并 `POST /api/qr/login/{id}/bind`（凭一次性 secret；
/// verifier 不出本机）；绑定失败沿用既有状态错误，成功返回 verifier。
fn qr_bind_ticket(state: &AppState, qr_id: &str, secret: &str) -> Result<String, BridgeError> {
    let verifier = generate_qr_verifier()?;
    let bind_path = format!("/api/qr/login/{qr_id}/bind");
    let bind_body = json!({
        "secret": secret,
        "verifier": verifier,
        "device_id": QR_DESKTOP_DEVICE_ID,
        "platform": QR_DESKTOP_PLATFORM,
        "label": QR_DESKTOP_LABEL,
    });
    let (bind_status, bind_reply) =
        call_platform(state, "POST", &bind_path, Some(&bind_body), None)?;
    if !bind_status.is_success() {
        return Err(status_error(bind_status, bind_reply, &bind_path));
    }
    Ok(verifier)
}

/// 落本地活动会话并起后台轮询线程（代次守卫：新 create/取消让旧线程退场），
/// 返回 create 给前端的挑战投影。
fn qr_activate_session<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    core: &CoreState,
    ticket: QrCreatedTicket,
    verifier: String,
) -> Value {
    stop_qr_poll(core);
    let generation = core.qr_poll_generation.load(Ordering::SeqCst);
    let session = QrActiveSession {
        qr_id: ticket.qr_id.clone(),
        verifier,
        qr_content: ticket.qr_content,
        expires_at_ms: ticket.expires_at_ms,
        poll_interval_ms: ticket.poll_interval_ms,
    };
    *core
        .qr_active
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(session.clone());
    let challenge = qr_create_challenge(&session, "pending");
    spawn_qr_poll(app.clone(), session, generation, challenge.clone());
    challenge
}

/// create 返回给前端的挑战投影（字段对齐 apps/desktop-web 读取：
/// challenge_id/state/qr_content/expires_at_ms/poll_interval_ms）。
fn qr_create_challenge(session: &QrActiveSession, state: &str) -> Value {
    json!({
        "challenge_id": session.qr_id,
        "ticket": session.qr_id,
        "state": state,
        "qr_content": session.qr_content,
        "expires_at_ms": session.expires_at_ms,
        "poll_interval_ms": session.poll_interval_ms,
        "verifier_required": true,
    })
}

/// 轮询线程：先广播一次初始 `qr.state`，随后按代次守卫轮询状态机。
pub(crate) fn spawn_qr_poll<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    session: QrActiveSession,
    generation: u64,
    challenge: Value,
) {
    std::thread::spawn(move || {
        // 走 emit_core（而不是自己拼一份信封）：补发日志必须是事件流的完整真相。
        emit_core(&app, "qr.state", &session.qr_id, challenge);
        poll_qr_ticket(&app, session, generation);
    });
}

/// 后台轮询：`GET /api/qr/login/{id}?verifier=` → 小写五态；状态变化发 `qr.state`。
///
/// 代次守卫：新 create/cancel/switch_account 抬 generation，旧线程自灭。
/// `approved` 时凭 verifier 调 exchange 换 sess 并 open_session 完成登录；
/// 兑换失败不伪造会话（保留 approved，可由 `identity.qr_login.exchange` 重试）。
pub(crate) fn poll_qr_ticket<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    session: QrActiveSession,
    generation: u64,
) {
    let mut last = String::new();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(
            session.poll_interval_ms.max(QR_POLL_INTERVAL_MIN_MS),
        ));
        // Q-26：状态缺失（早期启动/装配遗漏）时退出轮询线程，绝不 panic/abort。
        let Ok(core) = app.bridge_state::<CoreState>() else {
            break;
        };
        if core.qr_poll_generation.load(Ordering::SeqCst) != generation {
            break;
        }
        let Ok(state) = app.bridge_state::<AppState>() else {
            break;
        };
        let poll_path = g02_append_query(
            &format!("/api/qr/login/{}", session.qr_id),
            &[("verifier", session.verifier.clone())],
        );
        let Ok((status, reply)) = call_platform(&*state, "GET", &poll_path, None, None) else {
            // 传输失败：下一轮重试（旧实现同样 continue），不把离线当终态。
            continue;
        };
        if !status.is_success() {
            continue;
        }
        let Some(now) = qr_poll_state(reply) else {
            continue;
        };
        if now.is_empty() || now == last {
            continue;
        }
        last = now.clone();
        emit_core(
            app,
            "qr.state",
            &session.qr_id,
            qr_state_event(&session, &now),
        );
        match now.as_str() {
            "approved" => {
                if let Err(err) = exchange_and_open_session(app, &*state, &session) {
                    // 不伪造登录：票据已 approved 但兑换/开会话失败，事件如实带错。
                    emit_core(
                        app,
                        "qr.state",
                        &session.qr_id,
                        json!({
                            "challenge_id": session.qr_id,
                            "state": "approved",
                            "exchange_failed": true,
                            "message": err.message(),
                        }),
                    );
                }
                break;
            }
            "rejected" | "expired" => break,
            // pending / scanned：继续轮询。
            _ => {}
        }
    }
}

/// 轮询状态变化事件载荷（保留前端 events-domain 读取的 challenge_id/state）。
fn qr_state_event(session: &QrActiveSession, state: &str) -> Value {
    json!({
        "challenge_id": session.qr_id,
        "ticket": session.qr_id,
        "state": state,
        "qr_content": session.qr_content,
        "expires_at_ms": session.expires_at_ms,
        "poll_interval_ms": session.poll_interval_ms,
    })
}

/// approved 后凭 verifier 兑换会话并打开桌面会话（#684 统一扫码登录收尾）。
///
/// 兑换响应的 `access_token` 写入 AppState，随后 `open_session` 走 `/api/me`、
/// 本地库与 hub；任一步失败都返回真实 BridgeError，绝不回假成功。
fn exchange_and_open_session<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    session: &QrActiveSession,
) -> Result<(), BridgeError> {
    let exchange_path = format!("/api/qr/login/{}/exchange", session.qr_id);
    let body = json!({
        "verifier": session.verifier,
        "device_id": QR_DESKTOP_DEVICE_ID,
        "platform": QR_DESKTOP_PLATFORM,
        "user_agent": format!("wxlike-desktop/{}", env!("CARGO_PKG_VERSION")),
    });
    let (status, reply) = call_platform(state, "POST", &exchange_path, Some(&body), None)?;
    if !status.is_success() {
        return Err(status_error(status, reply, &exchange_path));
    }
    let token = reply
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|t| !t.is_empty())
        .ok_or_else(|| BridgeError::Other("扫码兑换响应缺少 access_token".into()))?;
    state.set_auth_token(token);
    let core = app.bridge_state::<CoreState>()?;
    open_session(app, state, &*core)?;
    Ok(())
}

// ===== 合并自 domains/identity.inc（B1 双套域碎片收口，符号不重叠）=====

// ---------------------------------------------------------------------------
// G02 身份 / 关系设备 / 安全域桥侧处理器碎片（desktop-bridge-contract.md 第七节注册协议）。
//
// 所有权：本文件由 G02 域代理**新建**，只允许 R1 在 `core_bridge.rs` /
// `dispatch.inc` / `support_state.inc` 里登记 include、路由臂与 IMPLEMENTED；
// G02 不修改 dispatch.inc、support_state.inc、shell/**、apps/desktop-web/**。
//
// 签名与 dispatch.inc 现有 `act_*` 完全一致：
//   fn act_g02_xxx<R: tauri::Runtime>(app, state, core, req) -> Result<Value, BridgeError>
//
// 诚实口径（禁止伪造连通 / 已登录 / 加密成功）：
// * 已登录动作一律走 [`authed_json`]（会话闸门 + Bearer + 幂等键）；
// * 登录前公开动作（login/refresh/challenge/verify/qr scan/poll/exchange/refresh/
//   login.methods）走 [`g02_public_json`]，它复用 support_http 的唯一 HTTP 出口
//   `call_platform`，但**不**过 `require_session`；
// * 服务端 G02 路由（/api/login、/api/sessions、/api/devices、/api/qr/login、
//   /api/preferences、/api/account、/api/keys）由 G00/platform 挂载；未挂载时
//   404/501 经 `status_error` 如实回错，桥不折成空成功、不返回假验证码/假密钥；
// * 纯本地能力（security.privacy.evaluate 的判定在 wxlike-security::privacy，
//   而本桥 HTTP-only、不依赖 features crate）在服务端评估路由未挂载前直接
//   返回 [`BridgeError::NotImpl`] 并带原因，绝不返回编造的可见性/通知结论。
//
// 与旧 D6 桥臂的冲突（**本碎片不重复定义同名 match 臂**，避免 unreachable_patterns
// 与 catalog_drift；以下 id 已被 dispatch.inc 旧臂占用，R1 决定保留或改指向本碎片）：
//   identity.session.projection / identity.session.login / identity.session.register /
//   identity.session.logout / identity.session.restore   （session_router）
//   identity.qr_login.create / identity.qr_login.cancel / identity.qr_login.switch_account（qr_router）
//   security.lock / security.unlock                      （session_router）
// 本碎片只新增契约 identity-v1 中**尚未登记**的 id（见各分组注释）。
//
// 待 R1 注册（详见 docs/plan/identity.md「待注册」与 integration-requests/G02/）：
//   1. core_bridge.rs 在 dispatch.inc / support 辅助之后
//      `include!("core_bridge/domains/identity.inc");`；
//   2. route_for 增加：
//        `("device", _) => g02_identity_router::<R>,`
//      并把 `identity` 头的新 id（login/logout/refresh/session.list/session.revoke/
//      device.list/device.revoke/login.*/qr_login.scan|approve|reject|bind|poll|
//      exchange|refresh/preferences.patch/export.*/account.*）委托到本路由器；
//      `security` 头需把 keys.*/device.verify/privacy.evaluate 委托本路由器，
//      同时保留旧 security.lock/unlock 臂（可在 session_router 内分流或合并 match）；
//   3. IMPLEMENTED_ACTIONS / catalog_drift 登记下列 action_id 与 params/data 形状；
//   4. 锁策略：identity.* / device.* / security.* 多为敏感写，默认 Locked；
//      登录前公开动作（login/refresh/challenge/verify/qr 公开族/login.methods）
//      需在 contracts/lock-policy* 由锁策略所有者显式放行（G02 不改 lock-policy）。
//
// 说明：G02-09 账户治理（封禁/冻结/解冻/撤设备/群治理/审计）是**服务端管理面**，
// 由 G14 经 HttpPort 消费 `/api/admin/identity/*`；桌面 core_dispatch 命名空间
// 只有 identity.*/device.*/security.*，故本碎片**不**新增 admin.* 桌面动作。
// ---------------------------------------------------------------------------

/// 登录前公开出口：复用 `call_platform`（唯一 HTTP 出口），但不做会话闸门。
/// 仅用于 login/refresh/验证码/扫码轮询等尚无会话的动作；凭据仍由 Http 客户端统一挂头。
pub(crate) fn g02_public_json(
    state: &AppState,
    method: &str,
    path: &str,
    body: Option<&Value>,
    idem: Option<&str>,
) -> Result<Value, BridgeError> {
    let (status, value) = call_platform(state, method, path, body, idem)?;
    if status.is_success() {
        return Ok(value);
    }
    Err(status_error(status, value, path))
}

/// 可选布尔参数；缺省返回 None（不替调用方编默认值）。
pub(crate) fn g02_opt_bool(params: &Value, field: &str) -> Result<Option<bool>, BridgeError> {
    opt_bool_param(params, field)
}

/// 可选 i64 参数。
pub(crate) fn g02_opt_i64(params: &Value, field: &str) -> Result<Option<i64>, BridgeError> {
    match params.get(field) {
        Some(v) if !v.is_null() => v
            .as_i64()
            .map(Some)
            .ok_or_else(|| BridgeError::Validation(format!("{field} 必须是整数"))),
        _ => Ok(None),
    }
}

/// 最小百分号编码（query 值里的 token/verifier 可能含 `+ / =`，不能裸拼）。
pub(crate) fn g02_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 把 `pairs` 以 query string 追加到 path（自动处理 `?`/`&`）；空切片原样返回。
pub(crate) fn g02_append_query(path: &str, pairs: &[(&str, String)]) -> String {
    if pairs.is_empty() {
        return path.to_string();
    }
    let mut out = path.to_string();
    out.push(if path.contains('?') { '&' } else { '?' });
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        out.push_str(k);
        out.push('=');
        out.push_str(&g02_encode(v));
    }
    out
}

/// 校验必填路径 id（device_id / sid / challenge_id / job_id / user_id / peer_device）。
pub(crate) fn g02_path_id(req: &CoreRequest, field: &str) -> Result<String, BridgeError> {
    param_path_id(&req.params, field)
}
