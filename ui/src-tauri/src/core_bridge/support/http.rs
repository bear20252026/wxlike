use super::*;

// support 碎片 5/6：平台 HTTP 出口（Route 签名、require_session、
// authed_json/call_platform/status_error）。由 support.inc 按序 include。

// ---------------------------------------------------------------------------
// dispatch：全部已登记 action 的总入口
// ---------------------------------------------------------------------------

/// 域路由入口的统一签名（四个参数就是 `act_*` 的那四个）。
pub type Route<R> =
    fn(&tauri::AppHandle<R>, &AppState, &CoreState, &CoreRequest) -> Result<Value, BridgeError>;

/// 账本一页的默认条数与上限（与服务端 `LEDGER_DEFAULT_LIMIT` / `clamp(1, 200)`
/// 同口径；这里重复一次是为了把超限的请求先削平，别让服务端报 400）。
pub const LEDGER_DEFAULT_LIMIT: i64 = 50;
pub const LEDGER_MAX_LIMIT: i64 = 200;
/// 进 URL 路径的 id 允许的最长长度（服务端生成的 id 远小于此，超限即畸形请求）。
pub const PATH_ID_MAX: usize = 128;
/// 钱包币种：服务端只有虚拟零钱账户，账本金额一律**整数分**。
pub const WALLET_CURRENCY: &str = "CNY";
/// 非白名单 HTTP 状态码（400/401/403/404/409/429/500/502 等常见码由质量门豁免，
/// 这里只为 match 臂里出现的协议码命名，避免裸数字被计为魔法数字）。
const HTTP_PAYLOAD_TOO_LARGE: u16 = 413;
const HTTP_GONE: u16 = 410;
const HTTP_NOT_IMPLEMENTED: u16 = 501;

/// 会话闸门：**没登录就一个字节都不发**（#293 的核心要求）。
///
/// 拦在发请求之前，是为了让"未登录"稳定报 `UNAUTHENTICATED`，而不是拿一个不带
/// 凭据的请求去换服务端的 401——断网时那条路还会退化成 `OFFLINE`，UI 更加猜不到
/// 是会话没了。也绝不许"没登录就返回空账本"：那是把没有会话伪装成没有数据。
pub fn require_session(state: &AppState) -> Result<(), BridgeError> {
    if state.auth_token().is_some() {
        return Ok(());
    }
    Err(BridgeError::Unauth(
        "尚未登录：钱包数据只经认证的 Rust 核心会话读取".into(),
    ))
}

/// 桥内**唯一**允许直连平台的出口（`wallet` 域用它；其余域逐步收拢到这里）。
///
/// * 凭据：base URL 与 Bearer 都在 [`AppState`] 的那一份 `Http` 里，由
///   `wxlike-client` 统一挂头。token 的值不经过这个函数，也不会出现在任何
///   action 的返回值里（`tests/bridge_wallet_auth.rs` 逐条验）；
/// * 幂等：`idem` 有值就转成 `Idempotency-Key`（重试只落一笔），没值就**不发**
///   这个头——绝不替调用方编一个键，那会让服务端把两笔不同的操作认成同一笔；
/// * 失败：非 2xx 一律按状态码如实报错（见 [`status_error`]），不折成
///   `{"data": null}` 那种"看着像成功"的空载荷。
pub fn authed_json(
    state: &AppState,
    method: &str,
    path: &str,
    body: Option<&Value>,
    idem: Option<&str>,
) -> Result<Value, BridgeError> {
    require_session(state)?;
    let read = matches!(method, "GET" | "DELETE");
    if !read && !matches!(method, "POST" | "PUT" | "PATCH") {
        return Err(BridgeError::Other(format!("core 桥不支持的方法：{method}")));
    }
    if read && body.is_some() {
        return Err(BridgeError::Validation("读方法不该带 body".into()));
    }
    let (status, value) = call_platform(state, method, path, body, idem)?;
    if status.is_success() {
        return Ok(value);
    }
    Err(status_error(status, value, path))
}

/// 桥内类型化的当前用户 id：走 [`authed_json`] 的 `GET /api/me` 出口，在**产生层**
/// 按真实 HTTP 状态码分类（401 → `UNAUTHENTICATED`、403 → `FORBIDDEN`、
/// 429 → `RATE_LIMITED`…）。
///
/// 不能用 `AppState::user_id()`：它内部走 `expect_json` 返回 `Result<_, String>`，
/// 服务端 401 时状态码只被拼进消息尾巴 `"invalid or expired token (401)"`，再经
/// 确定性 `From<String> → Other` 兜底成 `INTERNAL`，凭据失效/被踢下线时 UI 无法据此
/// 引导重新登录（PR #497 第三轮红测 `conversations_list_unauthenticated_after_credential_revoked`）。
pub fn current_user_id(state: &AppState) -> Result<String, BridgeError> {
    let me = authed_json(state, "GET", "/api/me", None, None)?;
    Ok(me["user_id"].as_str().unwrap_or_default().to_string())
}

/// 把请求发出去并把响应体读成 JSON。传输层失败（连不上/超时/DNS）折成
/// `OFFLINE`；HTTP 状态码原样带回去，由 [`status_error`] 分流——那里不再
/// 靠"错误文案里有没有 401 这几个字"猜状态。
pub fn call_platform(
    state: &AppState,
    method: &str,
    path: &str,
    body: Option<&Value>,
    idem: Option<&str>,
) -> Result<(::http::StatusCode, Value), BridgeError> {
    let guard = state.http();
    let got = if matches!(method, "GET" | "DELETE") {
        guard.req(method, path).call()
    } else {
        platform_write(&guard, method, path, body, idem)
    };
    let mut resp = got.map_err(|err| bridge_transport_error(&err, method, path))?;
    let status = resp.status();
    Ok((status, reply_json(&mut resp)))
}

/// 类型化传输错误 → `OFFLINE`（可重试）。
///
/// 只在仍持有 `ureq::Error` 的出口调用（`state.http().req(..).call()` /
/// `req_write(..).send_*()`）。client 已把 4xx/5xx 配成 `Ok(Response)`
/// （`http_status_as_error(false)`），所以 `Err` 基本只来自传输层：连接被拒、
/// DNS、超时、TLS、重置。这里按 **`ureq::Error` 变体**分类，不做字符串子串猜测；
/// 未知变体保守归 `Other`（INTERNAL），不把没把握的错误伪装成离线。
///
/// 面向界面的 message 用稳定文案，只保留路径级定位（`METHOD path`，不含
/// host/端口），不把 OS 原始错误/完整 URL 透给 webview；排障细节由调用方在
/// 服务端日志留存。
pub fn bridge_transport_error(err: &ureq::Error, method: &str, path: &str) -> BridgeError {
    match err {
        ureq::Error::Timeout(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::Io(_) => BridgeError::Offline(format!(
            "{method} {path}: 传输失败：服务端当前不可达，请检查网络后重试"
        )),
        other => BridgeError::Other(format!("{method} {path}: 请求失败：{other}")),
    }
}

/// 写请求（POST/PUT）：带幂等键（有的话），body 缺省时发空体——
/// 服务端的 `…/claim` 就不看 body，但 POST 无体才是合法形状（GET 才有 typestate 区分）。
pub fn platform_write(
    client: &Http,
    method: &str,
    path: &str,
    body: Option<&Value>,
    idem: Option<&str>,
) -> Result<::http::Response<ureq::Body>, ureq::Error> {
    let req = client.req_write(method, path);
    let req = match idem {
        Some(key) => req.header("Idempotency-Key", key),
        None => req,
    };
    match body {
        Some(v) => req.send_json(v),
        None => req.send_empty(),
    }
}

/// 响应体 → JSON：空体给 `{}`（2xx 无体的端点），非 JSON 的体包成
/// `{"error": 原文}`。两者都**不**等于"服务端什么都没说"——字段提取那一步
/// 照样会因为缺字段而报错，不会静默变成一份空数据。
pub fn reply_json(resp: &mut ::http::Response<ureq::Body>) -> Value {
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    if text.trim().is_empty() {
        return json!({});
    }
    serde_json::from_str(&text).unwrap_or_else(|_| json!({ "error": text }))
}

/// 状态码 → 契约错误码：**这份表是桥里 HTTP 状态分类的唯一出处**，只读
/// `response.status()`，绝不解析消息体里的 `"(401)"` 文本（那是脆弱的子串启发式）。
///
/// 401 与 403 必须是错误信封而不是 `{"data":null}`：前者要重新登录（`retryable=false`），
/// 后者重新登录也没用（`FORBIDDEN`）。429 归 `RATE_LIMITED`（`retryable=true`，供 Task3
/// 风控显式拒绝后退避重试，不能当成功或 INTERNAL）。5xx（除 501）归 `DEPENDENCY_UNAVAILABLE`
/// （`retryable=true`，服务端暂时不可用）。
///
/// 404 归 `VALIDATION` 是桥内既有且被多组测试钉住的**隐私/存在性隐藏**语义：陌生人读
/// 红包/文件/视频/小程序等一律 404，桥不确认资源是否存在（见 bridge_wallet_auth /
/// bridge_files_auth / bridge_video_auth / bridge_mini_auth / bridge_discover_auth /
/// bridge_no_fake_success）。单一源里的 `NOT_FOUND` 码目前只由本地文件句柄层
/// （`BridgeError::NotFound`，platform.inc）产生；HTTP 层不翻成 `NOT_FOUND`，避免向
/// 无权访问者泄漏存在性。
pub fn status_error(status: ::http::StatusCode, value: Value, path: &str) -> BridgeError {
    let reason = value
        .get("error")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("服务端拒绝了该请求");
    let message = format!("{reason}（{path} → {status}）");
    match status.as_u16() {
        // 400 客户端请求非法（含分片摘要不符/参数错）、413 超限（分片/对象过大）：
        // 桥没有独立的 PayloadTooLarge 变体，统一归 VALIDATION 这一档 4xx。
        400 | HTTP_PAYLOAD_TOO_LARGE => BridgeError::Validation(message),
        401 => BridgeError::Unauth(message),
        403 => BridgeError::Forbidden(message),
        // 404 见函数文档：HTTP 层刻意归 VALIDATION（存在性隐藏），不是 NOT_FOUND。
        404 => BridgeError::Validation(message),
        409 => BridgeError::Conflict(message),
        // 410 Gone：上传会话已取消/过期，再 complete 属于状态冲突（不是服务端故障）。
        HTTP_GONE => BridgeError::Conflict(message),
        429 => BridgeError::RateLimited(message),
        // 501 是"服务端明确没实现"，透传 NOT_IMPLEMENTED，不要折成依赖不可用。
        HTTP_NOT_IMPLEMENTED => BridgeError::NotImpl(message),
        // 其余未单列的 4xx（422/423/428…）都是客户端请求问题，归 VALIDATION，
        // 不许落确定性兜底 Other(INTERNAL) 把客户端错误伪装成服务端内部故障。
        _ if status.is_client_error() => BridgeError::Validation(message),
        // 5xx（除 501 明确未实现外）：服务端暂时不可用，Dependency 可重试。
        _ if status.is_server_error() => BridgeError::Dependency(message),
        _ => BridgeError::Other(message),
    }
}

