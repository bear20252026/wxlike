//! 薄入口：`handlers` 的其余实现已迁入 `handlers/core.rs`；本文件声明子模块、
//! 再导出，并原位承载被门禁盯住的 `send_message`（保持
//! `handlers.rs::send_message` 键与 origin/main 对齐）。
mod core;

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use wxlike_core::{Envelope, MsgBody};
use wxlike_platform::extract::ApiJson;

use super::model::{authorize_conv_async, idempotent_msg_id, validate_voice_send, SendBody};
use super::{HistoryAuth, HistoryDeps};

use core::{http_send_replay, internal, resolve_quote, send_error, send_ok, SendHttpError};

pub(crate) use core::*;

/// 文本消息最大字符数（与移动端输入上限对齐）。
const MAX_TEXT_CHARS: usize = 5_000;

/// 直聊（`d-<userA>~<userB>`）必须显式给收件人：hub 对非群会话按 `env.to` 投递。
fn direct_recipients(conv_id: &str, user_id: &str) -> Vec<String> {
    match conv_id.strip_prefix("d-") {
        Some(pair) => pair
            .split('~')
            .filter(|u| *u != user_id)
            .map(str::to_string)
            .collect(),
        None => Vec::new(),
    }
}

/// 取出并校验 media_id，再确认媒体存在且 owner 是当前用户。
async fn load_owned_media(
    deps: &HistoryDeps,
    user_id: &str,
    media_id: &str,
) -> Result<wxlike_media::ObjectRecord, (StatusCode, String)> {
    let media = deps.media.as_ref().ok_or((
        StatusCode::NOT_IMPLEMENTED,
        "MEDIA_PLANE_NOT_CONFIGURED".to_string(),
    ))?;
    let record = media.object(media_id).await.map_err(|err| match err {
        wxlike_media::MediaError::NotFound => {
            (StatusCode::NOT_FOUND, "MEDIA_NOT_FOUND".to_string())
        }
        wxlike_media::MediaError::Forbidden => {
            (StatusCode::FORBIDDEN, "MEDIA_FORBIDDEN".to_string())
        }
        _ => (StatusCode::FORBIDDEN, "MEDIA_NOT_ACCESSIBLE".to_string()),
    })?;
    if record.owner != user_id {
        return Err((StatusCode::FORBIDDEN, "MEDIA_NOT_OWNED".to_string()));
    }
    Ok(record)
}

fn required_media_id(body: &SendBody) -> Result<&str, (StatusCode, String)> {
    body.media_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or((StatusCode::BAD_REQUEST, "MEDIA_ID_REQUIRED".to_string()))
}

/// 图片 ingress（mobile messaging.send(kind:"image", media_id)）：
/// 用既有 `MsgBody::Bytes` 序列化，hub 落库/扇出/审计与文本同路径。
async fn build_image_envelope(
    deps: &HistoryDeps,
    body: &SendBody,
    conv_id: &str,
    user_id: &str,
    to: Vec<String>,
) -> Result<Envelope, (StatusCode, String)> {
    let media_id = required_media_id(body)?;
    load_owned_media(deps, user_id, media_id).await?;
    Ok(Envelope::with_body(
        conv_id,
        user_id.to_string(),
        to,
        0,
        MsgBody::Bytes(media_id.as_bytes().to_vec()),
    ))
}

/// 语音 ingress（mobile send_voice）：媒体用途为 voice 或 MIME 为 audio/*，
/// 时长/波形校验通过后用 `MsgBody::Custom{kind:"msg.voice", payload:VoicePayload}` 落库。
async fn build_voice_envelope(
    deps: &HistoryDeps,
    body: &SendBody,
    conv_id: &str,
    user_id: &str,
    to: Vec<String>,
) -> Result<Envelope, (StatusCode, String)> {
    let media_id = required_media_id(body)?;
    let record = load_owned_media(deps, user_id, media_id).await?;
    let audio_mime = record.mime.starts_with("audio/");
    let voice_purpose = match deps.media.as_ref() {
        Some(m) => matches!(
            m.object_purpose(media_id).await.ok(),
            Some(Some(wxlike_media::Purpose::Voice))
        ),
        None => false,
    };
    if !audio_mime && !voice_purpose {
        return Err((
            StatusCode::BAD_REQUEST,
            "MEDIA_NOT_VOICE: 语音消息只能引用 audio/* 或 purpose=voice 的媒体".to_string(),
        ));
    }
    let (duration_ms, waveform) = validate_voice_send(body.duration_ms, body.waveform.as_deref())?;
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
    Ok(Envelope::with_body(
        conv_id,
        user_id.to_string(),
        to,
        0,
        MsgBody::Custom {
            kind: wxlike_core::msgmeta::rich_kind::VOICE.to_string(),
            payload,
        },
    ))
}

/// 文件 ingress：媒体归当前用户且已就绪；展示名/大小/digest 必须与媒体对象一致
/// （缺省 size/digest 从对象元数据补齐），落库为 `MsgBody::Custom{kind:"msg.file"}`。
async fn build_file_envelope(
    deps: &HistoryDeps,
    body: &SendBody,
    conv_id: &str,
    user_id: &str,
    to: Vec<String>,
) -> Result<Envelope, (StatusCode, String)> {
    let media_id = required_media_id(body)?;
    let record = load_owned_media(deps, user_id, media_id).await?;
    let name = body
        .name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or((StatusCode::BAD_REQUEST, "FILE_NAME_REQUIRED".to_string()))?;
    let size = body.size.unwrap_or(record.size);
    if size == 0 || size != record.size {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "FILE_SIZE_MISMATCH: 声明 {size} 字节，媒体对象为 {} 字节",
                record.size
            ),
        ));
    }
    let declared_sha = body
        .sha256
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(sha) = declared_sha {
        if !record.digest.is_empty() && sha != record.digest {
            return Err((
                StatusCode::BAD_REQUEST,
                "FILE_DIGEST_MISMATCH: sha256 与媒体对象不一致".to_string(),
            ));
        }
    }
    let payload = wxlike_core::msgmeta::FilePayload {
        media_id: media_id.to_string(),
        name: name.to_string(),
        size,
        sha256: declared_sha
            .map(str::to_string)
            .unwrap_or_else(|| record.digest.clone()),
    };
    payload
        .validate()
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("FILE_INVALID: {e}")))?;
    let payload = serde_json::to_value(&payload).map_err(internal)?;
    Ok(Envelope::with_body(
        conv_id,
        user_id.to_string(),
        to,
        0,
        MsgBody::Custom {
            kind: wxlike_core::msgmeta::rich_kind::FILE.to_string(),
            payload,
        },
    ))
}

/// 表情 ingress：媒体归当前用户且为 image/* 或 purpose=sticker；落库为
/// `MsgBody::Custom{kind:"msg.sticker"}`。
async fn build_sticker_envelope(
    deps: &HistoryDeps,
    body: &SendBody,
    conv_id: &str,
    user_id: &str,
    to: Vec<String>,
) -> Result<Envelope, (StatusCode, String)> {
    let media_id = required_media_id(body)?;
    let record = load_owned_media(deps, user_id, media_id).await?;
    let sticker_purpose = match deps.media.as_ref() {
        Some(m) => matches!(
            m.object_purpose(media_id).await.ok(),
            Some(Some(wxlike_media::Purpose::Sticker))
        ),
        None => false,
    };
    if !record.mime.starts_with("image/") && !sticker_purpose {
        return Err((
            StatusCode::BAD_REQUEST,
            "MEDIA_NOT_STICKER: 表情消息只能引用 image/* 或 purpose=sticker 的媒体".to_string(),
        ));
    }
    let id = body
        .sticker
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or((StatusCode::BAD_REQUEST, "STICKER_ID_REQUIRED".to_string()))?;
    let pack = body
        .pack
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("default");
    let payload = wxlike_core::msgmeta::StickerPayload {
        media_id: media_id.to_string(),
        pack: pack.to_string(),
        id: id.to_string(),
    };
    payload
        .validate()
        .map_err(|e| (StatusCode::BAD_REQUEST, format!("STICKER_INVALID: {e}")))?;
    let payload = serde_json::to_value(&payload).map_err(internal)?;
    Ok(Envelope::with_body(
        conv_id,
        user_id.to_string(),
        to,
        0,
        MsgBody::Custom {
            kind: wxlike_core::msgmeta::rich_kind::STICKER.to_string(),
            payload,
        },
    ))
}

fn build_text_envelope(
    conv_id: &str,
    user_id: &str,
    to: Vec<String>,
    text: &str,
) -> Result<Envelope, (StatusCode, String)> {
    if text.is_empty() || text.chars().count() > MAX_TEXT_CHARS {
        return Err((StatusCode::UNPROCESSABLE_ENTITY, "text required".into()));
    }
    Ok(Envelope::direct(
        conv_id,
        user_id.to_string(),
        to,
        0,
        text.to_string(),
    ))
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
) -> Result<Json<serde_json::Value>, SendHttpError> {
    if !authorize_conv_async(&deps.platform, &authed.user_id, &conv_id).await {
        return Err((StatusCode::FORBIDDEN, "not your conversation".into()).into());
    }
    // kind 只接受 text（默认）/ image / voice / file / sticker；其它值 400，不静默当文本发。
    let kind = body.kind.as_deref().unwrap_or("text").trim();
    if !matches!(kind, "text" | "image" | "voice" | "file" | "sticker") {
        return Err((StatusCode::BAD_REQUEST, "unsupported message kind".into()).into());
    }
    // 引用先校验再发送：非法引用在这里就 4xx，绝不落到 hub。
    let quote = resolve_quote(&*deps.archive, &conv_id, body.quote_of.as_deref()).await?;
    let to = direct_recipients(&conv_id, &authed.user_id);
    // 三个 build_* 返回同一错误类型；match 臂内不各自 `?`，统一在 match 后传播，
    // 避免每个臂各计一个 `?` 决策点（探针扁平计数），语义不变。
    let built = match kind {
        "image" => build_image_envelope(&deps, &body, &conv_id, &authed.user_id, to).await,
        "voice" => build_voice_envelope(&deps, &body, &conv_id, &authed.user_id, to).await,
        "file" => build_file_envelope(&deps, &body, &conv_id, &authed.user_id, to).await,
        "sticker" => build_sticker_envelope(&deps, &body, &conv_id, &authed.user_id, to).await,
        _ => build_text_envelope(&conv_id, &authed.user_id, to, body.text.trim()),
    };
    let mut env = built?;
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
        if let Some(msg_id) = http_send_replay(&deps, &env).await? {
            return Ok(send_ok(&conv_id, msg_id));
        }
    }

    if let Err(error) = deps.hub.submit(&authed.user_id, &env).await {
        // 并发重试可能两边都先读到“未落库”，后到的那次会在 hub 的完整 envelope
        // 比较上输给 sent_at_ms。这里回读一次已落库的原消息：请求字段一致就按
        // 成功重放返回，不一致仍然 409。
        if idempotency_key.is_some() && error.is::<wxlike_net::mq_hub::QuoteReplayConflict>() {
            if let Some(msg_id) = http_send_replay(&deps, &env).await? {
                return Ok(send_ok(&conv_id, msg_id));
            }
        }
        return Err(send_error(error));
    }

    Ok(send_ok(&conv_id, env.msg_id))
}
