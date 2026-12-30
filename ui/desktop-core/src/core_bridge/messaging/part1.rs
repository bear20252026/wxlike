use super::super::*;

/// 历史消息分页默认每页条数。
const HISTORY_PAGE_DEFAULT_LIMIT: i64 = 50;

pub(crate) fn messages_page(state: &AppState, params: &Value) -> Result<Value, BridgeError> {
    let conv_id = params
        .get("conv_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE) as i64;
    let before = cursor_i64(params);
    merge_server_history(state, conv_id, before, limit);
    let me = current_user_id(state)?;
    let page = state.local_history(conv_id, before, limit as usize)?;
    let rows = page["messages"].as_array().cloned().unwrap_or_default();
    let items: Vec<Value> = rows.iter().map(|r| row_to_message(r, &me)).collect();
    let has_more = (rows.len() as i64) == limit;
    let next = if has_more {
        rows.first()
            .and_then(|r| r.get("seq"))
            .map(|v| Value::String(v.to_string()))
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    Ok(json!({ "items": items, "next_cursor": next, "has_more": has_more }))
}

pub(crate) fn recipients_of(conv_id: &str, me: &str) -> Vec<String> {
    if conv_id.starts_with("d-") {
        peer_of(conv_id, me).into_iter().collect()
    } else {
        Vec::new() // 群消息由 hub 按成员表扇出
    }
}

/// 规整发送幂等键：请求级 `idempotency_key` 优先；为空时用 `conv_id + client_msg_id`
/// 派生稳定键（同一条逻辑消息重试仍落到同一键）；两者都为空返回 `None`，调用方必须拒绝。
pub fn messaging_effective_key(
    conv_id: &str,
    client_msg_id: &str,
    idempotency_key: Option<&str>,
) -> Option<String> {
    if let Some(key) = messaging_request_idempotency_key(idempotency_key) {
        return Some(key);
    }
    let client = client_msg_id.trim();
    if client.is_empty() {
        return None;
    }
    Some(format!("messaging.send:{conv_id}:{client}"))
}

pub(crate) fn message_send<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    params: &Value,
    conv_id: &str,
    client_msg_id: &str,
    idempotency_key: &str,
) -> Result<Value, BridgeError> {
    // 去重 key 组合：conv_id + 规整后的幂等键。
    let dedupe_key = Some((conv_id.to_string(), idempotency_key.to_string()));
    // 缓存命中直接返回首次 Value（不二次发送、不二次 emit message.created）；
    // 并发同 key 由 CoreState 的进行中占位合并，错误不缓存。
    core.send_dedupe(dedupe_key.as_ref(), || {
        message_send_once(app, state, params, conv_id, client_msg_id, idempotency_key)
    })
}

/// 实际发送：参数校验 → 按 body.kind 发送 → 本地回显 / emit。
/// 幂等缓存与并发合并由外层 [`message_send`] 负责。
///
/// `idempotency_key` 是请求级幂等键（契约 §4.2）：除了外层本地去重缓存，
/// 还会在 text/image 分支作为 `idempotency_key` 字段发给服务端
/// `POST /api/conv/{conv}/send`，由服务端按 `(user, conv, key)` 真去重。
pub(crate) fn message_send_once<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    params: &Value,
    conv_id: &str,
    client_msg_id: &str,
    idempotency_key: &str,
) -> Result<Value, BridgeError> {
    let body = params.get("body").cloned().unwrap_or(Value::Null);
    if conv_id.is_empty() || !body.is_object() {
        return Err(BridgeError::Validation("消息参数不合法".into()));
    }
    let me = current_user_id(state)?;
    let accepted = send_body_by_kind(state, conv_id, &me, &body, idempotency_key)?;
    if !accepted {
        // 只落本地 outbox：绝不伪造 `message.created`，也不报 SERVER_ACCEPTED。
        return Ok(json!({ "client_msg_id": client_msg_id, "state": "LOCAL_QUEUED" }));
    }
    notify_sent_message(app, state, conv_id, &me, client_msg_id)
}

/// 构造 `POST /api/conv/{conv}/send` 的 JSON body（服务端 `SendBody` 契约，
/// 见 `server/src/history/model.rs:109-133`）。
///
/// 幂等键放在 **body 字段**（服务端不读 `Idempotency-Key` 头）；无键 / 空白键时
/// 不插入该字段——绝不替调用方编键，那会让服务端把两条不同消息认成同一条。
/// 仅支持服务端 `/send` 接受的 `text` / `image`；其它 kind（file/voice/…）返回
/// `None`，调用方回退既有 QUIC 发送路径。
pub fn messaging_send_wire_body(
    kind: &str,
    text: &str,
    media_id: &str,
    key: Option<&str>,
) -> Option<Value> {
    let mut wire = serde_json::Map::new();
    match kind {
        "text" => {
            wire.insert("kind".to_string(), json!("text"));
            wire.insert("text".to_string(), json!(text));
        }
        "image" => {
            wire.insert("kind".to_string(), json!("image"));
            wire.insert("media_id".to_string(), json!(media_id));
        }
        _ => return None,
    }
    if let Some(key) = key.map(str::trim).filter(|k| !k.is_empty()) {
        wire.insert("idempotency_key".to_string(), json!(key));
    }
    Some(Value::Object(wire))
}

/// 把请求级幂等键规整为非空字面量；空白键视为缺失（绝不替调用方编造键）。
/// 富消息（voice/file/sticker）的 `POST /api/conv/{conv}/send` JSON body。
/// 字段与服务端 `SendBody` 对齐；键同样只放在 body 里，空白键不写入。
pub fn messaging_send_rich_wire_body(kind: &str, body: &Value, key: Option<&str>) -> Option<Value> {
    let mut wire = serde_json::Map::new();
    wire.insert("kind".to_string(), json!(kind));
    match kind {
        "voice" => {
            for field in ["media_id", "duration_ms", "waveform"] {
                if let Some(value) = body.get(field) {
                    wire.insert(field.to_string(), value.clone());
                }
            }
        }
        "file" => {
            for field in ["media_id", "name", "size", "sha256"] {
                if let Some(value) = body.get(field) {
                    wire.insert(field.to_string(), value.clone());
                }
            }
        }
        "sticker" => {
            if let Some(media_id) = body.get("media_id") {
                wire.insert("media_id".to_string(), media_id.clone());
            }
            wire.insert(
                "pack".to_string(),
                body.get("pack")
                    .cloned()
                    .filter(|v| v.as_str().is_some_and(|s| !s.trim().is_empty()))
                    .unwrap_or_else(|| json!("default")),
            );
            if let Some(sticker) = body.get("sticker") {
                wire.insert("sticker".to_string(), sticker.clone());
            }
        }
        _ => return None,
    }
    if let Some(key) = key.map(str::trim).filter(|k| !k.is_empty()) {
        wire.insert("idempotency_key".to_string(), json!(key));
    }
    Some(Value::Object(wire))
}

/// 把请求级幂等键规整为非空字面量；空白键视为缺失（绝不替调用方编造键）。
pub fn messaging_request_idempotency_key(idempotency_key: Option<&str>) -> Option<String> {
    idempotency_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string)
}

/// HTTP 失败回退 QUIC 时，用**同一字面幂等键**派生稳定的 QUIC 帧 `msg_id`。
///
/// 派生算法与服务端 `server/src/history/model/core.rs::idempotent_msg_id` 完全一致
/// （`SHA-256(key || user || conv)` 前 16 字节），使 HTTP 尝试与 QUIC 回退共享同一
/// 逻辑消息身份；QUIC hub 入站按 `env.msg_id` 做 replay 去重
/// （`crates/net/src/mq_hub/guards.rs::check_replay`）。同一 key 重试/重启重发都得到
/// 同一 `msg_id`，不会因回退通道不同而 mint 出新身份。
pub fn messaging_quic_fallback_msg_id(key: &str, user_id: &str, conv_id: &str) -> [u8; 16] {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in [key, user_id, conv_id] {
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut id = [0u8; 16];
    id.copy_from_slice(&digest[..16]);
    id
}

/// HTTP 传输歧义（首次 `Ok(None)`，响应可能已到服务端但丢失）后，同键幂等重放的裁决。
///
/// - 重放成功 `Ok(Some)`：服务端已确认（首条已落库则返回原消息，否则重放创建），不再回退；
/// - 重放被明确拒绝 `Err`：服务端有响应但拒绝（如同键异参 409），直接报错，**不回退 QUIC**；
/// - 重放仍传输失败 `Ok(None)`：服务端不可达，才回退 QUIC 并复用同一 key 派生身份。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpIdemReplayDecision {
    /// 服务端已接受（含同键重放），无需 QUIC 回退。
    Accepted,
    /// 服务端明确拒绝，不得回退。
    Rejected,
    /// 仍不可达，回退 QUIC。
    QuicFallback,
}

/// 依据同键重放结果给出回退裁决（纯函数，便于单测钉死分支）。
pub fn decide_http_idem_replay(
    replay_transport_ok: bool,
    replay_rejected: bool,
) -> HttpIdemReplayDecision {
    if replay_transport_ok {
        HttpIdemReplayDecision::Accepted
    } else if replay_rejected {
        HttpIdemReplayDecision::Rejected
    } else {
        HttpIdemReplayDecision::QuicFallback
    }
}

/// 秘密会话只收密文：明文 text/image 走 QUIC 回退前必须与
/// `AppState::send_body_with_echo_status` 保持同一拦截，不能因回退路径绕过加密承诺。
pub(crate) fn ensure_plaintext_allowed(state: &AppState, conv_id: &str) -> Result<(), String> {
    if state.conv_is_secret(conv_id)? {
        return Err("这是秘密聊天会话：只能发送加密消息，明文已取消发送".into());
    }
    Ok(())
}

impl AppState {
    /// HTTP 传输失败回退 QUIC 的通用发送：用同一 key 派生稳定 `msg_id`，
    /// 发送失败仍走既有 outbox 持久化（task_id=msg_id，重启后泵重发同一条 envelope）。
    /// 返回 `accepted`：true=QUIC 直连成功并已回显；false=已落 outbox 排队。
    pub(crate) fn send_body_status_idem(
        &self,
        conv_id: &str,
        to: Vec<String>,
        body: wxlike_core::MsgBody,
        key: &str,
    ) -> Result<bool, String> {
        ensure_plaintext_allowed(self, conv_id)?;
        let me = self.user_id()?;
        let mut env =
            wxlike_core::Envelope::with_body(conv_id, me.clone(), to, self.next_seq(), body);
        env.msg_id = messaging_quic_fallback_msg_id(key, &me, conv_id);
        match crate::wait(self.client()?.send(&env)) {
            Ok(()) => {
                self.append_own_echo(&env, None);
                Ok(true)
            }
            Err(err) => self.queue_for_retry(&env, &err, None).map(|_| false),
        }
    }

    /// 文本版：用同一 key 派生稳定 `msg_id` 回退 QUIC。
    pub(crate) fn send_text_status_idem(
        &self,
        conv_id: &str,
        to: Vec<String>,
        text: &str,
        key: &str,
    ) -> Result<bool, String> {
        self.send_body_status_idem(
            conv_id,
            to,
            wxlike_core::MsgBody::Text(text.to_string()),
            key,
        )
    }

    /// 图片版：QUIC 帧携带同一 key 派生的 msg_id。
    pub(crate) fn send_image_status_idem(
        &self,
        conv_id: &str,
        to: Vec<String>,
        media_id: &str,
        key: &str,
    ) -> Result<bool, String> {
        self.send_body_status_idem(
            conv_id,
            to,
            wxlike_core::MsgBody::Bytes(media_id.as_bytes().to_vec()),
            key,
        )
    }
}

/// 带键文本发送：HTTP 幂等优先；首次传输歧义（响应丢失）时用**同一 key 重放**做
/// 「先查后发」确认，仍不可达才以同一 key 派生身份回退 QUIC。服务端明确拒绝则上抛，
/// 绝不回退 QUIC 绕过服务端幂等。
pub(crate) fn send_text_idem_fallback(
    state: &AppState,
    conv_id: &str,
    to: Vec<String>,
    text: &str,
    key: &str,
) -> Result<bool, BridgeError> {
    let wire = messaging_send_wire_body("text", text, "", Some(key))
        .ok_or_else(|| BridgeError::Other("构造文本发送体失败".into()))?;
    match state.send_message_via_client_core(conv_id, to.clone(), &wire, key) {
        Ok(Some(crate::app_state::ClientCoreSendOutcome::Accepted(_))) => return Ok(true),
        Ok(Some(crate::app_state::ClientCoreSendOutcome::Queued)) => return Ok(false),
        Err(e) => return Err(BridgeError::Other(e)),
        Ok(None) => {}
    }
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => return Ok(true),
        Err(e) => return Err(BridgeError::Other(e)),
        Ok(None) => {}
    }
    // 首次响应丢失/传输失败：同键幂等重放即服务端确认（首条已落库则返回原消息）。
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => Ok(true),
        Err(e) => Err(BridgeError::Other(e)),
        Ok(None) => Ok(state.send_text_status_idem(conv_id, to, text, key)?),
    }
}

/// 图片版 [`send_text_idem_fallback`]：HTTP 幂等 + 同键 QUIC 回退。
pub(crate) fn send_image_idem_fallback(
    state: &AppState,
    conv_id: &str,
    to: Vec<String>,
    media_id: &str,
    key: &str,
) -> Result<bool, BridgeError> {
    let wire = messaging_send_wire_body("image", "", media_id, Some(key))
        .ok_or_else(|| BridgeError::Other("构造图片发送体失败".into()))?;
    match state.send_message_via_client_core(conv_id, to.clone(), &wire, key) {
        Ok(Some(crate::app_state::ClientCoreSendOutcome::Accepted(_))) => return Ok(true),
        Ok(Some(crate::app_state::ClientCoreSendOutcome::Queued)) => return Ok(false),
        Err(e) => return Err(BridgeError::Other(e)),
        Ok(None) => {}
    }
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => return Ok(true),
        Err(e) => return Err(BridgeError::Other(e)),
        Ok(None) => {}
    }
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => Ok(true),
        Err(e) => Err(BridgeError::Other(e)),
        Ok(None) => Ok(state.send_image_status_idem(conv_id, to, media_id, key)?),
    }
}

/// 富消息版幂等发送：HTTP 幂等 + 同键重放确认 + 同键派生 QUIC 回退。
/// `msg_body` 已在本地用 `msgmeta` 校验过，回退时直接复用同一 body。
pub(crate) fn send_rich_idem_fallback(
    state: &AppState,
    conv_id: &str,
    to: Vec<String>,
    body: &Value,
    kind: &str,
    msg_body: wxlike_core::MsgBody,
    key: &str,
) -> Result<bool, BridgeError> {
    let wire = messaging_send_rich_wire_body(kind, body, Some(key))
        .ok_or_else(|| BridgeError::Other(format!("构造 {kind} 发送体失败")))?;
    match state.send_message_via_client_core(conv_id, to.clone(), &wire, key) {
        Ok(Some(crate::app_state::ClientCoreSendOutcome::Accepted(_))) => return Ok(true),
        Ok(Some(crate::app_state::ClientCoreSendOutcome::Queued)) => return Ok(false),
        Err(e) => return Err(BridgeError::Other(e)),
        Ok(None) => {}
    }
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => return Ok(true),
        Err(e) => return Err(BridgeError::Other(e)),
        Ok(None) => {}
    }
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => Ok(true),
        Err(e) => Err(BridgeError::Other(e)),
        Ok(None) => Ok(state.send_body_status_idem(conv_id, to, msg_body, key)?),
    }
}

/// 按 body.kind 分派到对应的幂等发送路径。
///
/// 全部 kind 都必须带非空幂等键（`act_messaging_send` 已用 [`messaging_effective_key`]
/// 从请求键或 client_msg_id 派生，缺失则拒绝）：先走服务端 HTTP 幂等发送
/// （`AppState::send_message_http`，服务端按 `(user, conv, key)` 去重）；传输层失败
/// （`Ok(None)`）先同键重放确认，再以同一键派生 `msg_id` 回退 QUIC 保投递；服务端
/// 明确拒绝（`Err`，含同键异参 409）直接报错，不回退以免绕过服务端幂等。
/// 不再存在"无幂等键直接 QUIC 发送"的分支。
pub(crate) fn send_body_by_kind(
    state: &AppState,
    conv_id: &str,
    me: &str,
    body: &Value,
    key: &str,
) -> Result<bool, BridgeError> {
    let to = recipients_of(conv_id, me);
    let kind = body["kind"].as_str().unwrap_or_default();
    // 秘密会话只走加密发送：在 HTTP 幂等文本路径之前拦截，绝不让明文
    // 误走 `/api/conv/{conv}/send`；密钥协商失败时 fail-closed 取消发送。
    if state.conv_is_secret(conv_id).map_err(BridgeError::Other)? {
        return match kind {
            "text" => {
                let text = body["text"].as_str().unwrap_or_default();
                if text.trim().is_empty() {
                    return Err(BridgeError::Validation("不能发送空消息".into()));
                }
                state
                    .send_secret_text_status(conv_id, to, text, Some(key))
                    .map_err(BridgeError::Other)
            }
            _ => Err(BridgeError::Validation(
                "这是秘密聊天会话：当前仅支持端到端加密文本消息，未发送明文".into(),
            )),
        };
    }
    match kind {
        "text" => {
            let text = body["text"].as_str().unwrap_or_default();
            if text.trim().is_empty() {
                return Err(BridgeError::Validation("不能发送空消息".into()));
            }
            send_text_idem_fallback(state, conv_id, to, text, key)
        }
        "image" => {
            let media_id = body["media_id"].as_str().unwrap_or_default();
            if media_id.is_empty() {
                return Err(BridgeError::Validation("图片尚未上传".into()));
            }
            send_image_idem_fallback(state, conv_id, to, media_id, key)
        }
        "file" | "voice" | "sticker" => {
            let msg_body =
                crate::app_state::rich_msg_body(kind, body).map_err(BridgeError::Validation)?;
            send_rich_idem_fallback(state, conv_id, to, body, kind, msg_body, key)
        }
        other => {
            return Err(BridgeError::NotImpl(format!("暂不支持发送 {other} 消息")));
        }
    }
}

/// 发送落库后的本地回显：最新一条推给 UI 立即上屏。
pub(crate) fn notify_sent_message<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    conv_id: &str,
    me: &str,
    client_msg_id: &str,
) -> Result<Value, BridgeError> {
    let last = with_local(state, |s| {
        Ok(s.page(conv_id, 0, 1)
            .map(|mut rows| rows.pop())
            .unwrap_or(None))
    })?;
    let Some(row) = last else {
        return Ok(json!({ "client_msg_id": client_msg_id, "state": "SERVER_ACCEPTED" }));
    };
    let payload = row.to_json();
    let message = row_to_message(&payload, me);
    let msg_id = message["msg_id"].clone();
    emit_core(app, "message.created", conv_id, message.clone());
    emit_core(
        app,
        "conversation.upsert",
        conv_id,
        json!({ "conv_id": conv_id, "last_preview": preview_of(&payload), "last_at_ms": message["created_at_ms"] }),
    );
    Ok(json!({ "msg_id": msg_id, "client_msg_id": client_msg_id, "state": "SERVER_ACCEPTED" }))
}

// ---------------------------------------------------------------------------
// 关系 / 搜索 / 偏好
// ---------------------------------------------------------------------------

// ===== 合并自 domains/chat.inc（B1 双套域碎片收口，符号不重叠）=====

// ===========================================================================
// G03 桌面聊天三块桥碎片：本地历史 / 会话管理 / 秘密聊天。
//
// 注册协议（desktop-bridge-contract.md 第七节）——本文件**只定义处理器，不注册**：
//   1. R1 在 `core_bridge.rs` 中、`dispatch.inc`/`messaging.inc` 之后加
//      `include!("domains/chat.inc");`（与 domains/calls.inc 同范式）。
//   2. R1 在 `dispatch.inc` 的 `route_for` 加路由臂：
//        `("secret", _) => chat_router,`
//      并在 `messaging_router` 的 match 中加：
//        `"messaging.history.page" | "messaging.history.search" |
//         "messaging.history.jump" | "messaging.history.retention.get" |
//         "messaging.history.retention.set" | "messaging.history.purge" |
//         "messaging.history.clear" | "messaging.history.stats" =>
//            act_messaging_history_*（或直接 `chat_router(app, state, core, req)`）,
//        `"messaging.session.list" | ... "messaging.session.recover_window" =>
//            chat_router(app, state, core, req),`
//      （`messaging.history.*`/`messaging.session.*` 前缀仍属 `messaging` 域，
//        必须进 `messaging_router`，不能只靠 route_for 的前缀路由。）
//   3. R1/W1 把下列 action id 加入 `support_state.inc` 的 `IMPLEMENTED_ACTIONS`
//      （或先 `STUBBED_ACTIONS`，但本碎片对未接通项返回的是 NOT_IMPLEMENTED 错误，
//        不是 stub 成功）：
//        messaging.history.page/search/jump/retention.get/retention.set/
//          purge/clear/stats
//        messaging.session.list/pin/mute/archive/mark_unread/mark_read/
//          delete_local/restore/delete_everywhere/batch/recover_window
//        secret.session.agree/enable/status/disable/exit_clear/
//          secret.message.burn/tick/secret.policy.get
//   4. 可选：R1 登记 `wxlike-features-messaging` workspace member 并给
//      `ui/src-tauri/Cargo.toml` 加依赖后，把本碎片中标记
//      `// [WIRING]` 的 NOT_IMPLEMENTED 处理器改为调用 `ChatService`
//      （本地历史 purge/clear/stats、全端删除、秘密协商）。
//
// 诚实口径：
//   * 本碎片当前**不依赖** wxlike-features-messaging（R1 未登记），因此会话本地
//     状态用既有 `core_kv` 持久化（真实落盘、幂等），历史分页走既有 LocalStore；
//     域 crate `crates/message` + `crates/features/messaging` 提供权威实现与测试。
//   * 秘密聊天**没有真实 E2EE 协商通道**：`secret.session.agree/enable` 显式
//     `BridgeError::NotImpl`，绝不返回伪造密钥或 enabled=true。阅后即焚计时器只在
//     进程内存（static Mutex），密钥/明文不落盘。
//   * 不使用 raw IPC；全部经 `CoreRequest`/`BridgeError`/`emit_core` 既有通道。
// ===========================================================================

// ---- 会话本地状态的 kv 键（与既有 conv_flags 同库，按用户隔离的新键带 user 前缀）----
pub(crate) fn chat_conv_flags_key(conv_id: &str) -> String {
    format!("conv_flags:{conv_id}") // 复用 messaging.inc 既有键，保证列表/菜单同源
}
pub(crate) fn chat_unread_mark_key(conv_id: &str) -> String {
    format!("chat:unread_mark:{conv_id}")
}
pub(crate) fn chat_local_delete_key(conv_id: &str) -> String {
    format!("chat:local_delete:{conv_id}")
}
pub(crate) fn chat_retention_key(conv_id: &str) -> String {
    if conv_id.trim().is_empty() {
        "chat:retention:*".to_string()
    } else {
        format!("chat:retention:{conv_id}")
    }
}

/// 本地删除恢复窗口：7 天（与 wxlike-message::DELETE_RECOVER_WINDOW_MS 同值）。
pub(crate) const CHAT_DELETE_RECOVER_WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// 秘密消息阅后即焚默认 TTL：60 秒；合法区间 1 秒 ~ 7 天。
pub(crate) const CHAT_SECRET_DEFAULT_TTL_MS: u64 = 60_000;
pub(crate) const CHAT_SECRET_MAX_TTL_MS: u64 = 7 * 24 * 3600 * 1000;

/// 进程内秘密消息销毁计时器（只存 id/时间，不存明文/密钥；退出即清空）。
/// 用 `OnceLock` 做首次访问初始化：`Mutex::new(HashMap::new())` 不能作为 static
/// 初始化表达式（E0015，非 const），`get_or_init` 内部完成惰性构造，不使用 unsafe。
pub(crate) static CHAT_SECRET_BURNS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, (String, u64, u64)>>,
> = std::sync::OnceLock::new();

pub(crate) fn chat_burns(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, (String, u64, u64)>> {
    CHAT_SECRET_BURNS.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

pub(crate) fn chat_burn_key(conv_id: &str, msg_id: &str) -> String {
    format!("{conv_id}\u{1}{msg_id}")
}

/// 极简 query 编码（不引新依赖）：unreserved 原样，其余百分号编码。
pub(crate) fn chat_url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ===========================================================================
// 路由总入口（R1 在 dispatch.inc 注册后生效；当前文件未被 include，不参与编译）
// ===========================================================================
pub(crate) fn chat_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        // 本地历史
        "messaging.history.page" => act_messaging_history_page(app, state, core, req),
        "messaging.history.search" => act_messaging_history_search(app, state, core, req),
        "messaging.history.jump" => act_messaging_history_jump(app, state, core, req),
        "messaging.history.retention.get" => {
            act_messaging_history_retention_get(app, state, core, req)
        }
        "messaging.history.retention.set" => {
            act_messaging_history_retention_set(app, state, core, req)
        }
        "messaging.history.purge" => act_messaging_history_purge(app, state, core, req),
        "messaging.history.clear" => act_messaging_history_clear(app, state, core, req),
        "messaging.history.stats" => act_messaging_history_stats(app, state, core, req),
        // 会话管理
        "messaging.session.list" => act_messaging_session_list(app, state, core, req),
        "messaging.session.pin" => act_messaging_session_pin(app, state, core, req),
        "messaging.session.mute" => act_messaging_session_mute(app, state, core, req),
        "messaging.session.archive" => act_messaging_session_archive(app, state, core, req),
        "messaging.session.mark_unread" => act_messaging_session_mark_unread(app, state, core, req),
        "messaging.session.mark_read" => act_messaging_session_mark_read(app, state, core, req),
        "messaging.session.delete_local" => {
            act_messaging_session_delete_local(app, state, core, req)
        }
        "messaging.session.restore" => act_messaging_session_restore(app, state, core, req),
        "messaging.session.delete_everywhere" => {
            act_messaging_session_delete_everywhere(app, state, core, req)
        }
        "messaging.session.batch" => act_messaging_session_batch(app, state, core, req),
        "messaging.session.recover_window" => {
            act_messaging_session_recover_window(app, state, core, req)
        }
        // 秘密聊天
        "secret.session.agree" => act_secret_session_agree(app, state, core, req),
        "secret.session.enable" => act_secret_session_enable(app, state, core, req),
        "secret.session.status" => act_secret_session_status(app, state, core, req),
        "secret.session.disable" => act_secret_session_disable(app, state, core, req),
        "secret.session.exit_clear" => act_secret_session_exit_clear(app, state, core, req),
        "secret.message.burn" => act_secret_message_burn(app, state, core, req),
        "secret.message.tick" => act_secret_message_tick(app, state, core, req),
        "secret.policy.get" => act_secret_policy_get(app, state, core, req),
        other => Err(BridgeError::Other(format!(
            "chat.inc 未登记 action：{other}"
        ))),
    }
}

// ===========================================================================
// 本地历史
// ===========================================================================

pub(crate) fn act_messaging_history_page<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = param_str(params, "conv_id")?;
    let before_seq = field_i64(params, "before_seq").unwrap_or(0).max(0) as u64;
    let limit = field_i64(params, "limit")
        .unwrap_or(HISTORY_PAGE_DEFAULT_LIMIT)
        .clamp(1, 500) as usize;
    // 多取一条判断 has_more；LocalStore.page 内部按 DESC 取后反转为升序。
    let rows = with_local(state, |s| s.page(&conv_id, before_seq as i64, limit + 1))?;
    let has_more = rows.len() > limit;
    let items: Vec<Value> = rows.iter().take(limit).map(|r| r.to_json()).collect();
    let next_before_seq = if has_more {
        items
            .first()
            .and_then(|v| v.get("seq").and_then(Value::as_i64))
    } else {
        None
    };
    Ok(json!({
        "items": items,
        "next_before_seq": next_before_seq,
        "has_more": has_more,
        "source": "local",
    }))
}

pub(crate) fn act_messaging_history_search<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let query = param_str(params, "query")?;
    let conv_id = opt_str(params, "conv_id")?;
    let limit = field_i64(params, "limit")
        .unwrap_or(HISTORY_PAGE_DEFAULT_LIMIT)
        .clamp(1, 200);
    // 带 conv_id = 会话内搜索：必须走 `/api/conv/{conv}/search`（成员校验 +
    // keyset 分页）。全局 `/api/search/messages` 不识别 conv_id 参数，拿它
    // 冒充会话内搜索会把别会话命中泄漏进当前会话结果。
    let path = if conv_id.trim().is_empty() {
        format!(
            "/api/search/messages?q={}&limit={limit}",
            chat_url_encode(&query)
        )
    } else {
        let before_seq = field_i64(params, "before_seq").unwrap_or(0).max(0);
        format!(
            "/api/conv/{}/search?q={}&limit={limit}&before_seq={before_seq}",
            chat_url_encode(conv_id.trim()),
            chat_url_encode(&query)
        )
    };
    // 离线时 authed_json 传输层失败如实折成 OFFLINE，不返回假结果。
    authed_json(state, "GET", &path, None, None)
}
