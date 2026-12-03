//! JSON-RPC 帧级小工具：取 id、构造错误帧。

use super::*;

/// 帧里原来的 `id`，取不到就按 `null` 回。
pub(super) fn frame_id(raw: &Value) -> Option<RequestId> {
    raw.get("id")
        .and_then(|id| serde_json::from_value::<RequestId>(id.clone()).ok())
}

/// 帧级错误：由 rmcp 的 `JsonRpcMessage` 负责序列化，这里不再手拼 JSON。
pub(super) fn error_frame(id: Option<RequestId>, e: &RpcError) -> String {
    let frame = ServerJsonRpcMessage::error(e.to_mcp(), id);
    serde_json::to_string(&frame).unwrap_or_default()
}

