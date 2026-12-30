//! 桌面桥 `messaging.send` 的服务端幂等发送（`POST /api/conv/{conv_id}/send`）。
//!
//! 从 `messaging.rs` 抽出，控制单文件净增长与函数长度；行为与原内联实现一致。
//! 键放在 JSON body（服务端 `SendBody` 只从 body 读键，不读 `Idempotency-Key` 头），
//! 服务端按 `(user_id, conv_id, idempotency_key)` 派生稳定 `msg_id` 去重。

use super::*;

impl AppState {
    /// 桌面桥 `messaging.send` 的**服务端幂等发送**：`POST /api/conv/{conv}/send`。
    ///
    /// `idempotency_key` 放在 **JSON body** 里——服务端 `SendBody` 只从 body 读键
    /// （`server/src/history/model.rs:124`、`server/src/history/handlers.rs:257-262`），
    /// 不消费 `Idempotency-Key` 请求头。同 `(user, conv, key)` 重放由服务端派生同一
    /// `msg_id` 并返回原消息；同键异参回 409（见 `server/src/history/handlers.rs:144-163`）。
    ///
    /// 返回值三态，供桥层决定是否回退：
    /// * `Ok(Some(reply))`：服务端 2xx 接受（含同键重放），已按返回的 `msg_id` 写本地回显；
    /// * `Ok(None)`：**传输层**失败（连不上/超时/响应解析失败），调用方回退既有 QUIC
    ///   发送路径保投递（QUIC 侧仍有 outbox/msg_id 重试去重）；
    /// * `Err(msg)`：服务端有 HTTP 响应但拒绝（4xx/5xx，含同键异参 409），调用方**不得**
    ///   回退 QUIC——否则会绕过服务端幂等，把冲突静默变成第二条消息。
    pub(crate) fn send_message_http(
        &self,
        conv_id: &str,
        to: Vec<String>,
        wire: &serde_json::Value,
    ) -> Result<Option<serde_json::Value>, String> {
        let path = format!("/api/conv/{conv_id}/send");
        // 传输层失败（连不上/超时/响应解析失败）→ Ok(None)，调用方回退 QUIC 保投递。
        let Ok((status, reply)) = self.http().json("POST", &path, Some(wire)) else {
            return Ok(None);
        };
        if !(200..300).contains(&status) {
            return Err(Self::http_reject_reason(&reply, status));
        }
        self.append_http_echo(conv_id, to, wire, &reply);
        Ok(Some(reply))
    }

    /// 优先把文本/图片发送交给共享核心 `client_core::Session`：写它自己的
    /// 持久 outbox、按 catalog 路由发 HTTP 并复用同一幂等键重试。
    ///
    /// * `Ok(Some(Accepted(reply)))`：服务端已接受，并已写本地回显；
    /// * `Ok(Some(Queued))`：Session 已落盘排队，调用方不得再写旧 outbox；
    /// * `Ok(None)`：Session 未打开或键不合法，回退旧桌面发送路径。
    pub(crate) fn send_message_via_client_core(
        &self,
        conv_id: &str,
        to: Vec<String>,
        wire: &serde_json::Value,
        key: &str,
    ) -> Result<Option<ClientCoreSendOutcome>, String> {
        let Some(outcome) = self.send_msg_via_client_core(conv_id, wire, key)? else {
            return Ok(None);
        };
        if let ClientCoreSendOutcome::Accepted(ref reply) = outcome {
            self.append_http_echo(conv_id, to, wire, reply);
        }
        Ok(Some(outcome))
    }

    /// 把服务端非 2xx 响应体里的 `error` 抽成带状态码的错误文案；缺省给稳定兜底。
    fn http_reject_reason(reply: &serde_json::Value, status: u16) -> String {
        let reason = reply
            .get("error")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("send rejected");
        format!("{reason} ({status})")
    }

    /// 服务端已接受后写本地回显：用返回的 `msg_id` 构造 envelope，让 UI 立即上屏。
    /// 取不到身份时跳过（服务端已接受，UI 可经 history 同步补齐）。
    fn append_http_echo(
        &self,
        conv_id: &str,
        to: Vec<String>,
        wire: &serde_json::Value,
        reply: &serde_json::Value,
    ) {
        let Ok(me) = self.user_id() else {
            return;
        };
        // 本地回显 seq 取单调递增的 next_seq（与 QUIC 发送路径一致），
        // 不能写 0：否则刚发出的消息在本地页按 seq DESC 排序会沉到旧消息下面。
        let seq = self.next_seq();
        // 富消息体构造失败（不应发生，服务端已校验并接受）时不伪造空文本回显，
        // 让 history 同步补齐真实消息。
        let Some(mut env) = Self::http_echo_envelope(conv_id, &me, to, wire, seq) else {
            return;
        };
        let msg_id = reply.get("msg_id").and_then(|v| v.as_str()).unwrap_or("");
        if let Some(id) = decode_msg_id(msg_id) {
            env.msg_id = id;
        }
        self.append_own_echo(&env, None);
    }

    /// 按 wire body 的 kind 构造本地回显 envelope：
    /// image 走 Bytes(media_id)，voice/file/sticker 走 `msgmeta` 富消息体，其余 Text。
    /// 富消息构造失败返回 `None`（不伪造空文本消息）。
    fn http_echo_envelope(
        conv_id: &str,
        me: &str,
        to: Vec<String>,
        wire: &serde_json::Value,
        seq: u64,
    ) -> Option<Envelope> {
        let kind = wire.get("kind").and_then(|v| v.as_str()).unwrap_or("text");
        let body = match kind {
            "image" => {
                let media_id = wire.get("media_id").and_then(|v| v.as_str()).unwrap_or("");
                MsgBody::Bytes(media_id.as_bytes().to_vec())
            }
            "voice" | "file" | "sticker" => crate::app_state::rich_msg_body(kind, wire).ok()?,
            _ => MsgBody::Text(
                wire.get("text")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
            ),
        };
        Some(Envelope::with_body(conv_id, me, to, seq, body))
    }
}
