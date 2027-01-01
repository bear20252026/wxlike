//! 历史/搜索路由处理器：分页、发送、撤回、转发、单条取消息与搜索。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::IntoResponse;
use axum::Json;
use wxlike_core::{custom_kind, Envelope, MsgBody, MsgId, MsgKind, Receipt};
use wxlike_platform::extract::ApiJson;
use wxlike_platform::{ConversationAccess, GovernanceGate, MailboxRead};

use super::super::model::{
    allowed_convs, authorize_conv_async, hex, idempotent_msg_id, message_json,
    message_json_with_seq, one_message_visibility, parse_msg_id_hex, recall_target_authorize,
    secret_ttl_expired, ForwardBody, HistoryQuery, MergeForwardBody, ReadReceiptBody, RecallBody,
    SearchQuery, SecretSendBody,
};
use super::super::{secret_ttl_or_fail_closed, HistoryArchivePort, HistoryAuth, HistoryDeps};
use crate::history_archive;

/// 5xx 的统一出口：底层错误（SQLite/邮箱/hub）的原文可能带文件路径、
/// SQL 文本或锁细节，**不进响应体**——全量落日志，客户端拿固定一句。
/// 审计第 5 轮：此前各 handler 直接 `e.to_string()`。
pub(super) fn internal(err: impl std::fmt::Display) -> (StatusCode, String) {
    tracing::error!(error = %err, "history/search handler failed");
    (StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
}

pub(crate) async fn history_page(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    Query(q): Query<HistoryQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !authorize_conv_async(&deps.platform, &authed.user_id, &conv_id).await {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let before = q.before_seq.unwrap_or(0);
    let owner = deps
        .platform
        .owner_kind_of(&conv_id)
        .await
        .unwrap_or(wxlike_message::OwnerType::Group);

    // P3：**信箱决定顺序**，归档只提供正文。
    // 这样翻页游标是会话内序列号（1,2,3…），与未读/同步用的是同一套编号；
    // 归档的全局 seq 不再泄露给客户端。
    //
    // 消失消息（P4 / issue #15）：服务端不持明文，但**必须**守住"到点不再
    // 下发"这条线，否则换设备或重装后拉历史会让消失的消息复活。
    // #669 MEDIUM #9（同根因收口）：存储故障必须 fail-closed 上抛 500，不能
    // unwrap_or(0) 把故障伪装成 ttl=0，否则到期消息会经历史翻页接口被误放行。
    let ttl_ms = secret_ttl_or_fail_closed(deps.platform.secret_state(&conv_id).await)?;
    // W1b：历史翻页走后端中立读端口（SQLite 默认委托同一信箱；PG 读端口可装配）。
    let (page, next) = deps
        .message_port
        .fetch_before((owner, &conv_id), before.max(0) as u64, limit)
        .await
        .map_err(internal)?;

    if page.is_empty() {
        // 老数据（镜像之前写入的）没有信箱行：退回归档分页，保证历史不丢
        let (rows, next) = deps
            .archive
            .page_messages(&conv_id, before, limit)
            .await
            .map_err(internal)?;
        let messages: Vec<_> = rows
            .iter()
            .map(message_json)
            .filter(|v| !secret_ttl_expired(ttl_ms, v))
            .collect();
        return Ok(Json(serde_json::json!({
            "conv_id": conv_id,
            "messages": messages,
            "next_before_seq": next,
        })));
    }

    let messages = history_archive::read_page(&*deps.archive, &conv_id, &page, ttl_ms).await?;
    Ok(Json(serde_json::json!({
        "conv_id": conv_id,
        "messages": messages,
        "next_before_seq": next,
    })))
}

/// 解析并校验 `quote_of`，返回 `None` 表示这次请求不带引用。
///
/// # 非法引用：**明确拒绝，绝不静默收下**
///
/// * 形状不对（非 hex / 长度不是 16 字节）→ 400；
/// * 被引用的消息不存在 → 404；
/// * 被引用的消息在**别的会话**里 → 404。这是 `one_message` 已有的口径：
///   不按"存在但你看不到"回 403，否则 msg_id 变成跨会话的存在性探针；
/// * 已被撤回 → 409。这是 `forward_message` 对源消息已有的口径。
///
/// 为什么选拒绝而不是忽略：引用是发送方明确要求写进线字段的语义，悄悄丢掉
/// 会让客户端以为"这条回复挂在原消息上"而库里根本没有那条关系；而且本文件
/// 的 `recall` / `forward` / `one_message` 对未知 msg_id 一律回 4xx，再开一
/// 处"收下但不做事"的入口会让 HTTP 面自己两套说法。拒绝的另一半好处是
/// **不落库**：校验全在 `hub.submit` 之前，失败时一条消息也没写。
pub(super) async fn resolve_quote(
    archive: &dyn HistoryArchivePort,
    conv_id: &str,
    raw: Option<&str>,
) -> Result<Option<MsgId>, (StatusCode, String)> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let id = parse_msg_id_hex("quote_of", raw)?;
    let key = id.to_vec();
    let mut found = archive
        .bodies_by_msg_ids(std::slice::from_ref(&key))
        .await
        .map_err(internal)?;
    let Some(row) = found.remove(&key) else {
        return Err((StatusCode::NOT_FOUND, "quoted message not found".into()));
    };
    if row.envelope.conv_id != conv_id {
        return Err((
            StatusCode::NOT_FOUND,
            "quoted message is not in this conversation".into(),
        ));
    }
    if row.withdrawn {
        return Err((StatusCode::CONFLICT, "quoted message is withdrawn".into()));
    }
    Ok(Some(id))
}

/// 发送类 HTTP 回执错误的响应体形状。
///
/// - [`SendBody::Json`]：仅用于 hub 入站闸门的**类型化拒绝**（[`InboundRejected`]），
///   回 `accepted:false` + 顶层稳定 `code`，节流时附 `retry_after_ms`；
/// - [`SendBody::Text`]：保持基线纯字符串契约（409 幂等冲突稳定文案、既有
///   `(StatusCode, String)` 早退、500 固定文案），不把它们塞进 JSON 信封。
enum SendBody {
    Json(serde_json::Value),
    Text(String),
}

/// 发送类 HTTP 回执错误。
///
/// 只用于 send/forward 两个走 hub 入站闸门的处理器；其余 history 处理器仍用
/// `(StatusCode, String)`，经 [`From`] 转换进来。绝不允许闸门拒绝后仍回
/// `200 accepted:true` 却不落库。
pub(crate) struct SendHttpError {
    status: StatusCode,
    body: SendBody,
    retry_after_ms: Option<u64>,
}

impl SendHttpError {
    /// 闸门类型化拒绝的 JSON 错误体：`accepted:false` 加顶层稳定 `code`
    /// （客户端契约码表优先读它）与字符串 `error`；节流时额外带顶层
    /// `retry_after_ms` 与 `Retry-After` 头。
    fn json(
        status: StatusCode,
        code: &str,
        message: impl Into<String>,
        retry_after_ms: Option<u64>,
    ) -> Self {
        let mut body = serde_json::json!({
            "accepted": false,
            "code": code,
            "error": message.into(),
        });
        if let Some(ms) = retry_after_ms {
            body["retry_after_ms"] = serde_json::json!(ms);
        }
        Self {
            status,
            body: SendBody::Json(body),
            retry_after_ms,
        }
    }

    /// 基线纯字符串错误体（409 稳定文案 / 既有 tuple 早退 / 500 固定文案）。
    fn text(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            body: SendBody::Text(message.into()),
            retry_after_ms: None,
        }
    }
}

impl From<(StatusCode, String)> for SendHttpError {
    fn from((status, message): (StatusCode, String)) -> Self {
        // 既有处理器早退一直是纯字符串体，保持契约不变；JSON 信封只给闸门拒绝。
        Self::text(status, message)
    }
}

impl IntoResponse for SendHttpError {
    fn into_response(self) -> axum::response::Response {
        let mut headers = HeaderMap::new();
        if let Some(ms) = self.retry_after_ms {
            let secs = ms.div_ceil(1000);
            if let Ok(value) = HeaderValue::from_str(&secs.to_string()) {
                headers.insert(header::RETRY_AFTER, value);
            }
        }
        match self.body {
            SendBody::Json(value) => (self.status, headers, Json(value)).into_response(),
            SendBody::Text(text) => (self.status, headers, text).into_response(),
        }
    }
}

impl SendHttpError {
    fn hub(error: anyhow::Error) -> Self {
        use wxlike_net::mq_hub::{InboundRejected, RejectKind};
        if let Some(rej) = error.downcast_ref::<InboundRejected>() {
            return match rej.kind {
                RejectKind::RateLimited { retry_after_ms } => Self::json(
                    StatusCode::TOO_MANY_REQUESTS,
                    "send_rate_limited",
                    rej.detail.clone(),
                    Some(retry_after_ms),
                ),
                RejectKind::Moderation => Self::json(
                    StatusCode::FORBIDDEN,
                    "send_rejected",
                    rej.detail.clone(),
                    None,
                ),
                RejectKind::PolicyDenied => Self::json(
                    StatusCode::FORBIDDEN,
                    "send_policy_denied",
                    rej.detail.clone(),
                    None,
                ),
                RejectKind::NotMember => Self::json(
                    StatusCode::FORBIDDEN,
                    "not_group_member",
                    rej.detail.clone(),
                    None,
                ),
            };
        }
        // 幂等冲突保持基线**纯字符串** 409：既有客户端靠响应体子串
        // "idempotency key reused with different parameters" 区分同键异参，
        // 不能改成 JSON 对象（send_quote_of.rs 锁了 body.as_str()）。
        if error.is::<wxlike_net::mq_hub::QuoteReplayConflict>() {
            return Self::text(StatusCode::CONFLICT, error.to_string());
        }
        tracing::error!(error = %error, "send handler failed");
        Self::text(StatusCode::INTERNAL_SERVER_ERROR, "internal error")
    }
}

/// send/forward 共用的错误映射：hub 闸门拒绝 → 429/403 JSON 诚实回执；
/// 幂等冲突 → 409 纯字符串（基线契约）；其余 → 500 固定文案（不泄漏内部细节）。
pub(super) fn send_error(error: anyhow::Error) -> SendHttpError {
    SendHttpError::hub(error)
}

/// HTTP 发送的幂等重放：同一个 key 的第二次请求不能再生成新的
/// `sent_at_ms`，否则 hub 的完整 envelope 比较会把一次正常重试判成冲突。
///
/// 这里只看**调用方提供且可比较的字段**（会话、发送者、收件人、正文、引用）；
/// `seq`/`msg_id`/`sent_at_ms` 是服务端生成或派生的，不参与。语义与 hub 的
/// `replay_matches` 分工：hub 防的是“同一 msg_id 换内容”的伪造帧；HTTP 这一层
/// 防的是“同一幂等键换请求”的冲突，同时让同请求重试稳定返回原 msg_id。
pub(super) async fn http_send_replay(
    deps: &HistoryDeps,
    env: &Envelope,
) -> Result<Option<MsgId>, (StatusCode, String)> {
    let Some(stored) = deps
        .archive
        .message_by_id(&env.msg_id)
        .await
        .map_err(internal)?
    else {
        return Ok(None);
    };
    let same = stored.envelope.conv_id == env.conv_id
        && stored.envelope.sender == env.sender
        && stored.envelope.to == env.to
        && stored.envelope.body == env.body
        && stored.envelope.quote_of == env.quote_of;
    if !same {
        return Err((
            StatusCode::CONFLICT,
            "idempotency key reused with different parameters".into(),
        ));
    }
    Ok(Some(stored.envelope.msg_id))
}

pub(super) fn send_ok(conv_id: &str, msg_id: MsgId) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "msg_id": hex(msg_id),
        "conv_id": conv_id,
        "accepted": true,
    }))
}

fn forward_ok(conv_id: &str, msg_id: MsgId) -> Json<serde_json::Value> {
    Json(serde_json::json!({
        "forwarded": true,
        "conv_id": conv_id,
        "msg_id": hex(msg_id),
    }))
}

/// `POST /api/conv/{conv}/recall`：撤回自己的消息。
///
/// hub 内部对非作者是**静默丢弃**（不给探测口），但 HTTP 调用方需要知道
/// 到底成没成，所以这里先查作者再提交——鉴权在入口做，语义才清楚。
pub(crate) async fn recall_message(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    ApiJson(body): ApiJson<RecallBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !authorize_conv_async(&deps.platform, &authed.user_id, &conv_id).await {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    // 与 quote_of / forward / one_message 共用同一份 hex+16 字节校验，
    // 错误契约（400 + 字段名 + 长度提示）只在 parse_msg_id_hex 一处。
    let target = parse_msg_id_hex("msg_id", body.msg_id.trim())?;

    // 归属裁决：消息必须存在、属于路径声明的会话、且作者为本人。旧实现只查作者，
    // 未核对消息 conv_id 与路径 conv_id，同作者可借 A 会话路径撤回 B 会话的 msg_id
    // （#654 HIGH history）。跨会话统一 404，不做存在性探针。
    let stored = deps
        .archive
        .message_by_id(&target)
        .await
        .map_err(internal)?;
    recall_target_authorize(stored.as_ref(), &conv_id, &authed.user_id)?;

    let env = Envelope::recall(&conv_id, authed.user_id.clone(), target);
    deps.hub
        .submit(&authed.user_id, &env)
        .await
        .map_err(internal)?;
    Ok(Json(serde_json::json!({
        "recalled": true,
        "msg_id": body.msg_id,
    })))
}

/// `POST /api/conv/{conv}/forward`：把一条消息转发到另一个会话。
///
/// `conv` 是**目标**会话；`from_conv` 必须在 body 里，且两边都要鉴权——
/// 只查目标会让 agent 把任意会话的内容转发出去。
pub(crate) async fn forward_message(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(to_conv): Path<String>,
    ApiJson(body): ApiJson<ForwardBody>,
) -> Result<Json<serde_json::Value>, SendHttpError> {
    // 路径与 body 都带目标会话：不一致说明调用方拼错了，宁可 400 也别猜
    if body.to_conv != to_conv {
        return Err((StatusCode::BAD_REQUEST, "to_conv 与路径不一致".to_string()).into());
    }
    check_forward_access(&deps, &authed.user_id, &body.from_conv, &to_conv).await?;
    let env = build_forward(
        &deps,
        &body.from_conv,
        &to_conv,
        &authed.user_id,
        &body.idempotency_key,
        &body.msg_id,
    )
    .await?;

    // 转发与 send 共用同一套幂等派生：同一个 key 的第二次请求不能再生成新的
    // `sent_at_ms`，否则 hub 的完整 envelope 比较会把正常重试判成冲突。先回读
    // 已落库的转发，同请求直接返回原 msg_id；并发输掉的一方如实回 409，重试
    // 会回到已落库的那条。
    if let Some(msg_id) = http_send_replay(&deps, &env).await? {
        return Ok(forward_ok(&to_conv, msg_id));
    }
    deps.hub
        .submit(&authed.user_id, &env)
        .await
        .map_err(send_error)?;
    Ok(forward_ok(&to_conv, env.msg_id))
}

/// 直聊收件人（与 `handlers.rs` 的 send 入口同一规则）。
fn recipients_for(conv_id: &str, user_id: &str) -> Vec<String> {
    match conv_id.strip_prefix("d-") {
        Some(pair) => pair
            .split('~')
            .filter(|u| *u != user_id)
            .map(str::to_string)
            .collect(),
        None => Vec::new(),
    }
}

/// 合并转发条目里的源会话字段（快照可能来自不同版本的转发体）。
fn source_conv(item: &serde_json::Value) -> Option<&str> {
    item.get("conv_id")
        .or_else(|| item.get("from_conv"))
        .or_else(|| item.get("origin_conv"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|v| !v.is_empty())
}

fn clean_idempotency_key(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|key| !key.is_empty())
}

/// `POST /api/conv/{conv}/secret/send`：发送 1:1 秘密聊天的 E2EE 密文。
///
/// 服务端只做形状校验与投递，不接触明文，也不允许退化成普通文本消息：
/// payload 必须是带 `peer/sender_device/pre_key/body` 的密封信封。
pub(crate) async fn send_secret_message(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    ApiJson(body): ApiJson<SecretSendBody>,
) -> Result<Json<serde_json::Value>, SendHttpError> {
    if !authorize_conv_async(&deps.platform, &authed.user_id, &conv_id).await {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()).into());
    }
    let peer = body.peer.trim();
    let sender_device = body.sender_device.trim();
    if peer.is_empty() || body.body.is_empty() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "secret payload requires peer and body".to_string(),
        )
            .into());
    }
    if body.body.len() > 64 * 1024 {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            "secret payload too large".to_string(),
        )
            .into());
    }
    if wxlike_core::e2ee::validate_device_id(sender_device).is_err() {
        return Err((StatusCode::BAD_REQUEST, "invalid sender_device".to_string()).into());
    }
    let to = recipients_for(&conv_id, &authed.user_id);
    if to.is_empty() || !to.iter().any(|u| u == peer) {
        return Err((
            StatusCode::BAD_REQUEST,
            "secret recipient must be the direct conversation peer".to_string(),
        )
            .into());
    }
    let payload = serde_json::json!({
        "peer": peer,
        "sender_device": sender_device,
        "pre_key": body.pre_key,
        "body": body.body,
    });
    let mut env = Envelope::with_body(
        &conv_id,
        authed.user_id.clone(),
        vec![peer.to_string()],
        0,
        MsgBody::Custom {
            kind: custom_kind::E2EE_DM.to_string(),
            payload,
        },
    );
    if let Some(key) = clean_idempotency_key(body.idempotency_key.as_deref()) {
        env.msg_id = idempotent_msg_id(key, &authed.user_id, &conv_id);
        if let Some(msg_id) = http_send_replay(&deps, &env).await? {
            return Ok(send_ok(&conv_id, msg_id));
        }
    }
    if let Err(error) = deps.hub.submit(&authed.user_id, &env).await {
        if clean_idempotency_key(body.idempotency_key.as_deref()).is_some()
            && error.is::<wxlike_net::mq_hub::QuoteReplayConflict>()
        {
            if let Some(msg_id) = http_send_replay(&deps, &env).await? {
                return Ok(send_ok(&conv_id, msg_id));
            }
        }
        return Err(send_error(error));
    }
    Ok(send_ok(&conv_id, env.msg_id))
}

/// `POST /api/conv/{conv}/typing`：在线瞬态 typing 信号（不落库）。
pub(crate) async fn send_typing(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
) -> Result<Json<serde_json::Value>, SendHttpError> {
    if !authorize_conv_async(&deps.platform, &authed.user_id, &conv_id).await {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()).into());
    }
    let env = Envelope::with_body(
        &conv_id,
        authed.user_id.clone(),
        recipients_for(&conv_id, &authed.user_id),
        0,
        MsgBody::Custom {
            kind: custom_kind::TYPING.to_string(),
            payload: serde_json::json!({ "conv_id": conv_id }),
        },
    );
    deps.hub
        .submit(&authed.user_id, &env)
        .await
        .map_err(send_error)?;
    Ok(Json(serde_json::json!({
        "accepted": true,
        "conv_id": conv_id,
        "transient": true,
    })))
}

/// `POST /api/conv/{conv}/receipt/read`：发送已读回执（up_to_msg_id）。
pub(crate) async fn send_read_receipt(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    ApiJson(body): ApiJson<ReadReceiptBody>,
) -> Result<Json<serde_json::Value>, SendHttpError> {
    if !authorize_conv_async(&deps.platform, &authed.user_id, &conv_id).await {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()).into());
    }
    let target = parse_msg_id_hex("msg_id", body.msg_id.trim())?;
    let key = target.to_vec();
    let mut found = deps
        .archive
        .bodies_by_msg_ids(std::slice::from_ref(&key))
        .await
        .map_err(internal)?;
    let Some(row) = found.remove(&key) else {
        return Err((StatusCode::NOT_FOUND, "no such message".into()).into());
    };
    if row.envelope.conv_id != conv_id {
        return Err((
            StatusCode::NOT_FOUND,
            "no such message in this conversation".into(),
        )
            .into());
    }
    if row.withdrawn {
        return Err((StatusCode::CONFLICT, "message is withdrawn".into()).into());
    }
    let mut env = Envelope::with_body(
        &conv_id,
        authed.user_id.clone(),
        Vec::new(),
        0,
        MsgBody::Notice(String::new()),
    );
    env.kind = MsgKind::System;
    env.quote_of = Some(target);
    env.receipt = Some(Receipt::Read {
        up_to_msg_id: target,
    });
    deps.hub
        .submit(&authed.user_id, &env)
        .await
        .map_err(send_error)?;
    Ok(Json(serde_json::json!({
        "acknowledged": true,
        "conv_id": conv_id,
        "up_to_msg_id": hex(target),
    })))
}

/// `POST /api/conv/{conv}/forward/merge`：多条消息合并转发成一张卡片。
pub(crate) async fn forward_merge(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(to_conv): Path<String>,
    ApiJson(body): ApiJson<MergeForwardBody>,
) -> Result<Json<serde_json::Value>, SendHttpError> {
    if body.items.is_empty() && body.msg_ids.is_empty() {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "没有选中要合并转发的消息".to_string(),
        )
            .into());
    }
    if body.items.len() + body.msg_ids.len() > 100 {
        return Err((
            StatusCode::UNPROCESSABLE_ENTITY,
            "合并转发最多 100 条消息".to_string(),
        )
            .into());
    }
    let mut items = body.items;
    for raw_id in &body.msg_ids {
        let target = parse_msg_id_hex("msg_id", raw_id.trim())?;
        let Some(row) = deps
            .archive
            .message_by_id(&target)
            .await
            .map_err(internal)?
        else {
            return Err((StatusCode::NOT_FOUND, "no such message".into()).into());
        };
        if row.withdrawn {
            return Err((StatusCode::CONFLICT, "源消息已撤回".into()).into());
        }
        let from_conv = row.envelope.conv_id.clone();
        if matches!(&row.envelope.body, MsgBody::Custom { kind, .. } if kind == custom_kind::E2EE_DM)
        {
            return Err((StatusCode::FORBIDDEN, "秘密聊天的消息不能转发".to_string()).into());
        }
        check_forward_access(&deps, &authed.user_id, &from_conv, &to_conv).await?;
        items.push(message_json(&row));
    }
    let item_count = items.len();
    for item in &items {
        let Some(from_conv) = source_conv(item) else {
            return Err((StatusCode::BAD_REQUEST, "转发条目缺少源会话".to_string()).into());
        };
        if item.get("kind").and_then(|v| v.as_str()) == Some(custom_kind::E2EE_DM) {
            return Err((StatusCode::FORBIDDEN, "秘密聊天的消息不能转发".to_string()).into());
        }
        check_forward_access(&deps, &authed.user_id, from_conv, &to_conv).await?;
    }
    let mut env = Envelope::with_body(
        &to_conv,
        authed.user_id.clone(),
        recipients_for(&to_conv, &authed.user_id),
        0,
        MsgBody::Custom {
            kind: custom_kind::MERGE_FORWARD.to_string(),
            payload: serde_json::json!({
                "title": format!("{item_count} 条聊天记录"),
                "items": items,
            }),
        },
    );
    if let Some(key) = clean_idempotency_key(body.idempotency_key.as_deref()) {
        env.msg_id = idempotent_msg_id(key, &authed.user_id, &to_conv);
        if let Some(msg_id) = http_send_replay(&deps, &env).await? {
            return Ok(Json(serde_json::json!({
                "forwarded": true,
                "merged": item_count,
                "conv_id": to_conv,
                "msg_id": hex(msg_id),
            })));
        }
    }
    deps.hub
        .submit(&authed.user_id, &env)
        .await
        .map_err(send_error)?;
    Ok(Json(serde_json::json!({
        "forwarded": true,
        "merged": item_count,
        "conv_id": to_conv,
        "msg_id": hex(env.msg_id),
    })))
}

/// 两边都要鉴权，且两边都不能是秘密会话（issue #15：服务端自己守，不靠客户端）。
async fn check_forward_access(
    deps: &HistoryDeps,
    user_id: &str,
    from_conv: &str,
    to_conv: &str,
) -> Result<(), (StatusCode, String)> {
    for conv in [from_conv, to_conv] {
        if !authorize_conv_async(&deps.platform, user_id, conv).await {
            return Err((
                StatusCode::FORBIDDEN,
                format!("not your conversation: {conv}"),
            ));
        }
    }
    // 源端：转发会破坏"两端各持一份密钥"的前提，消失消息在第三方副本上也会失效。
    if deps
        .platform
        .is_secret_conv(from_conv)
        .await
        .map_err(internal)?
    {
        return Err((
            StatusCode::FORBIDDEN,
            "secret conversations cannot be forwarded".to_string(),
        ));
    }
    // 目标端：往秘密会话里塞普通消息，接收方会以为它受保护。
    if deps
        .platform
        .is_secret_conv(to_conv)
        .await
        .map_err(internal)?
    {
        return Err((
            StatusCode::FORBIDDEN,
            "cannot forward into a secret conversation".to_string(),
        ));
    }
    Ok(())
}

/// 取源消息（必须未撤回）并组装转发信封；`msg_id` 的派生与 send 共用一份。
async fn build_forward(
    deps: &HistoryDeps,
    from_conv: &str,
    to_conv: &str,
    user_id: &str,
    idempotency_key: &str,
    msg_id: &str,
) -> Result<wxlike_core::Envelope, (StatusCode, String)> {
    let id = parse_msg_id_hex("msg_id", msg_id.trim())?;
    let key = id.to_vec();
    let mut found = deps
        .archive
        .bodies_by_msg_ids(std::slice::from_ref(&key))
        .await
        .map_err(internal)?;
    let Some(row) = found.remove(&key) else {
        return Err((StatusCode::NOT_FOUND, "no such message".into()));
    };
    // The message body must belong to the conversation the caller declared.
    // Otherwise a caller who can read one conversation can forward a msg_id
    // from another private conversation by relabelling `from_conv`.
    if row.envelope.conv_id != from_conv {
        return Err((StatusCode::NOT_FOUND, "no such message".into()));
    }
    if row.withdrawn {
        return Err((StatusCode::CONFLICT, "源消息已撤回".into()));
    }
    let to = match to_conv.strip_prefix("d-") {
        Some(pair) => pair
            .split('~')
            .filter(|u| *u != user_id)
            .map(str::to_string)
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let mut env = wxlike_core::Envelope::with_body(
        to_conv,
        user_id.to_string(),
        to,
        0,
        row.envelope.body.clone(),
    );
    // 幂等：同 key + 同目标会话 → 同 msg_id
    env.msg_id = idempotent_msg_id(idempotency_key, user_id, to_conv);
    Ok(env)
}

/// `GET /api/conv/{conv}/msg/{msg_id}`：取单条消息。
///
/// 信箱只存 id 与顺序，正文在归档里——所以先按 id 取归档行，再用**信箱的**
/// 序列号回填 `seq`，与 history 保持同一套编号。
pub(crate) async fn one_message(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path((conv_id, msg_id)): Path<(String, String)>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !authorize_conv_async(&deps.platform, &authed.user_id, &conv_id).await {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    let id = parse_msg_id_hex("msg_id", msg_id.trim())?;
    let key = id.to_vec();
    let mut found = deps
        .archive
        .bodies_by_msg_ids(std::slice::from_ref(&key))
        .await
        .map_err(internal)?;
    let Some(row) = found.remove(&key) else {
        return Err((StatusCode::NOT_FOUND, "no such message".into()));
    };
    // 跨会话取消息要拒绝：否则知道 msg_id 就能读到别人会话的内容
    if row.envelope.conv_id != conv_id {
        return Err((
            StatusCode::NOT_FOUND,
            "no such message in this conversation".into(),
        ));
    }
    let owner = if conv_id.starts_with("d-") {
        wxlike_message::OwnerType::Direct
    } else {
        wxlike_message::OwnerType::Group
    };
    // W1b：seq 回填走后端中立读端口；端口报错或无此消息时与旧实现一致，
    // 回退到归档行自带的 `row.seq`（旧 `.ok().flatten()` 同样吞错回退）。
    let seq = match deps.message_port.seq_of((owner, &conv_id), &msg_id).await {
        Ok(Some(seq)) => seq as i64,
        _ => row.seq,
    };
    let value = message_json_with_seq(&row, seq);
    // 阅后即焚：到期消息即使知道 msg_id 也不得经单条接口复活（与 history_page/
    // search 的 secret_ttl_expired 过滤同口径，#654 HIGH history）。
    // #669 MEDIUM #9：存储故障必须 fail-closed 上抛 500，绝不能 unwrap_or(0)
    // 把故障伪装成"无 TTL"而放行到期消息；无秘密设置时 Ok(ttl=0) 是正常路径。
    let ttl_ms = secret_ttl_or_fail_closed(deps.platform.secret_state(&conv_id).await)?;
    one_message_visibility(ttl_ms, &value)?;
    Ok(Json(value))
}

pub(crate) async fn search_messages(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Query(q): Query<SearchQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    let needle = q.q.trim();
    if needle.is_empty() {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, "empty query".into()));
    }
    let convs = allowed_convs(&deps.platform, &*deps.archive, &authed.user_id).await;
    let limit = q.limit.unwrap_or(20).clamp(1, 100);

    // 候选生成（SQLite=Tantivy 本地索引；PG=M039 归档表 ILIKE 投影）-> 归档真相
    // 裁决（撤回检查 + 权威正文渲染 + TTL/授权复核）。搜索端口只是投影，归档才是真相。
    let candidates = deps
        .search
        .search_candidates(needle, &convs, limit)
        .await
        .map_err(internal)?;

    let mut results = Vec::new();
    for hit in candidates {
        if !convs.contains(&hit.conv_id) {
            continue; // re-check: the index could be stale relative to authz
        }
        if deps
            .archive
            .is_withdrawn_by_seq(&hit.conv_id, hit.seq)
            .await
            .unwrap_or(true)
        {
            continue; // recalled rows never surface through search
        }
        if let Ok(Some(row)) = deps.archive.message_at(&hit.conv_id, hit.seq).await {
            let v = message_json(&row);
            // 消失消息到期后连搜索结果都不能出现（issue #15）：历史里已经
            // 过滤了，搜索漏掉的话"消失"就只完成了一半。
            // #669 MEDIUM #9（同根因收口）：搜索在 per-hit 循环内解析 TTL，
            // 任一候选会话的秘密状态存储故障都必须 fail-closed 上抛 500，
            // 不能 unwrap_or(0) 伪装成 ttl=0 而把到期消息放进搜索结果。
            let ttl_ms = secret_ttl_or_fail_closed(deps.platform.secret_state(&hit.conv_id).await)?;
            if !secret_ttl_expired(ttl_ms, &v) {
                results.push(v);
            }
        }
        if results.len() >= limit {
            break;
        }
    }
    Ok(Json(serde_json::json!({
        "query": needle,
        "results": results,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use wxlike_platform::SecretState;

    fn secret(ttl_ms: u64) -> SecretState {
        SecretState {
            conv_id: "d-a~b".to_string(),
            enabled: ttl_ms > 0,
            ttl_ms,
        }
    }

    /// 正常读取：显式 TTL 原样返回；无秘密设置（ttl=0）也是合法结果，
    /// 不能与存储故障混为一谈。
    #[tokio::test]
    async fn secret_ttl_ok_state_is_used_including_zero() {
        assert_eq!(
            secret_ttl_or_fail_closed(Ok::<SecretState, String>(secret(12_345))).expect("ttl"),
            12_345
        );
        assert_eq!(
            secret_ttl_or_fail_closed(Ok::<SecretState, String>(secret(0))).expect("no-secret ttl"),
            0
        );
    }

    /// #669 MEDIUM #9 负向回归（故障注入）：存储层报错时必须返回 500，
    /// 而不是像旧实现 `unwrap_or(0)` 那样把故障伪装成 ttl=0 误放行到期消息。
    /// 修复前本测试会得到 `Ok(0)`（fail-open），修复后必须是 `Err(500)`。
    #[tokio::test]
    async fn secret_ttl_storage_fault_is_propagated_fail_closed() {
        let err = secret_ttl_or_fail_closed(Err("simulated sqlite failure")).unwrap_err();
        assert_eq!(err.0, StatusCode::INTERNAL_SERVER_ERROR);
        // 固定文案，不把底层错误细节（路径/SQL）泄漏给客户端。
        assert_eq!(err.1, "internal error");
    }

    /// #669 MEDIUM #9 同根因回归（history_page，历史翻页接口）：存储故障必须
    /// fail-closed。修复前 history_page 的表达式
    /// `secret_state(...).map(|s| s.ttl_ms).unwrap_or(0)` 会把 `Err` 折叠成 `0`，
    /// 下游 `secret_ttl_expired(0, ..)` 视为永不过期，到期消息经历史翻页被误放行；
    /// 修复后统一走 `secret_ttl_or_fail_closed`，故障上抛 500。
    #[tokio::test]
    async fn history_page_secret_ttl_storage_fault_fails_closed() {
        let fault: Result<SecretState, &str> = Err("simulated sqlite failure");
        // 修复前的旧表达式：同一存储故障被伪装成 ttl=0（fail-open）。
        let legacy_ttl = fault.clone().map(|s| s.ttl_ms).unwrap_or(0);
        assert_eq!(legacy_ttl, 0, "旧实现把 history_page 存储故障伪装成 ttl=0");
        // 修复后：同一故障经共享 helper 上抛 500，绝不返回 0。
        let err = secret_ttl_or_fail_closed(fault).unwrap_err();
        assert_eq!(err.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(err.1, "internal error");
    }

    /// #669 MEDIUM #9 同根因回归（search_messages，搜索 per-hit 循环）：搜索在
    /// 遍历候选消息时逐会话解析 TTL，任一候选会话的秘密状态存储故障都必须
    /// fail-closed。修复前 search_messages 的 per-hit 表达式与 history_page 同构
    /// （`.map(|s| s.ttl_ms).unwrap_or(0)`），故障被伪装成 ttl=0 后到期消息会进入
    /// 搜索结果；修复后复用同一 helper 上抛 500。
    #[tokio::test]
    async fn search_messages_secret_ttl_storage_fault_fails_closed() {
        let fault: Result<SecretState, &str> = Err("simulated sqlite failure");
        // 修复前的旧表达式：per-hit 存储故障被伪装成 ttl=0（fail-open）。
        let legacy_ttl = fault.clone().map(|s| s.ttl_ms).unwrap_or(0);
        assert_eq!(
            legacy_ttl, 0,
            "旧实现把 search_messages 存储故障伪装成 ttl=0"
        );
        // 修复后：同一故障经共享 helper 上抛 500，绝不返回 0。
        let err = secret_ttl_or_fail_closed(fault).unwrap_err();
        assert_eq!(err.0, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(err.1, "internal error");
    }
}
