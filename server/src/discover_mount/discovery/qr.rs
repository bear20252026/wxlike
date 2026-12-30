//! 业务二维码签发（好友/群/支付/小程序）与群码权限只读判定。

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::Response;
use serde_json::Value;
use wxlike_discovery::qr::{QrCodec, QrTarget};
use wxlike_platform::PlatformState;

use crate::mount_common::{actor_or_response, err_response, parse_json};

use super::common::join_reply;
use super::DiscoveryState;

/// `POST /api/v1/qr`：给会话用户签发业务二维码（好友/群/支付/小程序分型）。
/// 请求体 `{"target": {...}, "ttl_ms": 可选, "png": 可选 bool}`；nonce 服务端生成。
///
/// 错误码：
/// * 缺/未知 `target.kind` → 400 `QR_TARGET_UNKNOWN`；已知 kind 但字段非法 →
///   400 `QR_TARGET_INVALID`；
/// * `group` 目标签发前校验群存在与成员身份：不存在 404 `QR_GROUP_NOT_FOUND`、
///   非成员 403 `QR_GROUP_FORBIDDEN`、解散 410 `QR_GROUP_DISSOLVED`、
///   private 群非管理员 403 `QR_GROUP_MANAGER_ONLY`（后两者待 platform 公开门面）。
pub(super) async fn qr_encode(
    State(state): State<DiscoveryState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let actor = match actor_or_response(&state.platform, &headers).await {
        Ok(actor) => actor,
        Err(resp) => return *resp,
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let target = match parse_qr_target(payload.get("target")) {
        Ok(target) => target,
        Err(QrTargetParse::Unknown) => {
            return err_response(StatusCode::BAD_REQUEST, "QR_TARGET_UNKNOWN");
        }
        Err(QrTargetParse::Invalid) => {
            return err_response(StatusCode::BAD_REQUEST, "QR_TARGET_INVALID");
        }
    };
    if target.validate().is_err() {
        return err_response(StatusCode::BAD_REQUEST, "QR_TARGET_INVALID");
    }
    // 群码：签发前做只读的存在性/成员权限校验，不写任何成员关系。
    if let QrTarget::Group { group_id } = &target {
        let platform = state.platform.clone();
        let group_id = group_id.clone();
        let actor = actor.clone();
        let guard =
            tokio::task::spawn_blocking(move || group_qr_facts(&platform, &group_id, &actor)).await;
        match guard {
            Ok(Ok(())) => {}
            Ok(Err(GroupQrDeny::NotFound)) => {
                return err_response(StatusCode::NOT_FOUND, "QR_GROUP_NOT_FOUND");
            }
            Ok(Err(GroupQrDeny::Forbidden)) => {
                return err_response(StatusCode::FORBIDDEN, "QR_GROUP_FORBIDDEN");
            }
            Ok(Err(GroupQrDeny::Dissolved)) => {
                return err_response(StatusCode::GONE, "QR_GROUP_DISSOLVED");
            }
            Ok(Err(GroupQrDeny::PrivateManagerOnly)) => {
                return err_response(StatusCode::FORBIDDEN, "QR_GROUP_MANAGER_ONLY");
            }
            Ok(Err(GroupQrDeny::Storage)) | Err(_) => {
                return err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL");
            }
        }
    }
    let expires_at_ms = payload["ttl_ms"]
        .as_i64()
        .map(|ttl| wxlike_core::types::now_ms() as i64 + ttl.max(1));
    let want_png = payload["png"].as_bool().unwrap_or(false);
    let codec = Arc::clone(&state.codec);
    let nonce = wxlike_discovery::id::new_id("qrnonce");
    let ran = tokio::task::spawn_blocking(move || {
        encode_qr(&codec, &target, &nonce, expires_at_ms, want_png)
    })
    .await;
    join_reply(ran, "二维码签发")
}

pub(super) fn encode_qr(
    codec: &QrCodec,
    target: &QrTarget,
    nonce: &str,
    expires_at_ms: Option<i64>,
    want_png: bool,
) -> wxlike_discovery::Result<serde_json::Value> {
    let wire = codec.encode(target, nonce, expires_at_ms)?;
    let mut value = serde_json::json!({"wire": wire, "expires_at_ms": expires_at_ms});
    if want_png {
        use base64::Engine as _;
        let png = wxlike_discovery::qr::render_png(&wire)?;
        value["png_base64"] =
            serde_json::json!(base64::engine::general_purpose::STANDARD.encode(png));
    }
    Ok(value)
}

/// 目标解析错误：未知/缺失 `kind` 与"已知 kind 但字段形状非法"分开，
/// 让客户端能区分"不支持的码类型"与"请求体坏了"。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum QrTargetParse {
    Unknown,
    Invalid,
}

/// 解析 `POST /api/v1/qr` 的 `target` 字段。
///
/// 支持且仅支持 `friend` / `group` / `payment` / `miniapp` 四种（与域内
/// [`QrTarget`] 的 `#[serde(tag = "kind")]` 一致）；未知 kind 或缺失 kind
/// 返回 [`QrTargetParse::Unknown`]，已知 kind 但反序列化失败返回
/// [`QrTargetParse::Invalid`]。
pub(super) fn parse_qr_target(value: Option<&Value>) -> Result<QrTarget, QrTargetParse> {
    let Some(value) = value else {
        return Err(QrTargetParse::Unknown);
    };
    let obj = value.as_object().ok_or(QrTargetParse::Invalid)?;
    let kind = obj
        .get("kind")
        .and_then(Value::as_str)
        .ok_or(QrTargetParse::Unknown)?;
    // 域内 `QrTarget` 的 serde tag 由 `rename_all = "snake_case"` 生成，
    // `MiniApp` 对应 `mini_app`；而对外扫码/编码与 scan action 语义常用 `miniapp`。
    // discovery crate 非本阶段独占、不能加 `#[serde(alias)]`，故在 server 边界
    // 同时接受两种拼写并归一化到域内 tag，避免客户端按 `miniapp` 提交时被误判 Invalid。
    let mut normalized = value.clone();
    if kind == "miniapp" {
        if let Some(object) = normalized.as_object_mut() {
            object.insert("kind".to_string(), Value::String("mini_app".to_string()));
        }
    }
    match kind {
        "friend" | "group" | "payment" | "miniapp" | "mini_app" => {
            serde_json::from_value(normalized).map_err(|_| QrTargetParse::Invalid)
        }
        _ => Err(QrTargetParse::Unknown),
    }
}

/// 群码签发权限判定（纯函数，便于单测）。
///
/// 规则：群必须存在且未解散；签发者必须是群成员；`private` 群仅 owner/admin
/// 可分享群码。`visibility`/`dissolved` 为 `None` 表示当前 platform 尚未公开该
/// 只读事实（阶段二由 platform 代理补门面），此时只强制"存在 + 成员"基线，
/// 不臆造可见性、也不放宽成员校验。
#[derive(Debug, PartialEq, Eq)]
pub(super) enum GroupQrDeny {
    NotFound,
    Forbidden,
    Dissolved,
    PrivateManagerOnly,
    Storage,
}

pub(super) fn group_qr_authorize(
    exists: bool,
    is_member: bool,
    role: Option<&str>,
    visibility: Option<&str>,
    dissolved: Option<bool>,
) -> Result<(), GroupQrDeny> {
    if !exists {
        return Err(GroupQrDeny::NotFound);
    }
    if dissolved == Some(true) {
        return Err(GroupQrDeny::Dissolved);
    }
    if !is_member {
        return Err(GroupQrDeny::Forbidden);
    }
    if visibility == Some("private") && !matches!(role, Some("owner" | "admin")) {
        return Err(GroupQrDeny::PrivateManagerOnly);
    }
    Ok(())
}

/// 从 platform 公开门面读取群事实并判定。`role_of` 对非成员返回 Forbidden，
/// 这里先读 `is_member`，避免把"非成员"误判成存储错误。
///
/// 注意：`group_meta_of(visibility, dissolved)` 当前是 `pub(crate)`，server 无法
/// 调用；阶段二需 platform 代理暴露公开只读门面后，把 `None` 换成真实值，
/// 启用 private 群管理员限制与解散群 410（见报告 BLOCKED）。
fn group_qr_facts(
    platform: &PlatformState,
    group_id: &str,
    actor: &str,
) -> Result<(), GroupQrDeny> {
    // #684 3B-2f：群事实经 Platform 关系事实端口（rel_* 助手）访问。
    let exists = platform
        .rel_group_exists(group_id)
        .map_err(|_| GroupQrDeny::Storage)?;
    let is_member = platform
        .rel_is_group_member(group_id, actor)
        .map_err(|_| GroupQrDeny::Storage)?;
    let role = platform.rel_role_of(group_id, actor).ok();
    group_qr_authorize(exists, is_member, role.as_deref(), None, None)
}
