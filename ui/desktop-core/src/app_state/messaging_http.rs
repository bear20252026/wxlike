//! 桌面桥 `messaging.send` 的共享核心出口：所有消息发送一律经
//! [`client_core::Session`](crate::app_state::client_core) 的 `msg.send` catalog 命令。
//!
//! 不再保留独立的 HTTP 幂等发送、HTTP 歧义重放或 QUIC 回退：发送路径唯一，
//! Session 未就绪时 fail-closed，由其持久 outbox 负责离线补发与幂等重试。

use super::*;

impl AppState {
    /// 经共享核心 `msg.send` 发送一条消息（text/image/voice/file/sticker）。
    ///
    /// * `Ok(Accepted(reply))`：服务端已接受；
    /// * `Ok(Queued)`：Session 已落盘排队，调用方据此返回 `LOCAL_QUEUED`；
    /// * `Err`：会话未就绪或发送被拒绝，不回退旧 HTTP/QUIC 路径。
    pub(crate) fn send_message_via_client_core(
        &self,
        _conv_id: &str,
        _to: Vec<String>,
        wire: &serde_json::Value,
        key: &str,
    ) -> Result<ClientCoreSendOutcome, String> {
        self.send_msg_via_client_core(_conv_id, wire, key)
    }
}
