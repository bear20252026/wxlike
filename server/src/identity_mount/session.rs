//! 隐私策略评估（G02-05，纯函数判定）：`POST /api/privacy/evaluate`。
//!
//! 输入 viewer/prefs，输出可见性、可搜索维度、陌生人消息、已读回执与通知判定。
//! 规则全部在 `wxlike-security::privacy`；本模块只做 HTTP 适配，行为与拆分前一致。

use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use wxlike_security::privacy::{self, MapPrefs, NotifyKind, PrivacyPrefs, SearchKey, Viewer};

use crate::mount_common::{actor_of, err_response, parse_json};

use super::support::IdentityState;

/// `POST /api/privacy/evaluate`（会话鉴权）：输入 viewer/prefs，输出可见性、
/// 可搜索维度、陌生人消息、已读回执与通知判定。规则全部在 `wxlike-security::privacy`。
/// 解析 viewer 三元组（缺省全 false）。
fn parse_viewer(viewer_v: &Value) -> Viewer {
    Viewer {
        is_self: viewer_v["is_self"].as_bool().unwrap_or(false),
        is_friend: viewer_v["is_friend"].as_bool().unwrap_or(false),
        blocked: viewer_v["blocked"].as_bool().unwrap_or(false),
    }
}

/// 解析隐私偏好（discover_by_id / 陌生人消息 / 已读回执缺省 true）。
fn parse_prefs(prefs_v: &Value) -> PrivacyPrefs {
    PrivacyPrefs {
        discover_by_phone: prefs_v["discover_by_phone"].as_bool().unwrap_or(false),
        discover_by_id: prefs_v["discover_by_id"].as_bool().unwrap_or(true),
        allow_stranger_msg: prefs_v["allow_stranger_msg"].as_bool().unwrap_or(true),
        read_receipts: prefs_v["read_receipts"].as_bool().unwrap_or(true),
    }
}

/// 把 prefs 对象摊成 BTreeMap 供 MapPrefs 读取 on/true 口径；非布尔值跳过。
fn build_notify_map(prefs_v: &Value) -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    let Some(obj) = prefs_v.as_object() else {
        return map;
    };
    for (k, v) in obj {
        let Some(b) = v.as_bool() else {
            continue;
        };
        map.insert(
            k.clone(),
            if b {
                "on".to_string()
            } else {
                "off".to_string()
            },
        );
    }
    map
}

/// 通知类型字符串 → 域枚举；未知值按私信处理。
fn parse_notify_kind(payload: &Value) -> NotifyKind {
    match payload.get("notify_kind").and_then(|v| v.as_str()) {
        Some("group_message") => NotifyKind::GroupMessage,
        Some("mention") => NotifyKind::Mention,
        Some("call") => NotifyKind::Call,
        _ => NotifyKind::DirectMessage,
    }
}

pub(super) async fn privacy_evaluate(
    State(s): State<IdentityState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(_actor) = actor_of(&s.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    let Some(payload) = parse_json(&body) else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(viewer_v) = payload.get("viewer") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };
    let Some(prefs_v) = payload.get("prefs") else {
        return err_response(StatusCode::BAD_REQUEST, "BAD_INPUT");
    };

    let viewer = parse_viewer(viewer_v);
    let prefs = parse_prefs(prefs_v);

    let visibility = match privacy::profile_visibility(viewer, prefs) {
        privacy::Visibility::Visible => "visible",
        privacy::Visibility::Limited => "limited",
        privacy::Visibility::Hidden => "hidden",
    };
    let searchable_phone = privacy::searchable_by(prefs, SearchKey::Phone, viewer.is_self);
    let searchable_id = privacy::searchable_by(prefs, SearchKey::AccountId, viewer.is_self);
    let may_send_stranger = privacy::may_send_stranger(viewer, prefs);
    let may_read_receipts = privacy::may_read_receipts(viewer, prefs);

    let map = build_notify_map(prefs_v);
    let quiet_hours = payload["in_quiet_hours"].as_bool().unwrap_or(false);
    let notify_kind = parse_notify_kind(&payload);
    let decision = privacy::notification(&MapPrefs(&map), notify_kind, quiet_hours);

    Json(json!({
        "visibility": visibility,
        "searchable": { "phone": searchable_phone, "account_id": searchable_id },
        "may_send_stranger": may_send_stranger,
        "may_read_receipts": may_read_receipts,
        "notification": {
            "deliver": decision.deliver,
            "sound": decision.sound,
            "preview": decision.preview
        }
    }))
    .into_response()
}
