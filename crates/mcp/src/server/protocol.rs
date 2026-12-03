//! 协议/序列化辅助：版本协商、帧转换、契约元数据与参数错误映射。

use super::*;

/// 协议版本字符串 → rmcp 的类型。未知字符串也要能表示，所以走 serde；
/// 万一进不去就按默认口径，不让一帧握手把整个会话带崩。
pub(super) fn version_of(text: &str) -> ProtocolVersion {
    serde_json::from_value(Value::String(text.to_string())).unwrap_or(ProtocolVersion::V_2025_06_18)
}

/// 不完整但仍合法的 `initialize`：缺失的字段按我们的默认口径补，
/// 报了不认识的 `protocolVersion` 也照样回退到最新版本。
pub(super) fn lenient_initialize(raw: Option<&Value>) -> InitializeRequestParams {
    let mut params = InitializeRequestParams::default();
    if let Some(text) = raw
        .and_then(|v| v.get("protocolVersion"))
        .and_then(Value::as_str)
    {
        params.protocol_version = version_of(text);
    }
    params
}

/// 工具帧（`content` / `structuredContent` / `isError` / `_meta`）进 MCP 类型。
pub(super) fn tool_frame(frame: Value) -> Result<CallToolResponse, McpError> {
    let result: CallToolResult = from_mcp(frame)?;
    Ok(CallToolResponse::Complete(result))
}

/// 序列化形态的帧 → rmcp 的模型类型；进不去就是本层拼错了，不是客户端的错。
pub(super) fn from_model<T>(frame: Value) -> Result<T, McpError>
where
    T: serde::de::DeserializeOwned,
{
    from_mcp(frame)
}

pub(super) fn from_mcp<T>(frame: Value) -> Result<T, McpError>
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value(frame)
        .map_err(|e| McpError::internal_error(format!("响应帧不符合 MCP 模型: {e}"), None))
}

/// Unix 秒。确认令牌与作业账都用同一把时钟，测试里换成显式时间。
pub(super) fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 从 `_meta` 取契约信封：`wxlike/traceId`、`wxlike/entryId`、`wxlike/deadlineMs`。
///
/// 三个都是可选的；给了非法值就报领域错误，**不静默忽略**——静默忽略会让
/// "我明明传了 trace" 变成排查时找不到的幽灵。
pub(super) fn envelope_of(meta: &RequestMetaObject) -> Result<contract::Envelope, DomainError> {
    let get_str = |key: &str| meta.0 .0.get(key).and_then(Value::as_str);
    let deadline = meta.0 .0.get("wxlike/deadlineMs").and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    });
    contract::Envelope::from_raw(
        get_str("wxlike/traceId"),
        get_str("wxlike/entryId"),
        deadline,
    )
}

/// 参数来源：调用方可以在 `_meta` 里声明这批参数是从不可信内容抽出来的。
///
/// 默认 `Trusted` 是刻意的：这是**调用方自述**，不是安全边界；真正的边界是
/// 服务端再鉴权 + 确认令牌（G15-04）。但主动声明"这来自聊天正文"的调用方
/// 会立刻被拒，而不是等到出事。
pub(super) fn provenance_of(meta: &RequestMetaObject) -> Provenance {
    let declared = meta.0 .0.get("wxlike/provenance").and_then(Value::as_str);
    match declared {
        Some(v) if v.starts_with("untrusted") => Provenance::Untrusted("untrusted content"),
        _ => Provenance::Trusted,
    }
}

pub(super) fn arg_error(e: ArgError) -> RpcError {
    RpcError::new(code::INVALID_PARAMS, e.to_string())
}

/// 超长文本截断到上限，并留下可机器判断的标记。
pub(super) fn clamp_text(text: String) -> String {
    if text.len() <= MAX_TEXT_BYTES {
        return text;
    }
    let mut cut = MAX_TEXT_BYTES;
    while cut > 0 && !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}\n…[truncated at {MAX_TEXT_BYTES} bytes]", &text[..cut])
}

