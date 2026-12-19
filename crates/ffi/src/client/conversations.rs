//! 会话域：会话列表、历史、未读与已读水位。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。

use super::panic_guard::catch_result;
use super::*;

#[uniffi::export]
impl WxlikeClient {
    /// 会话列表。断网时返回本地缓存的那一份并标 `from_cache`；服务端明确拒绝才抛错。
    pub fn conversations(&self) -> Result<ConversationList, WxlikeError> {
        catch_result(|| {
            let pending = self.pending_by_conv()?;
            match self.executor().run("conv.list", &json!({})) {
                Ok(value) => self.conversations_from_remote(&value, &pending),
                Err(err) => self.conversations_from_cache(&pending, &err),
            }
        })
    }

    /// 一页历史。`before_seq = 0` 表示"最新的一页"（与服务端 `conv.history` 同语义）。
    ///
    /// 连不上时退回本地缓存并把 `from_cache` 置真——这是 B3 的验收项（飞行模式下
    /// 打开应用还能看到历史），不是"悄悄返回空列表"。
    pub fn history(
        &self,
        conv: String,
        before_seq: i64,
        limit: i64,
    ) -> Result<MessagePage, WxlikeError> {
        catch_result(|| {
            let my_id = self.my_id();
            let params = json!({ "conv": conv, "before_seq": before_seq, "limit": limit });
            match self.executor().run("conv.history", &params) {
                Ok(page) => {
                    let messages: Vec<ChatMessage> = page["messages"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(|row| row_to_message(row, &my_id, &conv))
                        .collect();
                    self.cache.put_messages(&messages);
                    Ok(MessagePage {
                        next_before_seq: page["next_before_seq"].as_i64().unwrap_or(-1),
                        messages,
                        from_cache: false,
                    })
                }
                Err(err) => {
                    let classified = classify(&err);
                    if !classified.retryable() {
                        return Err(classified);
                    }
                    self.set_online(false);
                    let cursor = if before_seq <= 0 {
                        i64::MAX
                    } else {
                        before_seq
                    };
                    let messages = self.cache.page_messages(&conv, cursor, limit, &my_id)?;
                    Ok(MessagePage {
                        // 缓存页里最旧的一条再往前一格；空页 = 没有更多
                        next_before_seq: messages.first().map(|m| m.seq - 1).unwrap_or(-1),
                        messages,
                        from_cache: true,
                    })
                }
            }
        })
    }

    /// 未读快照。真相在服务端信箱（`crates/message`），这里只做搬运。
    pub fn unread(&self, conv: String) -> Result<UnreadState, WxlikeError> {
        catch_result(|| {
            let view = self
                .executor()
                .run("conv.unread", &json!({ "conv": conv }))
                .map_err(|err| classify(&err))?;
            Ok(view_to_unread(&view))
        })
    }

    /// 把已读游标推到 `upto_seq`；`upto_seq <= 0` = 推到最新。
    pub fn mark_read(&self, conv: String, upto_seq: i64) -> Result<UnreadState, WxlikeError> {
        catch_result(|| {
            let params = if upto_seq > 0 {
                json!({ "conv": conv, "seq": upto_seq })
            } else {
                json!({ "conv": conv })
            };
            let view = self
                .executor()
                .run("conv.ack", &params)
                .map_err(|err| classify(&err))?;
            Ok(view_to_unread(&view))
        })
    }
}
