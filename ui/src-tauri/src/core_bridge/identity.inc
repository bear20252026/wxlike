fn act_identity_session_projection<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    session_projection(state, core)
}

/// 桥内登录/注册：走类型化 HTTP 出口，传输失败直接 OFFLINE（可重试），
/// 不经过 `AppState::login/register` 的 String 兜底。2xx 但缺 `token` 是服务端
/// 契约违约（INTERNAL），绝不存空凭据；成功后原地写入当前会话 token。
fn bridge_auth_post(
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

fn act_identity_session_login<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let username = str_param("username");
    let password = str_param("password");
    if username.trim().is_empty() || password.is_empty() {
        return Err(BridgeError::Validation("账号或口令为空".into()));
    }
    let body = json!({ "name": username, "password": password });
    bridge_auth_post(state, "/api/login", &body, "登录")?;
    open_session(app, state, core)
}

fn act_identity_session_register<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let username = str_param("username");
    let password = str_param("password");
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

fn act_identity_session_logout<R: tauri::Runtime>(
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

fn act_identity_session_restore<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    ensure_local(app, state)?;
    let token = with_local(state, |s| Ok(s.kv_get("auth_token")))
        .ok()
        .flatten();
    match token {
        Some(token) if !token.is_empty() => {
            state.set_auth_token(&token);
            let result = open_session(app, state, core)?;
            // 设置过应用锁的账号，重启后先停在锁定态；restore 本身放行，
            // 因为解锁需要先把账号投影恢复出来。
            if core.lock_state().passcode_sha.is_some() {
                core.lock_state().locked = true;
            }
            Ok(result)
        }
        _ => Err(BridgeError::Unauth("没有可恢复的会话".into())),
    }
}

fn act_security_lock<R: tauri::Runtime>(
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

fn act_security_unlock<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let account = core.account();
    if account.is_none() {
        return Err(BridgeError::Unauth("会话已过期".into()));
    }
    let password = str_param("password");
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

fn act_identity_qr_login_create<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    qr_create(app, state, core)
}

fn act_identity_qr_login_cancel<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    // 台账第 1 条：只停本地轮询 ≠ 取消。手机侧在那张票的有效期内点"同意"照样能
    // 把这次已"取消"的登录做成。所以取消必须以"服务端状态确证是 REJECTED"为准。
    let ticket = qr_cancel_target(core, req)?;
    revoke_qr_ticket(state, &ticket)?;
    stop_qr_poll(core);
    let challenge = qr_challenge(&ticket, "REJECTED", &Value::Null);
    emit_core(app, "qr.state", &ticket, challenge.clone());
    Ok(json!({
        "cancelled": true,
        "server_revoked": true,
        "challenge_id": ticket,
        "state": "REJECTED",
    }))
}

/// 要撤销哪张票据：参数点名优先，其次桥内记着的那张，两处都没有就报错。
///
/// 不许对着"空票据"发撤销请求（那正是 `unwrap_or_default()` 造出来的形状）。
fn qr_cancel_target(core: &CoreState, req: &CoreRequest) -> Result<String, BridgeError> {
    for key in ["challenge_id", "ticket_id"] {
        if let Ok(id) = required_str(&req.params, key) {
            return Ok(id);
        }
    }
    core.qr_active
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| {
            BridgeError::Validation(
                "没有可取消的扫码票据：参数 challenge_id 缺失，桥内也没有进行中的票据".into(),
            )
        })
}

/// 服务端撤销一张票据并回查确证。
///
/// 服务端只有 `POST /api/qr/tickets/{id}/reject` 这一条撤销面（HTTP 臂在
/// `crates/platform/src/qr_login.rs` 的 `reject_ticket` → `decide`），而它要求
/// 调用者就是**扫码那一侧**的账号（域语义在
/// `crates/features/identity/src/qr_login.rs::decide`：票据必须处在 `scanned`
/// 且 `scanned_by == 调用者`）。回查用的 `GET /api/qr/tickets/{id}` 反过来又要
/// 求调用者是**创建者**——所以桌面这条会话只有"自己扫了自己建的票"这一种形状
/// 才有权撤销。桌面自建的票在"还没人扫"这个阶段没有任何可撤销端点，那种情况
/// 一律报错并保留本地轮询，绝不回 `cancelled: true`，因为停轮询拦不住手机点
/// "同意"。
///
/// 真正的服务端撤销需要补一个"创建者撤票"端点（已列待办，见本卡汇报）。
fn revoke_qr_ticket(state: &AppState, ticket: &str) -> Result<(), BridgeError> {
    let reject =
        state
            .http()
            .expect_json("POST", &format!("/api/qr/tickets/{ticket}/reject"), None);
    let now = qr_ticket_state(state, ticket);
    if now == "REJECTED" {
        return Ok(());
    }
    Err(revoke_failure(ticket, &now, reject))
}

/// 撤销没生效时按"服务端到底怎么答的"分档说实话（台账第 1 条）。
///
/// * 拿不到 HTTP 状态 ⇒ 请求压根没送到（链路问题）→ `OFFLINE`，可重试。
/// * 非 2xx ⇒ 服务端没挂这条路由（404）或不给这条会话撤（403/409）→
///   `NOT_IMPLEMENTED`：重新登录也变不出撤销面，手机侧仍然能批准。
/// * 2xx 但回查不是 `REJECTED` ⇒ 收了请求没做 → `DEPENDENCY_UNAVAILABLE`
///   （与登出"装了个成功其实没做"同一档）。
fn revoke_failure(ticket: &str, now: &str, reject: Result<Value, String>) -> BridgeError {
    let context = format!(
        "票据 {ticket} 当前状态 {now}：手机侧仍可批准这次登录，取消未生效（本地轮询也没停）"
    );
    let Err(err) = reject else {
        return BridgeError::Dependency(format!(
            "服务端收了撤销请求，但回查的票据状态不是 REJECTED；{context}"
        ));
    };
    match http_status(&err) {
        Some(status) => BridgeError::NotImpl(format!(
            "服务端撤销面不可用（HTTP {status}：{err}）——这条会话不是扫码那一侧的账号，\
             服务端也没有创建者撤票端点，需要手机侧操作；{context}"
        )),
        None => BridgeError::Offline(format!("撤销请求没送到服务端（{err}）；{context}")),
    }
}

/// `expect_json` 的非 2xx 错误尾巴是 `"… (NNN)"`。取不到 4xx/5xx 就说明响应
/// 根本没收到（那是链路问题，不是服务端拒绝）——两者对用户的意义完全不同：
/// 一个能重试，一个重试一万次也一样。
fn http_status(err: &str) -> Option<u16> {
    let open = err.rfind('(')? + 1;
    let close = open + err[open..].find(')')?;
    let raw: u16 = err[open..close].trim().parse().ok()?;
    (400..600).contains(&raw).then_some(raw)
}

/// 服务端记着的票据状态（查不到或缺字段都算"不可知"，不许兜成某个状态名）。
fn qr_ticket_state(state: &AppState, ticket: &str) -> String {
    state
        .http()
        .expect_json("GET", &format!("/api/qr/tickets/{ticket}"), None)
        .ok()
        .and_then(|v| v["state"].as_str().map(str::to_string))
        .unwrap_or_else(|| "UNKNOWN".into())
}

fn act_identity_qr_login_switch_account<R: tauri::Runtime>(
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

fn act_sync_range_get<R: tauri::Runtime>(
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

fn act_sync_range_set<R: tauri::Runtime>(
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

fn stop_qr_poll(core: &CoreState) {
    core.qr_poll_generation.fetch_add(1, Ordering::SeqCst);
    *core
        .qr_active
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = None;
}

fn qr_create<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
) -> Result<Value, BridgeError> {
    // 已有未结束的票据：直接复用（fixture 同语义）。
    if let Some(active) = core
        .qr_active
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
    {
        // 同上：http 守卫先落局部，别活在 if-let 条件里。
        let existing = state
            .http()
            .expect_json("GET", &format!("/api/qr/tickets/{active}"), None);
        if let Ok(reply) = existing {
            let state_str = reply["state"].as_str().unwrap_or("CREATED");
            if !matches!(state_str, "APPROVED" | "EXPIRED" | "REJECTED") {
                return Ok(qr_challenge(&active, state_str, &reply));
            }
        }
    }
    // 类型化出口：传输失败 → OFFLINE；404 = 服务端未挂 QR 路由 → NOT_IMPLEMENTED；
    // 其余非 2xx 由 status_error 按状态码分流，不再对 String 做子串猜测。
    let (status, reply) = call_platform(
        state,
        "POST",
        "/api/qr/tickets",
        Some(&json!({ "mode": "login" })),
        None,
    )?;
    if status == http::StatusCode::NOT_FOUND {
        return Err(BridgeError::NotImpl(
            "服务端未挂载 QR 登录路由（等待 G14 集成）".into(),
        ));
    }
    if !status.is_success() {
        return Err(status_error(status, reply, "/api/qr/tickets"));
    }
    let ticket = reply["ticket_id"].as_str().unwrap_or_default().to_string();
    if ticket.is_empty() {
        return Err(BridgeError::NotImpl(
            "服务端 QR 票据响应缺少 ticket_id".into(),
        ));
    }
    let challenge = qr_challenge(&ticket, "CREATED", &reply);
    // 轮询线程：票据状态变化 → qr.state 事件（代次守卫：新 create/取消让旧线程退场）。
    stop_qr_poll(core);
    let generation = core.qr_poll_generation.load(Ordering::SeqCst);
    *core
        .qr_active
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(ticket.clone());
    spawn_qr_poll(app.clone(), state, &ticket, generation, challenge.clone());
    Ok(challenge)
}
/// 轮询线程：票据状态变化 → `qr.state` 事件（代次守卫：新 create/取消让旧线程退场）。
fn spawn_qr_poll<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    state: &AppState,
    ticket: &str,
    generation: u64,
    challenge: Value,
) {
    let ticket_for_poll = ticket.to_string();
    std::thread::spawn(move || {
        // 走 emit_core（而不是自己拼一份信封）：补发日志必须是事件流的完整真相，
        // 第二条平行发射手路就是 #296 那类"目录/实现漂移"的温床。
        emit_core(&app, "qr.state", &ticket_for_poll, challenge);
        poll_qr_ticket(&app, &ticket_for_poll, generation);
    });
    // state 参数为对称签名保留（轮询线程内经 bridge_state 取用，缺失即退出）。
    let _ = state;
}

fn poll_qr_ticket<R: tauri::Runtime>(app: &tauri::AppHandle<R>, ticket: &str, generation: u64) {
    let mut last = String::new();
    loop {
        std::thread::sleep(std::time::Duration::from_millis(QR_POLL_INTERVAL_MS));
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
        let Ok(reply) = state
            .http()
            .expect_json("GET", &format!("/api/qr/tickets/{ticket}"), None)
        else {
            continue;
        };
        let now = reply["state"].as_str().unwrap_or_default().to_string();
        if now.is_empty() || now == last {
            continue;
        }
        last = now.clone();
        let payload = qr_challenge(ticket, &now, &reply);
        emit_core(app, "qr.state", ticket, payload);
        if matches!(now.as_str(), "APPROVED" | "EXPIRED" | "REJECTED") {
            break;
        }
    }
}

fn qr_challenge(ticket: &str, state: &str, reply: &Value) -> Value {
    json!({
        "challenge_id": ticket,
        "state": state,
        "payload": reply
            .get("payload")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| format!("wxlike://login/{ticket}")),
        "expires_at_ms": iso_ms(
            reply.get("expires_at_ms")
                .and_then(Value::as_i64)
                .unwrap_or_else(|| wxlike_core::types::now_ms() as i64 + 120_000)
        ),
        "account_hint": reply.get("account_hint").cloned().unwrap_or(Value::Null),
    })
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
fn g02_public_json(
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
fn g02_opt_bool(params: &Value, field: &str) -> Result<Option<bool>, BridgeError> {
    match params.get(field) {
        Some(v) if !v.is_null() => v
            .as_bool()
            .map(Some)
            .ok_or_else(|| BridgeError::Validation(format!("{field} 必须是布尔值"))),
        _ => Ok(None),
    }
}

/// 可选 i64 参数。
fn g02_opt_i64(params: &Value, field: &str) -> Result<Option<i64>, BridgeError> {
    match params.get(field) {
        Some(v) if !v.is_null() => v
            .as_i64()
            .map(Some)
            .ok_or_else(|| BridgeError::Validation(format!("{field} 必须是整数"))),
        _ => Ok(None),
    }
}

/// 最小百分号编码（query 值里的 token/verifier 可能含 `+ / =`，不能裸拼）。
fn g02_encode(s: &str) -> String {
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
fn g02_append_query(path: &str, pairs: &[(&str, String)]) -> String {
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
fn g02_path_id(req: &CoreRequest, field: &str) -> Result<String, BridgeError> {
    param_path_id(&req.params, field)
}

// ===== G02-01 账号会话与设备生命周期 ==========================================

/// 账号登录（公开）：POST /api/login。params 即契约 identity.login 载荷
/// （device_id/platform 必填，label/os_version/app_version/identity_key/audience 可选）。
fn act_g02_identity_login<R: tauri::Runtime>(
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
fn act_g02_identity_logout<R: tauri::Runtime>(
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

/// 刷新访问令牌（公开）：POST /api/sessions/refresh {refresh_token}。
/// 刷新令牌轮换/重放检测由服务端 wxlike-identity::refresh 裁决。
fn act_g02_identity_refresh<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    param_str(&req.params, "refresh_token")?;
    g02_public_json(
        state,
        "POST",
        "/api/sessions/refresh",
        Some(&req.params),
        req.idempotency_key.as_deref(),
    )
}

/// 会话列表：GET /api/sessions?include_expired=。
fn act_g02_identity_session_list<R: tauri::Runtime>(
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
fn act_g02_identity_session_revoke<R: tauri::Runtime>(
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
fn act_g02_identity_device_list<R: tauri::Runtime>(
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
fn act_g02_identity_device_revoke<R: tauri::Runtime>(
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
fn act_g02_identity_login_challenge<R: tauri::Runtime>(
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
fn act_g02_identity_login_verify<R: tauri::Runtime>(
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
fn act_g02_identity_login_methods<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    g02_public_json(state, "GET", "/api/login/methods", None, None)
}

// ===== G02-07 桌面扫码登录、手机授权与设备信任 ================================

/// 扫码上报（桌面端扫到二维码 secret，公开）：POST /api/qr/login/scan {secret}。
fn act_g02_identity_qr_scan<R: tauri::Runtime>(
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
fn act_g02_identity_qr_approve<R: tauri::Runtime>(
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
fn act_g02_identity_qr_reject<R: tauri::Runtime>(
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
fn act_g02_identity_qr_bind<R: tauri::Runtime>(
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
fn act_g02_identity_qr_poll<R: tauri::Runtime>(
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
fn act_g02_identity_qr_exchange<R: tauri::Runtime>(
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
fn act_g02_identity_qr_refresh<R: tauri::Runtime>(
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
fn act_g02_identity_preferences_patch<R: tauri::Runtime>(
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
fn act_g02_identity_export_request<R: tauri::Runtime>(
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
fn act_g02_identity_export_status<R: tauri::Runtime>(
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
fn act_g02_identity_account_jobs<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    authed_json(state, "GET", "/api/account/jobs", None, None)
}

/// 取消排队中的导出作业：POST /api/account/jobs/{job_id}/cancel。
/// 注销作业按产品设计不可取消（凭证立即撤销），服务端会如实返回冲突。
fn act_g02_identity_account_job_cancel<R: tauri::Runtime>(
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
fn act_g02_identity_account_delete<R: tauri::Runtime>(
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
fn act_g02_security_keys_publish<R: tauri::Runtime>(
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
fn act_g02_security_keys_claim<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let user_id = g02_path_id(req, "user_id")?;
    let device_id = param_str(&req.params, "device_id")?;
    let path = g02_append_query(
        &format!("/api/keys/{user_id}"),
        &[("device_id", device_id)],
    );
    authed_json(state, "GET", &path, None, None)
}

/// 轮换设备密钥：POST /api/keys/rotate {device_id,bundle,reason}。
fn act_g02_security_keys_rotate<R: tauri::Runtime>(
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
fn act_g02_security_keys_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    authed_json(state, "GET", "/api/keys", None, None)
}

/// 设备安全码验证（TOFU 比对）：POST /api/devices/{peer_device}/verify
/// {peer_user,peer_device,safety_number}。
fn act_g02_security_device_verify<R: tauri::Runtime>(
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
fn act_g02_security_privacy_evaluate<R: tauri::Runtime>(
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
fn act_g02_device_list<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    act_g02_identity_device_list(app, state, core, req)
}

/// device.revoke 别名 → 撤销设备（同 identity.device.revoke）。
fn act_g02_device_revoke<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    act_g02_identity_device_revoke(app, state, core, req)
}

/// device.verify 别名 → 安全码验证（同 security.device.verify）。
fn act_g02_device_verify<R: tauri::Runtime>(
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
fn g02_identity_router<R: tauri::Runtime>(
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
