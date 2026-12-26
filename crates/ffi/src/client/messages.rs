//! 消息域：发送文本/回复、转发、撤回、收藏与搜索。
//!
//! 由 `client/mod.rs` 按职责机械拆出；`#[uniffi::export]` 导出方法按域组织，
//! 入参形状随 clippy 参数上限收敛为 Record（见 [`WxlikeClient::favorite_message`]）。

use super::panic_guard::catch_result;
use super::*;

#[uniffi::export]
impl WxlikeClient {
    /// 发一条文本：**先入队再发**，所以进程在半路被系统杀掉，消息还在队列里。
    ///
    /// 返回的 `state` 才是真相：
    /// * `Sent` —— 服务端已接收（`msg_id` 有值）；
    /// * `Pending` —— 没发出去，队列会退避重试（UI 显示"待发送"）；
    /// * `Failed` —— 服务端明确拒绝，不再自动重试（UI 显示原因 + 重试按钮）。
    ///
    /// 只有两种情况抛错：`Policy` 在入队之前就拒了这条命令，或本地库写不进去。
    pub fn send_text(&self, conv: String, text: String) -> Result<SendOutcome, WxlikeError> {
        catch_result(|| {
            let params = json!({ "conv": conv, "text": text });
            // 权限先于入队：被拒的命令不该在队列里留一条永远发不出去的僵尸行
            self.policy
                .authorize("msg.send", &params)
                .map_err(|deny| classify(&deny.to_string()))?;
            let task_id = new_task_id();
            let _session = self.begin_send();
            let flight = self.send_flight(&task_id);
            let _flight = flight.lock().unwrap_or_else(PoisonError::into_inner);
            self.outbox
                .enqueue_with_id(&task_id, &conv, "text", &params, Self::now_ms())
                .map_err(|e| WxlikeError::unexpected(format!("enqueue: {e}")))?;
            let task = OutboxTask {
                task_id,
                conv_id: conv,
                kind: "text".to_string(),
                payload: params,
                attempts: 0,
                next_retry_at: Self::now_ms(),
                last_error: None,
            };
            Ok(self.send_now(&task))
        })
    }

    /// 回复一条消息（`quote_of` = 被引消息的 hex msg_id）。
    ///
    /// 与 `send_text` 共用持久 outbox 与幂等状态机；调用方传入的
    /// `idempotency_key` 同时作为 outbox `task_id`，失败重试（含 pump/重启）
    /// 复用同一键，服务端去重。`quote_of` 经 `msg.send` 执行器透传到
    /// `SendBody.quote_of`，服务端落库前校验被引消息（不存在/跨会话/已撤回 → 4xx）。
    pub fn send_text_reply(
        &self,
        conv: String,
        text: String,
        quote_of: String,
        idempotency_key: String,
    ) -> Result<SendOutcome, WxlikeError> {
        catch_result(|| {
            let conv = conv.trim().to_string();
            let text = text.trim().to_string();
            let quote_of = quote_of.trim().to_string();
            let key = idempotency_key.trim().to_string();
            if conv.is_empty() {
                return Err(WxlikeError::invalid("conv 为空"));
            }
            if text.is_empty() {
                return Err(WxlikeError::invalid("回复文本不能为空"));
            }
            if quote_of.is_empty() {
                return Err(WxlikeError::invalid(
                    "quote_of 为空：回复必须携带被引消息 id",
                ));
            }
            if key.is_empty() {
                return Err(WxlikeError::invalid("idempotency_key 为空"));
            }
            let params = json!({
                "conv": conv,
                "text": text,
                "quote_of": quote_of,
                "idempotency_key": key,
            });
            self.policy
                .authorize("msg.send", &params)
                .map_err(|deny| classify(&deny.to_string()))?;
            let _session = self.begin_send();
            let flight = self.send_flight(&key);
            let _flight = flight.lock().unwrap_or_else(PoisonError::into_inner);
            self.outbox
                .enqueue_with_id(&key, &conv, "text", &params, Self::now_ms())
                .map_err(|e| WxlikeError::unexpected(format!("enqueue reply: {e}")))?;
            let task = OutboxTask {
                task_id: key,
                conv_id: conv,
                kind: "text".to_string(),
                payload: params,
                attempts: 0,
                next_retry_at: Self::now_ms(),
                last_error: None,
            };
            Ok(self.send_now(&task))
        })
    }

    /// 转发一条消息到目标会话（`msg.forward`，服务端在目标会话落一条转发消息）。
    ///
    /// 走执行器（Write 能力，移动端策略放行）；`idempotency_key` 由调用方生成，
    /// 重试复用同一键。返回服务端 `{conv_id,msg_id}`。
    pub fn forward_message(
        &self,
        from_conv: String,
        to_conv: String,
        msg_id: String,
        idempotency_key: String,
    ) -> Result<FfiForwardResult, WxlikeError> {
        catch_result(|| {
            let from_conv = from_conv.trim().to_string();
            let to_conv = to_conv.trim().to_string();
            let msg_id = msg_id.trim().to_string();
            let key = idempotency_key.trim().to_string();
            if from_conv.is_empty() || to_conv.is_empty() {
                return Err(WxlikeError::invalid("来源/目标会话不能为空"));
            }
            if msg_id.is_empty() {
                return Err(WxlikeError::invalid("msg_id 为空"));
            }
            if key.is_empty() {
                return Err(WxlikeError::invalid("idempotency_key 为空"));
            }
            let reply = self
                .executor()
                .run(
                    "msg.forward",
                    &json!({
                        "from_conv": from_conv,
                        "to_conv": to_conv,
                        "msg_id": msg_id,
                        "idempotency_key": key,
                    }),
                )
                .map_err(|err| classify(&err))?;
            Ok(FfiForwardResult {
                conv_id: reply["conv_id"].as_str().unwrap_or(&to_conv).to_string(),
                msg_id: reply["msg_id"].as_str().unwrap_or_default().to_string(),
            })
        })
    }

    /// 撤回一条**本人**消息（`POST /api/conv/{conv}/recall`）。
    ///
    /// 注意：移动端通用执行器策略刻意关闭破坏性命令（`Policy::new(["*"], true, false)`，
    /// 见 `new()`），`msg.recall` 走 executor 会被策略拒；因此这里提供**专用类型化
    /// 方法**直接发 HTTP，由 Android UI 在调用前弹确认框（服务端仍强制作者鉴权与
    /// 时间窗，非本人/超时返回真实 4xx）。它**不**翻转全局 destructive 策略，
    /// `group.kick` 等其它破坏性命令在移动端依旧不可达。
    pub fn recall_message(
        &self,
        conv: String,
        msg_id: String,
    ) -> Result<FfiRecallResult, WxlikeError> {
        catch_result(|| {
            let conv = conv.trim().to_string();
            let msg_id = msg_id.trim().to_string();
            if conv.is_empty() || msg_id.is_empty() {
                return Err(WxlikeError::invalid("conv / msg_id 不能为空"));
            }
            let reply = self
                .http()
                .expect_json(
                    "POST",
                    &format!("/api/conv/{conv}/recall"),
                    Some(&json!({ "msg_id": msg_id })),
                )
                .map_err(|err| classify(&err))?;
            Ok(FfiRecallResult {
                msg_id: reply["msg_id"].as_str().unwrap_or(&msg_id).to_string(),
            })
        })
    }

    /// 收藏一条聊天消息（`POST /api/v1/favorites/actions/favorite.message.add`）。
    ///
    /// 收藏域是独立挂载的 `/api/v1/favorites`（与 history 不同路由），入参为消息快照
    /// （服务端不回查源消息）。`sent_at_ms` 传消息时间戳（毫秒），没有则传 0。
    /// 重复收藏同一 `(source_conv,source_msg_id)` 服务端幂等返回同一行。
    ///
    /// 导出面以 `FavoriteMessageArgs` Record 作为单一入参：原先 `&self` 加 8 个
    /// 标量共 9 参，超过 clippy `too_many_arguments` 阈值 8；移动端在 Kotlin 层组装
    /// 该 Record（`WxlikeCore.favoriteMessage` 对外仍保持 8 标量签名，上层未动）。
    pub fn favorite_message(
        &self,
        args: FavoriteMessageArgs,
    ) -> Result<FfiFavoriteResult, WxlikeError> {
        catch_result(|| self.favorite_message_inner(args))
    }
}

/// 私有实现块：`favorite_message_inner` 放在不带 `#[uniffi::export]` 的独立 impl 块中
/// （`#[uniffi::export]` 会处理同一 impl 块内的全部方法，故 inner 不能放进导出块，
/// 否则会被 UniFFI 当作导出方法）。它直接消费导出 Record `FavoriteMessageArgs`，
/// 做 trim/校验并直发 HTTP。
impl WxlikeClient {
    fn favorite_message_inner(
        &self,
        args: FavoriteMessageArgs,
    ) -> Result<FfiFavoriteResult, WxlikeError> {
        let FavoriteMessageArgs {
            source_conv,
            source_msg_id,
            kind,
            text,
            media_id,
            sender,
            sent_at_ms,
            snapshot_label,
        } = args;
        let source_conv = source_conv.trim().to_string();
        let source_msg_id = source_msg_id.trim().to_string();
        if source_conv.is_empty() || source_msg_id.is_empty() {
            return Err(WxlikeError::invalid("source_conv / source_msg_id 不能为空"));
        }
        let body = json!({
            "source_conv": source_conv,
            "source_msg_id": source_msg_id,
            "kind": kind,
            "text": text,
            "media_id": media_id,
            "sender": sender,
            "sent_at_ms": sent_at_ms,
            "snapshot_label": snapshot_label,
        });
        let reply = self
            .http()
            .expect_json(
                "POST",
                "/api/v1/favorites/actions/favorite.message.add",
                Some(&body),
            )
            .map_err(|err| classify(&err))?;
        let favorite_id = reply["id"].as_str().unwrap_or_default().to_string();
        if favorite_id.is_empty() {
            return Err(WxlikeError::unexpected(
                "收藏接口未返回 favorite id（响应缺少 id 字段）",
            ));
        }
        Ok(FfiFavoriteResult {
            favorite_id,
            raw_json: reply.to_string(),
        })
    }
}

#[uniffi::export]
impl WxlikeClient {
    /// 全局消息搜索（`msg.search` → `GET /api/search/messages?q=&limit=`）。
    ///
    /// 服务端在**当前用户可见的全部会话**里检索，不接受 conv 范围参数；
    /// Android「会话内搜索」在拿到结果后按 `ChatMessage.conv_id` 客户端过滤。
    /// 服务端对空 q 返回 422，这里本地先拒。
    pub fn search_messages(&self, q: String, limit: i64) -> Result<Vec<ChatMessage>, WxlikeError> {
        catch_result(|| {
            let q = q.trim().to_string();
            if q.is_empty() {
                return Err(WxlikeError::invalid("搜索关键词不能为空"));
            }
            let limit = limit.clamp(1, 100);
            let reply = self
                .executor()
                .run("msg.search", &json!({ "q": q, "limit": limit }))
                .map_err(|err| classify(&err))?;
            let my_id = self.my_id();
            Ok(reply
                .get("results")
                .and_then(Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .map(|row| row_to_message(row, "", &my_id))
                        .collect()
                })
                .unwrap_or_default())
        })
    }

    // ---------------------------------------------------------------- 短信验证码
}
