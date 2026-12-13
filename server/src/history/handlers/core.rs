//! 历史/搜索路由处理器：分页、发送、撤回、转发、单条取消息与搜索。

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use wxlike_core::{Envelope, MsgBody, MsgId, Store};
use wxlike_platform::extract::ApiJson;
use wxlike_platform::{ConversationAccess, GovernanceGate, MailboxRead};

use super::super::model::{
    allowed_convs, authorize_conv, hex, idempotent_msg_id, message_json, message_json_with_seq,
    parse_msg_id_hex, secret_ttl_expired, validate_voice_send, ForwardBody, HistoryQuery,
    RecallBody, SearchQuery, SendBody,
};
use super::super::{HistoryAuth, HistoryDeps};
use crate::history_archive;

/// 5xx 的统一出口：底层错误（SQLite/邮箱/hub）的原文可能带文件路径、
/// SQL 文本或锁细节，**不进响应体**——全量落日志，客户端拿固定一句。
/// 审计第 5 轮：此前各 handler 直接 `e.to_string()`。
fn internal(err: impl std::fmt::Display) -> (StatusCode, String) {
    tracing::error!(error = %err, "history/search handler failed");
    (StatusCode::INTERNAL_SERVER_ERROR, "internal error".into())
}

pub(crate) async fn history_page(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    Query(q): Query<HistoryQuery>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !authorize_conv(&deps.platform, &authed.user_id, &conv_id) {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let before = q.before_seq.unwrap_or(0);
    let owner = deps
        .platform
        .owner_kind_of(&conv_id)
        .unwrap_or(wxlike_message::OwnerType::Group);

    // P3：**信箱决定顺序**，归档只提供正文。
    // 这样翻页游标是会话内序列号（1,2,3…），与未读/同步用的是同一套编号；
    // 归档的全局 seq 不再泄露给客户端。
    //
    // 消失消息（P4 / issue #15）：服务端不持明文，但**必须**守住"到点不再
    // 下发"这条线，否则换设备或重装后拉历史会让消失的消息复活。
    let ttl_ms = deps
        .platform
        .secret_state(&conv_id)
        .map(|s| s.ttl_ms)
        .unwrap_or(0);
    let (page, next) = deps
        .mailbox
        .fetch_before((owner, &conv_id), before.max(0) as u64, limit)
        .map_err(internal)?;

    if page.is_empty() {
        // 老数据（镜像之前写入的）没有信箱行：退回归档分页，保证历史不丢
        let (rows, next) = deps
            .store
            .page_messages(&conv_id, before, limit)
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

    let messages = history_archive::read_page(&deps.store, &conv_id, &page, ttl_ms).await?;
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
fn resolve_quote(
    store: &Store,
    conv_id: &str,
    raw: Option<&str>,
) -> Result<Option<MsgId>, (StatusCode, String)> {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let id = parse_msg_id_hex("quote_of", raw)?;
    let key = id.to_vec();
    let mut found = store
        .by_msg_ids(std::slice::from_ref(&key))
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

fn send_error(error: anyhow::Error) -> (StatusCode, String) {
    if error.is::<wxlike_net::mq_hub::QuoteReplayConflict>() {
        (StatusCode::CONFLICT, error.to_string())
    } else {
        internal(error)
    }
}

/// HTTP 发送的幂等重放：同一个 key 的第二次请求不能再生成新的
/// `sent_at_ms`，否则 hub 的完整 envelope 比较会把一次正常重试判成冲突。
///
/// 这里只看**调用方提供且可比较的字段**（会话、发送者、收件人、正文、引用）；
/// `seq`/`msg_id`/`sent_at_ms` 是服务端生成或派生的，不参与。语义与 hub 的
/// `replay_matches` 分工：hub 防的是“同一 msg_id 换内容”的伪造帧；HTTP 这一层
/// 防的是“同一幂等键换请求”的冲突，同时让同请求重试稳定返回原 msg_id。
fn http_send_replay(
    deps: &HistoryDeps,
    env: &Envelope,
) -> Result<Option<MsgId>, (StatusCode, String)> {
    let Some(stored) = deps.store.message_by_id(&env.msg_id).map_err(internal)? else {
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

fn send_ok(conv_id: &str, msg_id: MsgId) -> Json<serde_json::Value> {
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

/// `POST /api/conv/{conv}/send`：HTTP 控制面的发消息入口。
///
/// 走的是 hub 的入站路径（`HubHandle::submit`），因此投递策略、落库、
/// 镜像信箱、扇出与 QUIC 帧**完全一致**——不另写一套发送逻辑。
pub(crate) async fn send_message(
    State(deps): State<Arc<HistoryDeps>>,
    authed: HistoryAuth,
    Path(conv_id): Path<String>,
    ApiJson(body): ApiJson<SendBody>,
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    if !authorize_conv(&deps.platform, &authed.user_id, &conv_id) {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    // kind 只接受 text（默认）/ image / voice；其它值 400，不静默当文本发。
    let kind = body.kind.as_deref().unwrap_or("text").trim();
    if !matches!(kind, "text" | "image" | "voice") {
        return Err((StatusCode::BAD_REQUEST, "unsupported message kind".into()));
    }
    // 引用先校验再发送：非法引用在这里就 4xx，绝不落到 hub
    let quote = resolve_quote(&deps.store, &conv_id, body.quote_of.as_deref())?;

    // 直聊必须显式给收件人：hub 对非群会话按 `env.to` 投递
    let to = match conv_id.strip_prefix("d-") {
        Some(pair) => pair
            .split('~')
            .filter(|u| *u != authed.user_id)
            .map(str::to_string)
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };

    let mut env = if kind == "image" {
        // 图片 ingress（mobile messaging.send(kind:"image", media_id)）：
        // 1) media_id 必填，缺失 400 MEDIA_ID_REQUIRED；
        // 2) media 必须存在且 owner 是当前用户（会话成员资格已由上面 authorize_conv 守住）；
        // 3) 用历史模型既有的 MsgBody::Bytes 序列化，hub 落库/扇出/审计与文本同路径，
        //    GET /api/history/{conv_id} 经 message_json 原样读回 kind=image/media_id。
        let media_id = body
            .media_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or((StatusCode::BAD_REQUEST, "MEDIA_ID_REQUIRED".to_string()))?;
        let media = deps.media.as_ref().ok_or((
            StatusCode::NOT_IMPLEMENTED,
            "MEDIA_PLANE_NOT_CONFIGURED".to_string(),
        ))?;
        let record = media.object(media_id).map_err(|err| match err {
            wxlike_media::MediaError::NotFound => {
                (StatusCode::NOT_FOUND, "MEDIA_NOT_FOUND".to_string())
            }
            wxlike_media::MediaError::Forbidden => {
                (StatusCode::FORBIDDEN, "MEDIA_FORBIDDEN".to_string())
            }
            _ => (StatusCode::FORBIDDEN, "MEDIA_NOT_ACCESSIBLE".to_string()),
        })?;
        if record.owner != authed.user_id {
            return Err((StatusCode::FORBIDDEN, "MEDIA_NOT_OWNED".to_string()));
        }
        Envelope::with_body(
            &conv_id,
            authed.user_id.clone(),
            to,
            0,
            MsgBody::Bytes(media_id.as_bytes().to_vec()),
        )
    } else if kind == "voice" {
        // 语音 ingress（mobile send_voice）：
        // 1) media_id 必填；2) media 存在且 owner 是发送者（成员资格已由上面
        //    authorize_conv 守住）；3) 媒体用途为 voice 或 MIME 为 audio/*；
        // 4) duration_ms 1..=60s、waveform 恰好 40 格 0..=100。
        // 全部通过后用既有 MsgBody::Custom{kind:"msg.voice", payload:VoicePayload}
        // 落库——hub/信箱/扇出与其它内容帧同路径，history 经 message_json 平铺读回。
        let media_id = body
            .media_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or((StatusCode::BAD_REQUEST, "MEDIA_ID_REQUIRED".to_string()))?;
        let media = deps.media.as_ref().ok_or((
            StatusCode::NOT_IMPLEMENTED,
            "MEDIA_PLANE_NOT_CONFIGURED".to_string(),
        ))?;
        let record = media.object(media_id).map_err(|err| match err {
            wxlike_media::MediaError::NotFound => {
                (StatusCode::NOT_FOUND, "MEDIA_NOT_FOUND".to_string())
            }
            wxlike_media::MediaError::Forbidden => {
                (StatusCode::FORBIDDEN, "MEDIA_FORBIDDEN".to_string())
            }
            _ => (StatusCode::FORBIDDEN, "MEDIA_NOT_ACCESSIBLE".to_string()),
        })?;
        if record.owner != authed.user_id {
            return Err((StatusCode::FORBIDDEN, "MEDIA_NOT_OWNED".to_string()));
        }
        let audio_mime = record.mime.starts_with("audio/");
        let voice_purpose = matches!(
            media.object_purpose(media_id),
            Ok(Some(wxlike_media::Purpose::Voice))
        );
        if !audio_mime && !voice_purpose {
            return Err((
                StatusCode::BAD_REQUEST,
                "MEDIA_NOT_VOICE: 语音消息只能引用 audio/* 或 purpose=voice 的媒体".to_string(),
            ));
        }
        let (duration_ms, waveform) =
            validate_voice_send(body.duration_ms, body.waveform.as_deref())?;
        let voice = wxlike_core::msgmeta::VoicePayload {
            media_id: media_id.to_string(),
            duration_ms,
            waveform,
            asr: None,
        };
        voice
            .validate()
            .map_err(|e| (StatusCode::BAD_REQUEST, format!("VOICE_INVALID: {e}")))?;
        let payload = serde_json::to_value(&voice).map_err(internal)?;
        Envelope::with_body(
            &conv_id,
            authed.user_id.clone(),
            to,
            0,
            MsgBody::Custom {
                kind: wxlike_core::msgmeta::rich_kind::VOICE.to_string(),
                payload,
            },
        )
    } else {
        let text = body.text.trim();
        if text.is_empty() || text.chars().count() > 5_000 {
            return Err((StatusCode::UNPROCESSABLE_ENTITY, "text required".into()));
        }
        Envelope::direct(&conv_id, authed.user_id.clone(), to, 0, text.to_string())
    };
    if let Some(quote) = quote {
        env = env.quoted(quote);
    }
    let idempotency_key = body
        .idempotency_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string);
    if let Some(key) = idempotency_key.as_deref() {
        env.msg_id = idempotent_msg_id(key, &authed.user_id, &conv_id);
        if let Some(msg_id) = http_send_replay(&deps, &env)? {
            return Ok(send_ok(&conv_id, msg_id));
        }
    }

    if let Err(error) = deps.hub.submit(&authed.user_id, &env).await {
        // 并发重试可能两边都先读到“未落库”，后到的那次会在 hub 的
        // 完整 envelope 比较上输给 sent_at_ms。这里回读一次已落库的原消息：
        // 请求字段一致就按成功重放返回，不一致仍然 409。
        if idempotency_key.is_some() && error.is::<wxlike_net::mq_hub::QuoteReplayConflict>() {
            if let Some(msg_id) = http_send_replay(&deps, &env)? {
                return Ok(send_ok(&conv_id, msg_id));
            }
        }
        return Err(send_error(error));
    }

    Ok(send_ok(&conv_id, env.msg_id))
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
    if !authorize_conv(&deps.platform, &authed.user_id, &conv_id) {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    let id = hex::decode(body.msg_id.trim())
        .map_err(|_| (StatusCode::BAD_REQUEST, "msg_id must be hex".to_string()))?;
    if id.len() != 16 {
        return Err((StatusCode::BAD_REQUEST, "msg_id must be 16 bytes".into()));
    }
    let mut target: MsgId = [0u8; 16];
    target.copy_from_slice(&id);

    let author = deps.store.author_of(&id).map_err(internal)?;
    match author {
        None => return Err((StatusCode::NOT_FOUND, "no such message".into())),
        Some(author) if author != authed.user_id => {
            return Err((StatusCode::FORBIDDEN, "只能撤回自己的消息".into()))
        }
        Some(_) => {}
    }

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
) -> Result<Json<serde_json::Value>, (StatusCode, String)> {
    // 路径与 body 都带目标会话：不一致说明调用方拼错了，宁可 400 也别猜
    if body.to_conv != to_conv {
        return Err((StatusCode::BAD_REQUEST, "to_conv 与路径不一致".to_string()));
    }
    check_forward_access(&deps, &authed.user_id, &body.from_conv, &to_conv)?;
    let env = build_forward(
        &deps,
        &body.from_conv,
        &to_conv,
        &authed.user_id,
        &body.idempotency_key,
        &body.msg_id,
    )?;

    // 转发与 send 共用同一套幂等派生：同一个 key 的第二次请求不能再生成新的
    // `sent_at_ms`，否则 hub 的完整 envelope 比较会把正常重试判成冲突。先回读
    // 已落库的转发，同请求直接返回原 msg_id；并发输掉的一方如实回 409，重试
    // 会回到已落库的那条。
    if let Some(msg_id) = http_send_replay(&deps, &env)? {
        return Ok(forward_ok(&to_conv, msg_id));
    }
    deps.hub
        .submit(&authed.user_id, &env)
        .await
        .map_err(send_error)?;
    Ok(forward_ok(&to_conv, env.msg_id))
}

/// 两边都要鉴权，且两边都不能是秘密会话（issue #15：服务端自己守，不靠客户端）。
fn check_forward_access(
    deps: &HistoryDeps,
    user_id: &str,
    from_conv: &str,
    to_conv: &str,
) -> Result<(), (StatusCode, String)> {
    for conv in [from_conv, to_conv] {
        if !authorize_conv(&deps.platform, user_id, conv) {
            return Err((
                StatusCode::FORBIDDEN,
                format!("not your conversation: {conv}"),
            ));
        }
    }
    // 源端：转发会破坏"两端各持一份密钥"的前提，消失消息在第三方副本上也会失效。
    if deps.platform.is_secret_conv(from_conv).map_err(internal)? {
        return Err((
            StatusCode::FORBIDDEN,
            "secret conversations cannot be forwarded".to_string(),
        ));
    }
    // 目标端：往秘密会话里塞普通消息，接收方会以为它受保护。
    if deps.platform.is_secret_conv(to_conv).map_err(internal)? {
        return Err((
            StatusCode::FORBIDDEN,
            "cannot forward into a secret conversation".to_string(),
        ));
    }
    Ok(())
}

/// 取源消息（必须未撤回）并组装转发信封；`msg_id` 的派生与 send 共用一份。
fn build_forward(
    deps: &HistoryDeps,
    from_conv: &str,
    to_conv: &str,
    user_id: &str,
    idempotency_key: &str,
    msg_id: &str,
) -> Result<wxlike_core::Envelope, (StatusCode, String)> {
    let id = hex::decode(msg_id.trim())
        .map_err(|_| (StatusCode::BAD_REQUEST, "msg_id must be hex".to_string()))?;
    let mut found = deps
        .store
        .by_msg_ids(std::slice::from_ref(&id))
        .map_err(internal)?;
    let Some(row) = found.remove(&id) else {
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
    if !authorize_conv(&deps.platform, &authed.user_id, &conv_id) {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()));
    }
    let id = hex::decode(msg_id.trim())
        .map_err(|_| (StatusCode::BAD_REQUEST, "msg_id must be hex".to_string()))?;
    let mut found = deps
        .store
        .by_msg_ids(std::slice::from_ref(&id))
        .map_err(internal)?;
    let Some(row) = found.remove(&id) else {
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
    let seq = deps
        .mailbox
        .seq_of((owner, &conv_id), &msg_id)
        .ok()
        .flatten()
        .map(|s| s as i64)
        .unwrap_or(row.seq);
    Ok(Json(message_json_with_seq(&row, seq)))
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
    let convs = allowed_convs(&deps.platform, &deps.store, &authed.user_id);
    let limit = q.limit.unwrap_or(20).clamp(1, 100);

    // index search (candidate generation) -> store truth (withdraw check +
    // authoritative rendering). The index is a projection; the store rules.
    let candidates = deps
        .search
        .search(needle, &convs, limit)
        .map_err(internal)?;

    let mut results = Vec::new();
    for hit in candidates {
        if !convs.contains(&hit.conv_id) {
            continue; // re-check: the index could be stale relative to authz
        }
        if deps
            .store
            .is_withdrawn_by_seq(&hit.conv_id, hit.seq)
            .unwrap_or(true)
        {
            continue; // recalled rows never surface through search
        }
        if let Ok(Some(row)) = deps.store.message_at(&hit.conv_id, hit.seq) {
            let v = message_json(&row);
            // 消失消息到期后连搜索结果都不能出现（issue #15）：历史里已经
            // 过滤了，搜索漏掉的话"消失"就只完成了一半。
            let ttl_ms = deps
                .platform
                .secret_state(&hit.conv_id)
                .map(|s| s.ttl_ms)
                .unwrap_or(0);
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
