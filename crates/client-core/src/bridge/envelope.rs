//! 新 UI 请求/响应信封（与 `apps/desktop-web` 的 `ActionRequest` / `ActionResponse` 契约同形）。

use serde::Deserialize;
use serde_json::Value;

use super::error::BridgeError;

/// 新 UI 的请求信封（core-contract.ts: `ActionRequest`）。
#[derive(Debug, Deserialize)]
pub struct CoreRequest {
    /// 动作标识（registry.yaml 中的 action_id）。
    pub action_id: String,
    /// 前端请求追踪 id。
    #[serde(default)]
    pub request_id: String,
    /// 写动作幂等键；缺省不发送该头。
    #[serde(default)]
    pub idempotency_key: Option<String>,
    /// 动作参数（JSON 对象）。
    #[serde(default)]
    pub params: Value,
}

/// 新 UI 的响应信封（core-contract.ts: `ActionResponse`）。
#[derive(Debug, serde::Serialize)]
#[serde(untagged)]
pub enum CoreReply {
    /// 成功响应。
    Ok {
        /// 恒为 `true`。
        ok: bool,
        /// 动作返回数据。
        data: Value,
    },
    /// 错误响应。
    Err {
        /// 恒为 `false`。
        ok: bool,
        /// 错误信封。
        error: CoreError,
    },
}

/// 统一错误信封。
#[derive(Debug, serde::Serialize)]
pub struct CoreError {
    /// 契约错误码（`FORBIDDEN`/`VALIDATION`/`INTERNAL` 等）。
    pub code: &'static str,
    /// 面向界面的消息。
    pub message: String,
    /// 是否可重试。
    pub retryable: bool,
    /// 建议退避毫秒（可空）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_after_ms: Option<u64>,
    /// 回传前端的请求 id。
    pub request_id: String,
}

impl CoreReply {
    /// 构造成功信封。
    pub fn ok(data: Value) -> Self {
        CoreReply::Ok { ok: true, data }
    }

    /// 构造统一错误信封；`code` 必须是契约错误码。
    pub fn error(code: &'static str, message: String, request_id: &str) -> Self {
        CoreReply::Err {
            ok: false,
            error: CoreError {
                code,
                message,
                retryable: false,
                retry_after_ms: None,
                request_id: request_id.to_string(),
            },
        }
    }

    /// 把桥内 [`BridgeError`] 转成统一错误信封。
    pub fn from_bridge_error(err: &BridgeError, request_id: &str) -> Self {
        Self::error(err.code(), err.message().to_string(), request_id)
    }

    /// 把桥内 [`BridgeError`] 直接序列化为命令面裸 `Value` 错误信封；序列化失败时
    /// 用等价 `json!` 兜底（保留 code/message/request_id），绝不 panic/abort。
    pub fn bridge_error_to_value(err: &BridgeError, request_id: &str) -> Value {
        let reply = Self::from_bridge_error(err, request_id);
        serde_json::to_value(reply).unwrap_or_else(|_| {
            serde_json::json!({
                "ok": false,
                "error": {
                    "code": err.code(),
                    "message": err.message(),
                    "retryable": false,
                    "request_id": request_id,
                }
            })
        })
    }

    /// 把桥内 `Result<Value, BridgeError>` 折叠成统一信封。
    pub fn from_result(result: Result<Value, BridgeError>, request_id: &str) -> Self {
        match result {
            Ok(data) => CoreReply::ok(data),
            Err(err) => CoreReply::Err {
                ok: false,
                error: CoreError {
                    code: err.code(),
                    message: err.message().to_string(),
                    retryable: err.retryable(),
                    retry_after_ms: None,
                    request_id: request_id.to_string(),
                },
            },
        }
    }
}
