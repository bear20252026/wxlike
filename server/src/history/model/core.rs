//! 历史/搜索面的授权、行序列化与请求体/纯函数辅助。

use axum::http::StatusCode;
use wxlike_core::store::StoredMessage;
use wxlike_core::{MsgBody, MsgId};
// #684 3B-2f：群成员事实经 Platform 关系事实端口（rel_* 助手）访问。

use wxlike_platform::{ConversationAccess, Platform, PlatformState};

use super::super::HistoryArchivePort;

/// May `user_id` read conversation `conv_id`? Direct chats: the caller must
/// be one of the two id halves. Groups: platform membership. This check is
/// what keeps history/search from becoming a cross-tenant read primitive.
pub async fn authorize_conv(platform: &Platform, user_id: &str, conv_id: &str) -> bool {
    // 规则只有一份（`Platform::may_read_conv`）：媒体下载也要用它，
    // 两处各写一遍迟早漂移。
    platform.may_read_conv(user_id, conv_id).await
}

/// Async handler 入口用的授权闸：群成员关系是同步查库，放到 blocking pool，
/// 不占 Tokio worker；直聊只是 id 形状判断，原地完成。
pub async fn authorize_conv_async(platform: &PlatformState, user_id: &str, conv_id: &str) -> bool {
    if conv_id.starts_with("d-") {
        return authorize_conv(platform.as_ref(), user_id, conv_id).await;
    }
    authorize_conv(platform.as_ref(), user_id, conv_id).await
}

/// Every conversation whose messages `user_id` may see: their groups plus the
/// direct pairs they belong to that actually have rows.
///
/// # 已知性能债（审计第 5 轮挂账）
///
/// `list_conversations()` 是全表扫描，直聊会话只有 id 两半可查（store 的
/// `conversations` 表没有可下推的成员索引）。加 `conversations_of_user`
/// 或 members 索引要动 `crates/core`——不在本轮可改范围。当下先封顶单次
/// 请求的授权循环工作量：只看最近活跃的 [`MAX_DIRECT_CONV_SCAN`] 个
/// 会话，更旧的直聊不进搜索范围（history 与实时投递不受影响）。
pub const MAX_DIRECT_CONV_SCAN: usize = 500;

pub async fn allowed_convs(
    platform: &Platform,
    archive: &dyn HistoryArchivePort,
    user_id: &str,
) -> Vec<String> {
    let mut convs = platform
        .rel_groups_of_user(user_id)
        .await
        .unwrap_or_default();
    // 与旧实现 `if let Ok(all) = store.list_conversations()` 一致：归档会话列表
    // 故障时不阻断群聊可见性（群成员由 platform 权威裁决），仅跳过直聊补全。
    match archive.list_conversations().await {
        Ok(all) => {
            for conv in all.into_iter().take(MAX_DIRECT_CONV_SCAN) {
                if conv.id.starts_with("d-") && authorize_conv(platform, user_id, &conv.id).await {
                    convs.push(conv.id);
                }
            }
        }
        Err(err) => {
            tracing::warn!(
                error = %err,
                "allowed_convs: list archive conversations failed; direct convs skipped"
            );
        }
    }
    convs.sort();
    convs.dedup();
    convs
}

/// One history/search row in the wire shape the UI renders (mirrors the hub
/// event payload so the client maps both the same way).
pub fn message_json(row: &StoredMessage) -> serde_json::Value {
    message_json_with_seq(row, row.seq)
}

/// 消失消息判定：`ttl_ms == 0` 表示不消失；时间戳缺失时**不隐藏**。
pub(crate) fn secret_ttl_expired(ttl_ms: u64, v: &serde_json::Value) -> bool {
    if ttl_ms == 0 {
        return false;
    }
    match v["sent_at_ms"].as_u64() {
        None => false,
        Some(sent) => sent.saturating_add(ttl_ms) <= wxlike_core::types::now_ms(),
    }
}

/// 单条消息下发前的阅后即焚裁决（#654 HIGH history）：到期消息即使知道 msg_id
/// 也不得经 `one_message` 复活。到期统一回 404，不向已授权成员暴露"消息存在但过期"
/// 的差异（与本文件跨会话取消息一律 404 的反探测口径一致）。
pub(crate) fn one_message_visibility(
    ttl_ms: u64,
    value: &serde_json::Value,
) -> Result<(), (StatusCode, String)> {
    if secret_ttl_expired(ttl_ms, value) {
        return Err((StatusCode::NOT_FOUND, "no such message".into()));
    }
    Ok(())
}

/// 撤回前的消息归属裁决（#654 HIGH history）：消息必须存在、属于路径声明的会话、
/// 且作者为调用者。跨会话 msg_id 一律 404（不做存在性探针），非作者 403。
pub(crate) fn recall_target_authorize(
    stored: Option<&StoredMessage>,
    path_conv: &str,
    actor: &str,
) -> Result<(), (StatusCode, String)> {
    let Some(row) = stored else {
        return Err((StatusCode::NOT_FOUND, "no such message".into()));
    };
    if row.envelope.conv_id != path_conv {
        return Err((
            StatusCode::NOT_FOUND,
            "no such message in this conversation".into(),
        ));
    }
    if row.envelope.sender != actor {
        return Err((StatusCode::FORBIDDEN, "只能撤回自己的消息".into()));
    }
    Ok(())
}

/// 同上，但用调用方给的序列号（history 用信箱序列号，search 用归档 seq）。
pub fn message_json_with_seq(row: &StoredMessage, seq: i64) -> serde_json::Value {
    let env = &row.envelope;
    let mut v = serde_json::json!({
        "conv_id": env.conv_id,
        "seq": seq,
        "sender": env.sender,
        "to": env.to,
        "msg_id": hex(env.msg_id),
        "sent_at_ms": env.sent_at_ms,
        "withdrawn": row.withdrawn,
        "quote_of": env.quote_of.map(hex),
    });
    match &env.body {
        MsgBody::Text(t) => {
            v["kind"] = "text".into();
            v["text"] = t.as_str().into();
        }
        MsgBody::Bytes(b) => {
            v["kind"] = "image".into();
            v["media_id"] = String::from_utf8_lossy(b).into_owned().into();
        }
        MsgBody::Notice(n) => {
            v["kind"] = "system".into();
            v["text"] = n.as_str().into();
        }
        MsgBody::Recall { target } => {
            v["kind"] = "recall".into();
            v["target"] = hex(*target).into();
        }
        MsgBody::Custom { kind, payload } => {
            if kind == wxlike_core::msgmeta::rich_kind::VOICE {
                // 语音消息：存储形态是 Custom{kind:"msg.voice", payload:VoicePayload}，
                // 但对客户端的线格式必须是顶层 `kind:"voice"` + media_id/duration_ms/
                // waveform，不能把整条 payload 嵌在 `payload` 里让移动端当未知自定义
                // 类型渲染成 "[msg.voice]" 文本。
                v["kind"] = "voice".into();
                if let Some(media_id) = payload.get("media_id") {
                    v["media_id"] = media_id.clone();
                }
                if let Some(duration_ms) = payload.get("duration_ms") {
                    v["duration_ms"] = duration_ms.clone();
                }
                if let Some(waveform) = payload.get("waveform") {
                    v["waveform"] = waveform.clone();
                }
            } else {
                v["kind"] = kind.as_str().into();
                v["payload"] = payload.clone();
            }
        }
    }
    v
}

/// 语音发送的服务端边界：时长 1..=60_000ms（与 Android 录音上限一致），
/// 波形恰好 40 格、每格 0..=100。纯函数，handler 与集成测试共用同一份口径。
pub(crate) fn validate_voice_send(
    duration_ms: Option<u32>,
    waveform: Option<&[u8]>,
) -> Result<(u32, Vec<u8>), (StatusCode, String)> {
    const VOICE_MIN_MS: u32 = 1;
    const VOICE_MAX_MS: u32 = 60_000;
    const WAVEFORM_BARS: usize = 40;
    const WAVEFORM_MAX: u8 = 100;

    let duration = duration_ms.ok_or((
        StatusCode::BAD_REQUEST,
        "VOICE_DURATION_REQUIRED: kind=voice 必须带 duration_ms".to_string(),
    ))?;
    if !(VOICE_MIN_MS..=VOICE_MAX_MS).contains(&duration) {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "VOICE_DURATION_OUT_OF_RANGE: duration_ms 必须在 {VOICE_MIN_MS}..={VOICE_MAX_MS}"
            ),
        ));
    }
    let waveform = waveform.ok_or((
        StatusCode::BAD_REQUEST,
        "VOICE_WAVEFORM_REQUIRED: kind=voice 必须带 waveform（40 格 0..100）".to_string(),
    ))?;
    if waveform.len() != WAVEFORM_BARS {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "VOICE_WAVEFORM_LENGTH: waveform 必须恰好 {WAVEFORM_BARS} 格，实际 {}",
                waveform.len()
            ),
        ));
    }
    if let Some(bad) = waveform.iter().find(|b| **b > WAVEFORM_MAX) {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("VOICE_WAVEFORM_VALUE: 波形每格必须在 0..={WAVEFORM_MAX}，发现 {bad}"),
        ));
    }
    Ok((duration, waveform.to_vec()))
}

pub(crate) fn hex(id: MsgId) -> String {
    hex::encode(id)
}

#[derive(serde::Deserialize, Default)]
pub(crate) struct HistoryQuery {
    /// Exclusive upper bound; 0/absent = first (newest) page.
    pub(crate) before_seq: Option<i64>,
    pub(crate) limit: Option<usize>,
}

#[derive(serde::Deserialize)]
pub(crate) struct SendBody {
    /// 文本正文。`kind=="image"` 时可为空（图片走 `media_id`）。
    #[serde(default)]
    pub(crate) text: String,
    /// 消息种类：`text`（默认）/ `image` / `voice` / `file` / `sticker`。其它值在 handler 层 400。
    #[serde(default)]
    pub(crate) kind: Option<String>,
    /// 图片消息引用的媒体对象 id（`kind=="image"` 时必填）。
    /// 写库用历史模型既有的 `MsgBody::Bytes(media_id)` 序列化，
    /// `GET /api/history/{conv_id}` 原样读回为 `kind:"image", media_id`。
    #[serde(default)]
    pub(crate) media_id: Option<String>,
    /// 语音消息时长（毫秒）。`kind=="voice"` 时必填，服务端限定 1..=60_000。
    /// 落库进 `MsgBody::Custom{kind:"msg.voice", payload:VoicePayload}`，
    /// history/sync 读回时平铺为顶层 `duration_ms`。
    #[serde(default)]
    pub(crate) duration_ms: Option<u32>,
    /// 语音波形：恰好 40 个 `0..=100` 整数（相对响度）。`kind=="voice"` 时必填。
    /// 与 `duration_ms` 一起进 voice payload，读回时原样平铺，客户端不得当文本渲染。
    #[serde(default)]
    pub(crate) waveform: Option<Vec<u8>>,
    /// 文件消息展示名。`kind=="file"` 时必填，不含路径分隔符。
    #[serde(default)]
    pub(crate) name: Option<String>,
    /// 文件字节数。`kind=="file"` 时可选：缺省取媒体对象实际大小，给出则必须一致。
    #[serde(default)]
    pub(crate) size: Option<u64>,
    /// 文件 SHA-256。`kind=="file"` 时可选：缺省取媒体对象 digest，给出则必须一致。
    #[serde(default)]
    pub(crate) sha256: Option<String>,
    /// 表情包名。`kind=="sticker"` 时可选，缺省 `default`。
    #[serde(default)]
    pub(crate) pack: Option<String>,
    /// 表情 id。`kind=="sticker"` 时必填。
    #[serde(default)]
    pub(crate) sticker: Option<String>,
    /// 幂等键：同一个键重试会落在**同一条消息**上（msg_id 由它派生）。
    #[serde(default)]
    pub(crate) idempotency_key: Option<String>,
    /// #331：引用回复——被引用消息的 `msg_id`（hex，32 个字符 = 16 字节）。
    ///
    /// 只是 HTTP 面的透传入口：解出来之后塞进 `Envelope.quote_of`，线格式、
    /// 落库（`crates/core/src/store.rs` 的 `quote_of` 列）与读回
    /// （`message_json` 的 `quote_of`）早就有了，不需要再加一层。
    /// 空串按"不带引用"处理，口径与 `idempotency_key` 一致。
    #[serde(default)]
    pub(crate) quote_of: Option<String>,
}

/// msg_id 的 hex 解码 + 形状校验。
///
/// 字符集与奇偶长度由 `hex` crate 判，长度由 16 字节定长数组的 `try_into`
/// 判——不在这里手写 `len() == 32`，参照 `crates/features/media/src/ids.rs`
/// 的 `is_sha256_hex`（那里也是"长度 + 字符集"两件事各自交给唯一的真相源）。
pub(crate) fn parse_msg_id_hex(field: &str, value: &str) -> Result<MsgId, (StatusCode, String)> {
    let bad = |why: &str| {
        (
            StatusCode::BAD_REQUEST,
            format!("{field} {why} (32 hex characters)"),
        )
    };
    let bytes = hex::decode(value.trim()).map_err(|_| bad("must be hex"))?;
    bytes
        .as_slice()
        .try_into()
        .map_err(|_| bad("must be 16 bytes"))
}

/// 幂等键 → 稳定的 msg_id（`key + user + conv` 的 SHA-256 前 16 字节）。
/// 同一个键重试要落在同一条消息上，所以派生方式必须是**唯一的一份**。
pub(crate) fn idempotent_msg_id(key: &str, user: &str, conv: &str) -> MsgId {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in [key, user, conv] {
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut id: MsgId = [0u8; 16];
    id.copy_from_slice(&digest[..16]);
    id
}

#[derive(serde::Deserialize)]
pub(crate) struct RecallBody {
    pub(crate) msg_id: String,
}

#[derive(serde::Deserialize)]
pub(crate) struct ForwardBody {
    pub(crate) from_conv: String,
    pub(crate) to_conv: String,
    pub(crate) msg_id: String,
    pub(crate) idempotency_key: String,
}

#[derive(serde::Deserialize)]
pub(crate) struct SecretSendBody {
    pub(crate) peer: String,
    pub(crate) sender_device: String,
    pub(crate) pre_key: bool,
    pub(crate) body: String,
    #[serde(default)]
    pub(crate) idempotency_key: Option<String>,
}

#[derive(serde::Deserialize)]
pub(crate) struct ReadReceiptBody {
    pub(crate) msg_id: String,
}

#[derive(serde::Deserialize)]
pub(crate) struct MergeForwardBody {
    #[serde(default)]
    pub(crate) items: Vec<serde_json::Value>,
    /// `msg_ids`（catalog/客户端命令面的 StrList）由服务端从归档取权威快照；
    /// 直接 HTTP 调用方仍可传 `items` 快照（两条入口同一校验口径）。
    #[serde(default)]
    pub(crate) msg_ids: Vec<String>,
    #[serde(default)]
    pub(crate) idempotency_key: Option<String>,
}

#[derive(serde::Deserialize, Default)]
pub(crate) struct SearchQuery {
    pub(crate) q: String,
    pub(crate) limit: Option<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn parse_msg_id_hex_accepts_32_hex_and_trims_whitespace() {
        let id = parse_msg_id_hex("msg_id", "  0123456789abcdef0123456789abcdef  ").unwrap();
        assert_eq!(id[0], 0x01);
        assert_eq!(id[15], 0xef);
    }

    #[tokio::test]
    async fn parse_msg_id_hex_rejects_non_hex_with_400_and_field() {
        let err = parse_msg_id_hex("msg_id", "zzzz").unwrap_err();
        assert_eq!(err.0, StatusCode::BAD_REQUEST);
        assert!(err.1.contains("msg_id"), "错误应带字段名：{}", err.1);
        assert!(err.1.contains("must be hex"), "{}", err.1);
    }

    #[tokio::test]
    async fn parse_msg_id_hex_rejects_wrong_byte_length_with_400() {
        // 16 个 hex 字符 = 8 字节，不是 16 字节定长 MsgId。
        let err = parse_msg_id_hex("msg_id", "0123456789abcdef").unwrap_err();
        assert_eq!(err.0, StatusCode::BAD_REQUEST);
        assert!(err.1.contains("must be 16 bytes"), "{}", err.1);
    }

    #[tokio::test]
    async fn parse_msg_id_hex_rejects_empty_string() {
        let err = parse_msg_id_hex("msg_id", "").unwrap_err();
        assert_eq!(err.0, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn one_message_visibility_hides_expired_secret_and_allows_fresh() {
        // ttl=0（非秘密会话）一律放行。
        assert!(one_message_visibility(0, &serde_json::json!({"sent_at_ms": 1})).is_ok());
        // 到期：sent 很早 + 短 ttl → 404（不得经单条接口复活阅后即焚消息）。
        let expired = serde_json::json!({"sent_at_ms": 1});
        let err = one_message_visibility(100, &expired).unwrap_err();
        assert_eq!(err.0, StatusCode::NOT_FOUND);
        // 未到期：当前时间 + 长 ttl → Ok。
        let fresh = serde_json::json!({"sent_at_ms": wxlike_core::types::now_ms()});
        assert!(one_message_visibility(60_000, &fresh).is_ok());
    }

    fn sample_stored(conv: &str, sender: &str) -> StoredMessage {
        StoredMessage {
            seq: 1,
            envelope: wxlike_core::Envelope::with_body(
                conv,
                sender,
                Vec::new(),
                1,
                MsgBody::Text("x".into()),
            ),
            sealed: false,
            withdrawn: false,
        }
    }

    #[tokio::test]
    async fn recall_target_authorize_requires_exact_conv_and_author() {
        // 不存在 → 404。
        assert_eq!(
            recall_target_authorize(None, "d-a~b", "alice")
                .unwrap_err()
                .0,
            StatusCode::NOT_FOUND
        );
        // 消息属于别的会话 → 404（不暴露存在性）。
        let other_conv = sample_stored("d-c~d", "alice");
        let err = recall_target_authorize(Some(&other_conv), "d-a~b", "alice").unwrap_err();
        assert_eq!(err.0, StatusCode::NOT_FOUND);
        // 同会话但非作者 → 403。
        let other_sender = sample_stored("d-a~b", "bob");
        let err = recall_target_authorize(Some(&other_sender), "d-a~b", "alice").unwrap_err();
        assert_eq!(err.0, StatusCode::FORBIDDEN);
        // 同会话 + 作者本人 → Ok。
        let mine = sample_stored("d-a~b", "alice");
        assert!(recall_target_authorize(Some(&mine), "d-a~b", "alice").is_ok());
    }
}
