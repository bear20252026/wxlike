use super::super::*;

// ===== G02-01 账号会话与设备生命周期 ==========================================

/// 账号登录（公开）：POST /api/login。params 即契约 identity.login 载荷
/// （device_id/platform 必填，label/os_version/app_version/identity_key/audience 可选）。
pub(crate) fn act_g02_identity_login<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "device_id")?;
    param_str(&req.params, "platform")?;
    g02_public_json(
        state,
        "POST",
        "/api/login",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 登出（当前会话）：POST /api/sessions/{sid}/revoke。
/// 契约 identity.logout 要求 sid；服务端撤销该会话与刷新链。
pub(crate) fn act_g02_identity_logout<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let sid = g02_path_id(req, "sid")?;
    authed_json(
        state,
        "POST",
        &format!("/api/sessions/{sid}/revoke"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 续期响应经共享端侧内核 `refresh_kernel::decide_refresh` 校验：
/// 回包缺 access/refresh 令牌时按"已轮换但响应损坏"拒绝，不把空成功透给前端。
///
/// `status` 必须是真实 HTTP 状态码（401/429/5xx 由内核区分终态/可重试），
/// 不能硬编码 200——否则错误状态体会被当成成功响应走 Success 判定。
fn validate_refresh_reply(status: u16, value: Value) -> Result<Value, BridgeError> {
    use wxlike_client_core::refresh_kernel::{decide_refresh, RefreshReply};
    match decide_refresh(status, &value) {
        RefreshReply::Success { .. } => Ok(value),
        _ => Err(BridgeError::Dependency(
            "续期响应缺少可用的 access_token/refresh_token，请稍后重试".into(),
        )),
    }
}

/// 刷新访问令牌（公开）：POST /api/sessions/refresh {refresh_token}。
/// 刷新令牌轮换/重放检测由服务端 wxlike-identity::refresh 裁决；
/// 成功响应形状由共享端侧内核 `refresh_kernel` 校验（与移动端 FFI 同一口径）。
pub(crate) fn act_g02_identity_refresh<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "refresh_token")?;
    // 直接走 call_platform 保留真实状态码：非 2xx 先按状态分流，再用真实 status 校验。
    let (status, value) = call_platform(
        state,
        "POST",
        "/api/sessions/refresh",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )?;
    if !status.is_success() {
        return Err(status_error(status, value, "/api/sessions/refresh"));
    }
    validate_refresh_reply(status.as_u16(), value)
}

/// 会话列表：GET /api/sessions?include_expired=。
pub(crate) fn act_g02_identity_session_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let mut pairs = Vec::new();
    if let Some(v) = g02_opt_bool(&req.params, "include_expired")? {
        pairs.push(("include_expired", v.to_string()));
    }
    let path = g02_append_query("/api/sessions", &pairs);
    authed_json(state, "GET", &path, None, None)
}

/// 撤销指定会话（需 step-up）：POST /api/sessions/{sid}/revoke。
/// 契约 identity.session.revoke：step_up_purpose 恒为 "device.revoke"。
pub(crate) fn act_g02_identity_session_revoke<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let sid = g02_path_id(req, "sid")?;
    param_str(&req.params, "step_up_purpose")?;
    authed_json(
        state,
        "POST",
        &format!("/api/sessions/{sid}/revoke"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 设备列表：GET /api/devices?include_revoked=。
pub(crate) fn act_g02_identity_device_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let mut pairs = Vec::new();
    if let Some(v) = g02_opt_bool(&req.params, "include_revoked")? {
        pairs.push(("include_revoked", v.to_string()));
    }
    let path = g02_append_query("/api/devices", &pairs);
    authed_json(state, "GET", &path, None, None)
}

/// 撤销/信任设备（需 step-up）：POST /api/devices/{device_id}/revoke。
/// 契约 identity.device.revoke：step_up_purpose 恒为 "device.revoke"。
pub(crate) fn act_g02_identity_device_revoke<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let device_id = g02_path_id(req, "device_id")?;
    param_str(&req.params, "step_up_purpose")?;
    authed_json(
        state,
        "POST",
        &format!("/api/devices/{device_id}/revoke"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

// ===== G02-06 手机号验证码 / 登录方式 / 协议同意 ==============================

/// 发送登录验证码（公开）：POST /api/login/challenge。
/// 服务端先过限速再调 SMS 通道；未接入短信供应商时服务端返回 501/NOT_IMPLEMENTED，
/// 桥原样上抛，**不回显验证码、不伪造"已发送"**（域侧 fail-closed 适配器见
/// wxlike-identity::sms_channel::UnconfiguredSmsSender）。
pub(crate) fn act_g02_identity_login_challenge<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "phone")?;
    param_str(&req.params, "purpose")?;
    g02_public_json(
        state,
        "POST",
        "/api/login/challenge",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 校验验证码并签发会话（公开）：POST /api/login/verify。
/// 成功后由服务端完成 session::open + consent::record（协议同意版本化留痕）。
pub(crate) fn act_g02_identity_login_verify<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "challenge_id")?;
    param_str(&req.params, "code")?;
    g02_public_json(
        state,
        "POST",
        "/api/login/verify",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 登录方式清单（公开，供登录页渲染）：GET /api/login/methods。
/// 返回当前构建/该账号可用的登录方式（密码/短信/扫码等）；服务端未挂载时如实报错。
pub(crate) fn act_g02_identity_login_methods<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    g02_public_json(state, "GET", "/api/login/methods", None, None)
}

// ===== G02-07 桌面扫码登录、手机授权与设备信任 ================================

/// 扫码上报（桌面端扫到二维码 secret，公开）：POST /api/qr/login/scan {secret}。
pub(crate) fn act_g02_identity_qr_scan<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "secret")?;
    g02_public_json(
        state,
        "POST",
        "/api/qr/login/scan",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 手机端授权（已登录手机会话）：POST /api/qr/login/{challenge_id}/approve。
pub(crate) fn act_g02_identity_qr_approve<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let challenge_id = g02_path_id(req, "challenge_id")?;
    authed_json(
        state,
        "POST",
        &format!("/api/qr/login/{challenge_id}/approve"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 手机端拒绝（已登录手机会话）：POST /api/qr/login/{challenge_id}/reject。
pub(crate) fn act_g02_identity_qr_reject<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let challenge_id = g02_path_id(req, "challenge_id")?;
    authed_json(
        state,
        "POST",
        &format!("/api/qr/login/{challenge_id}/reject"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 授权后绑定桌面设备信任（手机端，需 step-up/设备信息）：
/// POST /api/qr/login/{challenge_id}/bind {verifier,device_id,platform,label,ip_hint}。
pub(crate) fn act_g02_identity_qr_bind<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let challenge_id = g02_path_id(req, "challenge_id")?;
    param_str(&req.params, "verifier")?;
    param_str(&req.params, "device_id")?;
    param_str(&req.params, "platform")?;
    authed_json(
        state,
        "POST",
        &format!("/api/qr/login/{challenge_id}/bind"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 桌面端轮询扫码状态（公开，凭 verifier 令牌）：
/// GET /api/qr/login/{challenge_id}?verifier=。
pub(crate) fn act_g02_identity_qr_poll<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let challenge_id = g02_path_id(req, "challenge_id")?;
    let verifier = param_str(&req.params, "verifier")?;
    let path = g02_append_query(
        &format!("/api/qr/login/{challenge_id}"),
        &[("verifier", verifier)],
    );
    g02_public_json(state, "GET", &path, None, None)
}

/// 桌面端用 verifier 换取会话（公开）：POST /api/qr/login/{challenge_id}/exchange。
pub(crate) fn act_g02_identity_qr_exchange<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let challenge_id = g02_path_id(req, "challenge_id")?;
    param_str(&req.params, "verifier")?;
    g02_public_json(
        state,
        "POST",
        &format!("/api/qr/login/{challenge_id}/exchange"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 桌面端刷新扫码挑战（公开，凭 verifier）：POST /api/qr/login/{challenge_id}/refresh。
pub(crate) fn act_g02_identity_qr_refresh<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let challenge_id = g02_path_id(req, "challenge_id")?;
    param_str(&req.params, "verifier")?;
    g02_public_json(
        state,
        "POST",
        &format!("/api/qr/login/{challenge_id}/refresh"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

// ===== G02-05 设置、账户数据生命周期与通知偏好 ===============================

/// 服务端偏好字段级补丁：PATCH /api/preferences {values:{...}}。
/// 封闭键集合与 seq 同步由 wxlike-identity::preferences 裁决。
pub(crate) fn act_g02_identity_preferences_patch<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let values = req
        .params
        .get("values")
        .filter(|v| v.is_object())
        .cloned()
        .ok_or_else(|| missing_param("values"))?;
    let body = json!({ "values": values });
    authed_json(
        state,
        "PATCH",
        "/api/preferences",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 申请账户数据导出（需 step-up）：POST /api/account/export {step_up_purpose}。
pub(crate) fn act_g02_identity_export_request<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "step_up_purpose")?;
    authed_json(
        state,
        "POST",
        "/api/account/export",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 导出作业状态：GET /api/account/export/{job_id}。
pub(crate) fn act_g02_identity_export_status<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let job_id = g02_path_id(req, "job_id")?;
    authed_json(
        state,
        "GET",
        &format!("/api/account/export/{job_id}"),
        None,
        None,
    )
}

/// 账户作业列表（导出/注销）：GET /api/account/jobs。
pub(crate) fn act_g02_identity_account_jobs<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    authed_json(state, "GET", "/api/account/jobs", None, None)
}

/// 取消排队中的导出作业：POST /api/account/jobs/{job_id}/cancel。
/// 注销作业按产品设计不可取消（凭证立即撤销），服务端会如实返回冲突。
pub(crate) fn act_g02_identity_account_job_cancel<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let job_id = g02_path_id(req, "job_id")?;
    authed_json(
        state,
        "POST",
        &format!("/api/account/jobs/{job_id}/cancel"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 申请注销账户（需 step-up）：POST /api/account/delete {step_up_purpose}。
/// 服务端先撤销全部会话/刷新链/step-up，再落 users.deleted_at 并分域异步清理；
/// 注销不可撤销（见 docs/plan/identity.md G02-05 口径）。
pub(crate) fn act_g02_identity_account_delete<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "step_up_purpose")?;
    authed_json(
        state,
        "POST",
        "/api/account/delete",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

// ===== G02-03 多设备 E2EE 密钥分发与设备验证 =================================

/// 发布设备预密钥包：POST /api/keys {device_id,bundle}。
/// 服务端只见公钥/密文；轮换走 keys.rotate，不允许静默替换身份密钥。
pub(crate) fn act_g02_security_keys_publish<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "device_id")?;
    if req.params.get("bundle").is_none() {
        return Err(missing_param("bundle"));
    }
    authed_json(
        state,
        "POST",
        "/api/keys",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 领取对端设备预密钥包：GET /api/keys/{user_id}?device_id=。
/// 契约 keys.claim 需 user_id + device_id；device_id 作为 query 透传。
pub(crate) fn act_g02_security_keys_claim<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let user_id = g02_path_id(req, "user_id")?;
    let device_id = param_str(&req.params, "device_id")?;
    let path = g02_append_query(&format!("/api/keys/{user_id}"), &[("device_id", device_id)]);
    authed_json(state, "GET", &path, None, None)
}

/// 轮换设备密钥：POST /api/keys/rotate {device_id,bundle,reason}。
pub(crate) fn act_g02_security_keys_rotate<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "device_id")?;
    param_str(&req.params, "reason")?;
    if req.params.get("bundle").is_none() {
        return Err(missing_param("bundle"));
    }
    authed_json(
        state,
        "POST",
        "/api/keys/rotate",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 列出本设备/用户密钥：GET /api/keys。
pub(crate) fn act_g02_security_keys_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    authed_json(state, "GET", "/api/keys", None, None)
}

/// 设备安全码验证（TOFU 比对）：POST /api/devices/{peer_device}/verify
/// {peer_user,peer_device,safety_number}。
pub(crate) fn act_g02_security_device_verify<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let peer_device = g02_path_id(req, "peer_device")?;
    param_str(&req.params, "peer_user")?;
    param_str(&req.params, "safety_number")?;
    authed_json(
        state,
        "POST",
        &format!("/api/devices/{peer_device}/verify"),
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 隐私策略评估（本地判定）：契约 security.privacy.evaluate。
///
/// 判定规则在 `wxlike-security::privacy`（纯函数：拉黑优先、陌生人有限资料、
/// 陌生人消息开关、已读回执、通知硬关/免打扰/预览）。但桌面桥是 HTTP-only
/// （ui/src-tauri 仅依赖 wxlike-core，不依赖 features crate），且服务端暂无
/// /api/privacy/evaluate 路由；在服务端评估端点或桥内本地规则通道就绪前，
/// 明确 NOT_IMPLEMENTED，**不返回编造的可见性/通知结论**。
pub(crate) fn act_g02_security_privacy_evaluate<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let viewer = req.params.get("viewer");
    let prefs = req.params.get("prefs");
    if viewer.is_none() || prefs.is_none() {
        return Err(missing_param("viewer/prefs"));
    }
    Err(BridgeError::NotImpl(
        "security.privacy.evaluate：隐私判定规则位于 wxlike-security::privacy（纯函数），\
         桌面桥 HTTP-only 未链接 features crate，且服务端 /api/privacy/evaluate 尚未挂载；\
         待 G00 挂载评估端点或 R1 接入本地规则通道后实现，当前不返回伪造判定"
            .to_string(),
    ))
}

// ===== device.* 命名空间别名（任务要求 device.* 处理器） =====================

/// device.list 别名 → 设备列表（同 identity.device.list）。
pub(crate) fn act_g02_device_list<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    act_g02_identity_device_list(app, state, core, req)
}

/// device.revoke 别名 → 撤销设备（同 identity.device.revoke）。
pub(crate) fn act_g02_device_revoke<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    act_g02_identity_device_revoke(app, state, core, req)
}

/// device.verify 别名 → 安全码验证（同 security.device.verify）。
pub(crate) fn act_g02_device_verify<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    act_g02_security_device_verify(app, state, core, req)
}

/// G02 identity/device/security 域总路由。R1 可在 `route_for` 增加
/// `("device", _) => g02_identity_router::<R>`，并把 identity/security 头的
/// 新 id 委托到这里（旧 id 仍由 session_router/qr_router 处理，勿重复登记）。
pub(crate) fn g02_identity_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        // G02-01 会话与设备
        "identity.login" => act_g02_identity_login(app, state, core, req),
        "identity.logout" => act_g02_identity_logout(app, state, core, req),
        "identity.refresh" => act_g02_identity_refresh(app, state, core, req),
        "identity.session.list" => act_g02_identity_session_list(app, state, core, req),
        "identity.session.revoke" => act_g02_identity_session_revoke(app, state, core, req),
        "identity.device.list" => act_g02_identity_device_list(app, state, core, req),
        "identity.device.revoke" => act_g02_identity_device_revoke(app, state, core, req),
        // G02-06 验证码 / 登录方式
        "identity.login.challenge" => act_g02_identity_login_challenge(app, state, core, req),
        "identity.login.verify" => act_g02_identity_login_verify(app, state, core, req),
        "identity.login.methods" => act_g02_identity_login_methods(app, state, core, req),
        // G02-07 扫码登录
        "identity.qr_login.scan" => act_g02_identity_qr_scan(app, state, core, req),
        "identity.qr_login.approve" => act_g02_identity_qr_approve(app, state, core, req),
        "identity.qr_login.reject" => act_g02_identity_qr_reject(app, state, core, req),
        "identity.qr_login.bind" => act_g02_identity_qr_bind(app, state, core, req),
        "identity.qr_login.poll" => act_g02_identity_qr_poll(app, state, core, req),
        "identity.qr_login.exchange" => act_g02_identity_qr_exchange(app, state, core, req),
        "identity.qr_login.refresh" => act_g02_identity_qr_refresh(app, state, core, req),
        // G02-05 设置与数据生命周期
        "identity.preferences.patch" => act_g02_identity_preferences_patch(app, state, core, req),
        "identity.export.request" => act_g02_identity_export_request(app, state, core, req),
        "identity.export.status" => act_g02_identity_export_status(app, state, core, req),
        "identity.account.jobs" => act_g02_identity_account_jobs(app, state, core, req),
        "identity.account.job.cancel" => act_g02_identity_account_job_cancel(app, state, core, req),
        "identity.account.delete" => act_g02_identity_account_delete(app, state, core, req),
        // G02-03 密钥分发与设备验证
        "security.keys.publish" => act_g02_security_keys_publish(app, state, core, req),
        "security.keys.claim" => act_g02_security_keys_claim(app, state, core, req),
        "security.keys.rotate" => act_g02_security_keys_rotate(app, state, core, req),
        "security.keys.list" => act_g02_security_keys_list(app, state, core, req),
        "security.device.verify" => act_g02_security_device_verify(app, state, core, req),
        "security.privacy.evaluate" => act_g02_security_privacy_evaluate(app, state, core, req),
        // device.* 别名
        "device.list" => act_g02_device_list(app, state, core, req),
        "device.revoke" => act_g02_device_revoke(app, state, core, req),
        "device.verify" => act_g02_device_verify(app, state, core, req),
        _ => Err(BridgeError::NotImpl(format!(
            "g02 identity 碎片未登记 action：{}（需 R1 在 dispatch 路由臂/IMPLEMENTED 注册）",
            req.action_id
        ))),
    }
}

#[cfg(test)]
mod refresh_reply_tests {
    use super::*;

    #[test]
    fn refresh_success_response_must_carry_token_pair() {
        let ok = validate_refresh_reply(
            200,
            json!({
                "token": "new-access",
                "refresh_token": "new-refresh",
                "expires_at": 1_900_000_000_000_i64
            }),
        );
        assert!(ok.is_ok(), "token/refresh_token 完整应通过：{ok:?}");
        // `access_token` 别名同样接受（共享内核 decide_refresh 的两套字段名）。
        assert!(validate_refresh_reply(
            200,
            json!({
                "access_token": "a", "refresh_token": "r"
            })
        )
        .is_ok());
        // 2xx 但缺令牌对：按轮换响应损坏拒绝，不把空成功透给前端。
        assert!(validate_refresh_reply(200, json!({"ok": true})).is_err());
        assert!(validate_refresh_reply(200, json!({"token": "", "refresh_token": "r"})).is_err());
    }
}
