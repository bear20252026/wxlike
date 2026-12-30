use super::*;
use crate::core_bridge::platform::{
    platform_secret_delete, platform_secret_get, platform_secret_set,
};

// support 碎片 4/6：会话流程与可判定撤销（open_session、ensure_local、
// with_local、session_is_live、sign_out_confirmed）。由 support.inc 按序 include。

/// 会话 access token 在系统钥匙串 / AEAD 加密文件后端中的逻辑键。
/// 与 `platform.secrets.*` 共用同一套 keyring + 加密文件兜底，绝不落明文 kv。
const AUTH_TOKEN_SECRET_KEY: &str = "auth_token";

/// 把会话 token 写入系统钥匙串（不可用时降级 AEAD 加密文件），并删除旧明文 kv 副本。
pub(crate) fn persist_auth_token_secure<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    token: &str,
) -> Result<(), BridgeError> {
    platform_secret_set(app, AUTH_TOKEN_SECRET_KEY, token)?;
    // 安全存储成功后删除 messages.db 里的明文 token（account 为非密资料，保留）。
    let _ = with_local(state, |store| store.kv_delete("auth_token"));
    Ok(())
}

/// 读取会话 token：优先系统钥匙串 / 加密文件；旧版本明文 kv 仅作一次性迁移回退。
pub(crate) fn load_auth_token_secure<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
) -> Option<String> {
    if let Ok(value) = platform_secret_get(app, AUTH_TOKEN_SECRET_KEY) {
        if let Some(token) = value.get("value").and_then(Value::as_str) {
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    // 旧安装升级：明文 kv 里还有 token，读出后迁移到安全存储并删除明文。
    let legacy = with_local(state, |store| Ok(store.kv_get("auth_token")))
        .ok()
        .flatten()
        .filter(|token| !token.is_empty());
    if let Some(token) = legacy {
        if platform_secret_set(app, AUTH_TOKEN_SECRET_KEY, &token).is_ok() {
            let _ = with_local(state, |store| store.kv_delete("auth_token"));
        }
        return Some(token);
    }
    None
}

/// 登出 / 换号：同时清安全存储与旧明文 kv。
pub(crate) fn clear_auth_token_secure<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
) {
    let _ = platform_secret_delete(app, AUTH_TOKEN_SECRET_KEY);
    let _ = with_local(state, |store| store.kv_delete("auth_token"));
}

// ---------------------------------------------------------------------------
// 会话流程（登录 → 本地库 → hub → 泵）
// ---------------------------------------------------------------------------

/// 打开完整会话：本地库 + TOFU + hub 连接 + 双泵。登录与恢复共用。
pub fn open_session<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
) -> Result<Value, BridgeError> {
    // 走类型化 HTTP 出口：服务端不可达时在这一层就是 OFFLINE，而不是经 String
    // 兜底落成 INTERNAL；非 2xx 由 status_error 按状态码分流。
    let me = authed_json(state, "GET", "/api/me", None, None)?;
    let user_id = me["user_id"].as_str().unwrap_or_default().to_string();
    let name = me["name"].as_str().unwrap_or_default().to_string();
    let avatar = me["avatar"].as_str().map(str::to_string);
    if user_id.is_empty() {
        return Err(BridgeError::Other("服务端未返回 user_id".into()));
    }
    // 本地库：登录即打开（消息镜像 + 出队队列 + kv 都在这一个文件）。
    // `WXLIKE_DATA_DIR` 覆盖：便携安装与 e2e 测试（同一进程多账号隔离）
    // 都需要显式指定数据目录，而不是各平台 AppData 约定路径。
    let data_dir = match std::env::var("WXLIKE_DATA_DIR") {
        Ok(dir) if !dir.is_empty() => std::path::PathBuf::from(dir),
        _ => app
            .path()
            .app_data_dir()
            .map_err(|e| BridgeError::Other(format!("取数据目录失败：{e}")))?,
    };
    if !state.local_ready() {
        state.local_open(&data_dir.join("messages.db"))?;
    }
    // 第七轮 A1：拿到 user_id 且本地库已开后、任何 core_subscribe/重启补发之前，
    // 把匿名 scope（server\n-）的水位合并进当前账号 scope。内部已兜底：库未开跳过、
    // 迁移失败只 eprintln + 记 persist failure，绝不阻断登录。
    migrate_anonymous_scope_after_login(state, core, &user_id);
    // 应用锁口令也落 kv：CoreState 是进程内存，重启后必须还能验证同一个口令。
    // 每次开会话都以磁盘为准（含“没有口令”），避免上一个账号的摘要残留。
    let saved_passcode = with_local(state, |store| Ok(store.kv_get("lock_passcode_sha")))
        .ok()
        .flatten()
        .filter(|sha| !sha.is_empty());
    core.lock_state().passcode_sha = saved_passcode;
    // 会话凭据落系统钥匙串 / AEAD 加密文件（不再明文写 messages.db kv）；
    // account 是非密资料，仍落 kv 供 restore 展示。
    if let Some(token) = state.auth_token() {
        persist_auth_token_secure(app, state, &token)?;
        let _ = with_local(state, |store| {
            store.kv_put(
                "account",
                &json!({"user_id": user_id, "name": name, "avatar": avatar}).to_string(),
            )
        });
    }
    connect_hub_best_effort(app, state, &data_dir);
    let account = json!({
        "user_id": user_id,
        "name": name,
        "avatar": avatar,
        "device_id": "desktop-tauri",
        "session_id": short_hash(state.auth_token().as_deref().unwrap_or("")),
    });
    *core.account.lock().unwrap_or_else(PoisonError::into_inner) = Some(account.clone());
    let projection = json!({ "phase": "authenticated", "account": account });
    emit_core(app, "session.state", &user_id, projection.clone());
    Ok(projection)
}

/// hub 连接（尽力而为）：`/endpoints` 给出 QUIC 端口，TOFU 固定证书后
/// 连接并起双泵；连不上不阻断登录——消息进 outbox，重连后由泵补发。
///
/// 死锁备忘：`state.http()` 的临时 MutexGuard 不能活在 if-let 条件里，
/// 否则后面 `auth_token()` 再锁同一把锁就是自己跟自己死锁（审计 R5 实锤）。
pub fn connect_hub_best_effort<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    data_dir: &std::path::Path,
) {
    let endpoints_quic = state
        .http()
        .expect_json("GET", "/endpoints", None)
        .ok()
        .and_then(|v| v["quic"].as_str().map(str::to_string));
    let Some(quic) = endpoints_quic else {
        return;
    };
    let pins = data_dir.join("tofu-pins.json");
    if state
        .connect_hub(&quic, &state.auth_token().unwrap_or_default(), &pins)
        .is_ok()
    {
        state.start_outbox_pump();
        // 收包泵自带代次守卫：重复登录/重连不会叠出双泵。
        let _ = state.start_recv_pump(app.clone());
    }
}

pub fn short_hash(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    hex::encode(&digest[..6])
}

pub fn short_hash_full(input: &str) -> String {
    hex::encode(Sha256::digest(input.as_bytes()))
}

/// 应用锁口令：Argon2id + 随机盐，PHC 字符串（含参数/盐）直接落库。
pub fn hash_passcode(passcode: &str) -> Result<String, BridgeError> {
    use argon2::PasswordHasher as _;
    // argon2 0.6 / password-hash 0.6：hash_password 不再接收 SaltString，
    // 由库用系统安全随机源自动生成推荐长度（16 字节）的盐并写入 PHC 字符串。
    argon2::Argon2::default()
        .hash_password(passcode.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|e| BridgeError::Other(format!("应用锁口令哈希失败：{e}")))
}

/// 校验口令；兼容旧版本已经落库的裸 SHA-256（下次改口令会升级成 Argon2id）。
pub fn verify_passcode(passcode: &str, stored: &str) -> bool {
    if stored.starts_with("$argon2") {
        use argon2::PasswordVerifier as _;
        let Ok(parsed) = argon2::PasswordHash::new(stored) else {
            return false;
        };
        return argon2::Argon2::default()
            .verify_password(passcode.as_bytes(), &parsed)
            .is_ok();
    }
    short_hash_full(passcode) == stored
}

/// 确保本地库已打开（restore/凭据读取的前置条件；重启后第一个被调用的
/// action 往往是 restore，此时还没人开过库）。
pub fn ensure_local<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
) -> Result<(), BridgeError> {
    if state.local_ready() {
        return Ok(());
    }
    let data_dir = match std::env::var("WXLIKE_DATA_DIR") {
        Ok(dir) if !dir.is_empty() => std::path::PathBuf::from(dir),
        _ => app
            .path()
            .app_data_dir()
            .map_err(|e| BridgeError::Other(format!("取数据目录失败：{e}")))?,
    };
    state
        .local_open(&data_dir.join("messages.db"))
        .map_err(BridgeError::Other)?;
    // 首次开库（登录/restore）：把进程内 event_seq 抬到持久水位之上，并按保留策略清理。
    after_local_open_maintenance(app);
    Ok(())
}

pub fn with_local<T>(
    state: &AppState,
    f: impl FnOnce(&LocalStore) -> anyhow::Result<T>,
) -> Result<T, BridgeError> {
    let slot = state.local_arc();
    let guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
    match guard.as_ref() {
        Some(store) => f(store).map_err(|e| BridgeError::Other(format!("本地库操作失败：{e:#}"))),
        None => Err(BridgeError::Other("本地库未打开（先登录）".into())),
    }
}

// ---------------------------------------------------------------------------
// 可判定的撤销（#293 台账 1/2/3 条共用）
// ---------------------------------------------------------------------------

/// 必填字符串参数：缺失或空白**一律报错**。
///
/// 台账第 3 条的成因就是 `params.get(key).and_then(Value::as_str)
/// .unwrap_or_default()`：参数没给时拿到空串，`remove("")` 必然落空，
/// 返回值却照样是 `cancelled: true`。缺参数是调用方的错，要如实拒绝，
/// 不许造一个"看着像参数"的值往下传。
pub fn required_str(params: &Value, key: &str) -> Result<String, BridgeError> {
    let raw = params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| BridgeError::Validation(format!("缺少参数 {key}")))?;
    let value = raw.trim();
    if value.is_empty() {
        return Err(BridgeError::Validation(format!("参数 {key} 不能为空")));
    }
    Ok(value.to_string())
}

/// 拿一张凭据真打一次需要鉴权的端点：`Ok(true)` = 服务端仍然认它；
/// `Ok(false)` = 服务端已应答但凭据不被接受（401/403/…，按"不 live"处理，
/// 保持旧 `is_ok()` 只认 2xx 的语义）；`Err(Offline)` = 链路不通，**不能**当成
/// "已撤销"，否则会在没确认撤销时偷偷清掉本地会话。
///
/// 这是"撤销到底生效没有"的唯一判据：`/api/logout` 回 2xx 只说明服务端收到了
/// 请求，不说明那行会话真的删了。用独立的 `Http` 探，避免动当前会话的凭据槽。
pub fn session_is_live(state: &AppState, token: &str) -> Result<bool, BridgeError> {
    let mut probe = Http::new(state.http_base());
    probe.token = Some(token.to_string());
    // 类型化探测：传输失败在这一层就是 `ureq::Error`，直接归 OFFLINE。
    let resp = match probe.req("GET", "/api/me").call() {
        Ok(resp) => resp,
        Err(err) => return Err(bridge_transport_error(&err, "GET", "/api/me")),
    };
    Ok(resp.status().is_success())
}

/// 服务端登出 + 回查确证：只有"服务端确实不再认这张凭据"才算成功。
///
/// 撤销没生效时**不清本地**：把一张仍然生效的凭据从本地抹掉，等于让人
/// 连重试撤销的机会都没有（只剩"以为退出了"的假象）。
///
/// 这里直接走类型化 `state.http()` 出口（而不是 `AppState::logout()`）：后者在
/// 2xx 时顺手把本地 token 清了，而"2xx"恰恰是本项目要怀疑的那一步（收了请求
/// ≠ 撤了会话）；类型化出口还能把传输失败在产生层归成 OFFLINE。
/// 清本地由 [`sign_out_confirmed`] 在确证之后统一做。
pub fn revoke_session_on_server(state: &AppState, token: &str) -> Result<(), BridgeError> {
    // 走类型化 HTTP 出口：连接被拒/DNS/超时在这一层就是 `ureq::Error` 传输变体，
    // 直接归 OFFLINE（可重试），不经过 String 兜底，也不做子串猜测。
    let guard = state.http();
    let logout = guard.req_write("POST", "/api/logout").send_empty();
    let mut resp = match logout {
        Ok(resp) => resp,
        Err(err) => return Err(bridge_transport_error(&err, "POST", "/api/logout")),
    };
    let status = resp.status();
    let value = reply_json(&mut resp);
    // 401 = 服务端早就不认这张票了，等同已撤销（否则人会被锁在退不出的会话里）；
    // 其余非 2xx 按状态码显式分流（403/404/5xx 等），不再一律折成 INTERNAL。
    if status != ::http::StatusCode::UNAUTHORIZED && !status.is_success() {
        return Err(status_error(status, value, "/api/logout"));
    }
    drop(guard);
    if session_is_live(state, token)? {
        return Err(BridgeError::Dependency(
            "服务端登出没有生效：旧凭据仍能调 /api/me，本地会话保持不变".into(),
        ));
    }
    Ok(())
}

/// 当前会话凭据 + 服务端登出确证；没有凭据时如实报错（没什么可撤销）。
pub fn sign_out_confirmed<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
) -> Result<(), BridgeError> {
    match state.auth_token() {
        Some(token) => revoke_session_on_server(state, &token)?,
        None => {
            return Err(BridgeError::Unauth(
                "当前没有已登录的会话，没有凭据可撤销".into(),
            ))
        }
    }
    // 必须在 core.clear_account() 之前捕获账号：clear_account 会清空内存投影，
    // 之后只能退化为全清。账号已知 → 清该账号全部 scope；未知 → 全清。
    let account_user_id = core.account_user_id();
    state.set_http_token(None);
    core.clear_account();
    // 安全存储里的凭据与旧明文 kv 都要抹掉，否则 restore 会把这张已撤销的票再捡回来；
    // 应用锁口令摘要同样不能留给下一个账号。
    clear_auth_token_secure(app, state);
    let _ = with_local(state, |s| {
        s.kv_delete("account")?;
        s.kv_delete("lock_passcode_sha")
    });
    // 退出登录/换号是会话边界：清该账号在所有服务器上的持久事件水位，
    // 下一个账号/服务器不能续上旧会话的事件流；账号未知才退化为全清。
    // security.lock 不走这里（锁不清）。
    clear_account_persisted_scopes(app, account_user_id.as_deref());
    emit_core(
        app,
        "session.state",
        "session",
        json!({ "phase": "signed_out" }),
    );
    Ok(())
}
