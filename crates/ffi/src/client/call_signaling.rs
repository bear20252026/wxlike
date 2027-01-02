//! 通话信令域：`POST /api/call/invite` 与 `accept/decline/hangup`、`GET /api/call/ice`，
//! 以及 LiveKit 入房凭证 `POST /api/call/{conv}/livekit-token`。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。
//!
//! 迁移自 Android 壳侧 `AndroidHttpCallSignalingGateway`（issue #685 下线重复 HTTP 胶水）：
//! 传输与错误分类统一走 FFI `self.http()`（自动带当前 access token）与 [`classify`]，
//! 401 由 Kotlin 侧 `SessionExecutor.withSessionRetry` 捕获 `CoreFailure.Unauthorized`
//! → 统一 FFI `refresh_session()` → 重试原请求恰好一次，本模块不另造第二套刷新。
//!
//! 边界：媒体面由 LiveKit sidecar 承载，本模块签发入房凭证但不内嵌客户端 SDK；
//! 壳侧需把 `url/token` 交给 LiveKit 客户端。TURN 未配置时 `ice` 返回
//! `enabled=false`，壳侧保持占位，绝不伪造接通计时或视频画面。

use super::panic_guard::catch_result;
use super::*;
use crate::types::{FfiCallIceInfo, FfiCallSession, FfiLiveKitToken};

/// RFC 3986 路径段百分号编码：仅保留 unreserved 字符 `A-Za-z0-9-._~`，
/// 其余按 UTF-8 字节编码为大写 `%XX`；空格编码为 `%20`（不使用表单编码的 `+`）。
///
/// callId 来自服务端/路由参数，不能裸拼进 URL，避免 `?`/`#`/`/` 改变路由。
pub(super) fn encode_path_segment(value: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(value.len() * 3);
    for byte in value.bytes() {
        let unreserved = matches!(
            byte,
            b'0'..=b'9' | b'A'..=b'Z' | b'a'..=b'z' | b'-' | b'.' | b'_' | b'~'
        );
        if unreserved {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    out
}

fn call_str(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn call_i64(value: &Value, key: &str) -> i64 {
    value.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn call_optional_str(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// 服务端 `CallSessionView` → FFI 记录（字段与 Android `CallSessionDto` 一一对应）。
fn map_call_session(value: &Value) -> FfiCallSession {
    FfiCallSession {
        id: call_str(value, "id"),
        conv_id: call_str(value, "conv_id"),
        caller_id: call_str(value, "caller_id"),
        callee_id: call_str(value, "callee_id"),
        kind: call_str(value, "kind"),
        state: call_str(value, "state"),
        created_at: call_i64(value, "created_at"),
        ended_at: call_i64(value, "ended_at"),
    }
}

/// `GET /api/call/ice` 响应 → FFI 记录；uris 缺失/非数组时为空列表。
fn map_call_ice(value: &Value) -> FfiCallIceInfo {
    let uris = value
        .get("uris")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    FfiCallIceInfo {
        enabled: value
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        reason: call_optional_str(value, "reason"),
        uris,
        credential_endpoint: call_optional_str(value, "credential_endpoint"),
    }
}

/// `POST /api/call/{conv}/livekit-token` 响应 → FFI 记录。
fn map_livekit_token(value: &Value) -> FfiLiveKitToken {
    FfiLiveKitToken {
        url: call_str(value, "url"),
        token: call_str(value, "token"),
        room: call_str(value, "room"),
        identity: call_str(value, "identity"),
        device: call_str(value, "device"),
        expires_at_ms: call_i64(value, "expires_at_ms"),
        engine: call_str(value, "engine"),
    }
}

#[uniffi::export]
impl WxlikeClient {
    /// 主叫发起通话：`POST /api/call/invite`，body `{callee_id, kind, conv_id?}`。
    ///
    /// `kind` 为 `audio`/`video`（由壳侧 `CallKind.wire` 传入）；`conv_id` 为空时省略。
    /// 错误经 [`classify`] 分类：401 → `WxlikeError::Unauthorized`（壳侧 SessionExecutor
    /// 触发统一刷新并重试一次），409 等业务码保留在 `detail` 中供 `CallSignalingException`。
    pub fn call_invite(
        &self,
        callee_id: String,
        kind: String,
        conv_id: Option<String>,
    ) -> Result<FfiCallSession, WxlikeError> {
        catch_result(|| {
            let mut body = json!({ "callee_id": callee_id, "kind": kind });
            if let Some(conv_id) = conv_id.filter(|s| !s.trim().is_empty()) {
                body["conv_id"] = json!(conv_id);
            }
            let reply = self
                .http()
                .expect_json("POST", "/api/call/invite", Some(&body))
                .map_err(|err| classify(&err))?;
            Ok(map_call_session(&reply))
        })
    }

    /// 被叫接听：`POST /api/call/{id}/accept`。
    pub fn call_accept(&self, call_id: String) -> Result<FfiCallSession, WxlikeError> {
        self.call_action(&call_id, "accept")
    }

    /// 被叫拒绝：`POST /api/call/{id}/decline`。
    pub fn call_decline(&self, call_id: String) -> Result<FfiCallSession, WxlikeError> {
        self.call_action(&call_id, "decline")
    }

    /// 任一方挂断：`POST /api/call/{id}/hangup`（振铃期按角色记取消/拒绝）。
    pub fn call_hangup(&self, call_id: String) -> Result<FfiCallSession, WxlikeError> {
        self.call_action(&call_id, "hangup")
    }

    /// LiveKit 入房凭证：`POST /api/call/{scene}/livekit-token`，body `{device_id}`。
    ///
    /// 服务端需启用 `WXLIKE_RTC_ENGINE=livekit`；str0m 房间返回 409（`detail` 保留），
    /// 401 仍由壳侧统一刷新重试。token 只回传给调用方，不写本地存储。
    pub fn call_livekit_token(
        &self,
        conv_id: String,
        device_id: String,
    ) -> Result<FfiLiveKitToken, WxlikeError> {
        catch_result(|| {
            let conv = encode_path_segment(&conv_id);
            let body = json!({ "device_id": device_id });
            let reply = self
                .http()
                .expect_json(
                    "POST",
                    &format!("/api/call/{conv}/livekit-token"),
                    Some(&body),
                )
                .map_err(|err| classify(&err))?;
            Ok(map_livekit_token(&reply))
        })
    }

    /// ICE/TURN 探测：`GET /api/call/ice`（幂等读，壳侧同样可经 SessionExecutor 包装）。
    pub fn call_ice(&self) -> Result<FfiCallIceInfo, WxlikeError> {
        catch_result(|| {
            let reply = self
                .http()
                .expect_json("GET", "/api/call/ice", None)
                .map_err(|err| classify(&err))?;
            Ok(map_call_ice(&reply))
        })
    }
}

impl WxlikeClient {
    /// accept/decline/hangup 共用的路径段动作：callId 经 RFC 3986 编码后拼路径。
    fn call_action(&self, call_id: &str, action: &str) -> Result<FfiCallSession, WxlikeError> {
        catch_result(|| {
            let encoded = encode_path_segment(call_id);
            let path = format!("/api/call/{encoded}/{action}");
            let reply = self
                .http()
                .expect_json("POST", &path, Some(&json!({})))
                .map_err(|err| classify(&err))?;
            Ok(map_call_session(&reply))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_segment_encoding_keeps_unreserved_and_escapes_others() {
        // unreserved 原样保留。
        assert_eq!(encode_path_segment("abcXYZ019-._~"), "abcXYZ019-._~");
        // 空格 → %20（不是表单编码的 +）。
        assert_eq!(encode_path_segment("a b"), "a%20b");
        // 路径分隔符与查询分隔符必须转义，不能改变路由。
        assert_eq!(encode_path_segment("a/b?c#d"), "a%2Fb%3Fc%23d");
        // 中文按 UTF-8 字节大写百分号编码（"汉" = E6 B1 89）。
        assert_eq!(encode_path_segment("汉"), "%E6%B1%89");
        // 空串安全。
        assert_eq!(encode_path_segment(""), "");
    }

    #[test]
    fn map_session_reads_snake_case_fields_with_zero_defaults() {
        let value = json!({
            "id": "c1",
            "conv_id": "conv-1",
            "caller_id": "u1",
            "callee_id": "u2",
            "kind": "video",
            "state": "accepted",
            "created_at": 1_700_000_000_000_i64,
            "ended_at": 0
        });
        let session = map_call_session(&value);
        assert_eq!(session.id, "c1");
        assert_eq!(session.conv_id, "conv-1");
        assert_eq!(session.caller_id, "u1");
        assert_eq!(session.callee_id, "u2");
        assert_eq!(session.kind, "video");
        assert_eq!(session.state, "accepted");
        assert_eq!(session.created_at, 1_700_000_000_000);
        assert_eq!(session.ended_at, 0);

        let missing = map_call_session(&json!({}));
        assert_eq!(missing.id, "");
        assert_eq!(missing.kind, "");
        assert_eq!(missing.created_at, 0);
    }

    #[test]
    fn map_ice_handles_enabled_disabled_and_missing_uris() {
        let enabled = map_call_ice(&json!({
            "enabled": true,
            "reason": "",
            "uris": ["stun:example.com:3478", "turn:example.com:3478"],
            "credential_endpoint": "/api/call/ice/credential"
        }));
        assert!(enabled.enabled);
        assert_eq!(enabled.reason, None);
        assert_eq!(enabled.uris.len(), 2);
        assert_eq!(
            enabled.credential_endpoint.as_deref(),
            Some("/api/call/ice/credential")
        );

        let disabled = map_call_ice(&json!({"enabled": false, "reason": "turn_not_configured"}));
        assert!(!disabled.enabled);
        assert_eq!(disabled.reason.as_deref(), Some("turn_not_configured"));
        assert!(disabled.uris.is_empty());
        assert_eq!(disabled.credential_endpoint, None);
    }

    #[test]
    fn map_livekit_token_reads_issued_fields() {
        let token = map_livekit_token(&json!({
            "url": "wss://livekit.example.test",
            "token": "a.b.c",
            "room": "call-1",
            "identity": "u1",
            "device": "android-101",
            "expires_at_ms": 1_700_000_060_000_i64,
            "engine": "livekit"
        }));
        assert_eq!(token.url, "wss://livekit.example.test");
        assert_eq!(token.token, "a.b.c");
        assert_eq!(token.room, "call-1");
        assert_eq!(token.identity, "u1");
        assert_eq!(token.device, "android-101");
        assert_eq!(token.expires_at_ms, 1_700_000_060_000);
        assert_eq!(token.engine, "livekit");
    }
}
