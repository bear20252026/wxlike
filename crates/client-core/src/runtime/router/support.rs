//! router 共享传输/编码辅助：百分号编码、JSON 传输调用、主机侧错误映射。
//!
//! 从 `runtime/router.rs` 拆分，行为与拆分前完全一致。

use super::COMPOSITE;
use crate::ports::{Transport, TransportRequest};
use serde_json::Value;
use wxlike_types::{ActionId, Deadline, DomainError};

pub(super) fn percent_encode(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0f) as usize] as char);
        }
    }
    out
}

pub(super) async fn get_json(
    transport: &dyn Transport,
    command: &ActionId,
    path: String,
    deadline: Option<Deadline>,
) -> Result<Value, DomainError> {
    let mut request = TransportRequest::get(path).with_command(command.clone());
    request.deadline = deadline;
    let response = transport
        .send(request)
        .await
        .map_err(|err| err.into_domain())?;
    response.json()
}

pub(super) fn host_only_error(id: &str) -> DomainError {
    let why = COMPOSITE
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, why)| *why)
        .unwrap_or("未登记的命令");
    DomainError::invalid(format!(
        "{id} 是复合命令（{why}），客户端核心未实现；宿主请改用 \
         wxlike-client 的 Executor / Http::post_video_job"
    ))
}
