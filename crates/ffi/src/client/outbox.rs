//! 发件箱域：补发、状态、重试与丢弃。
//!
//! 由 `client/mod.rs` 按职责机械拆出；方法签名、`#[uniffi::export]` 与导出面不变。

use super::panic_guard::catch_result;
use super::*;

#[uniffi::export]
impl WxlikeClient {
    /// 跑一轮补发（到点的任务逐条发；限流 Deny 或可重试失败即停，见 `Outbox::flush_with_limiter`）。
    pub fn flush_outbox(&self) -> Result<FlushReport, WxlikeError> {
        catch_result(|| {
            let _sending = self
                .send_lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let report = self
                .outbox
                .flush_with_limiter(Self::now_ms(), FLUSH_BATCH, &self.avalanche, |task| {
                    match self.try_send(task) {
                        Ok(msg_id) => {
                            // flush_with 在 Ok 后会自行 mark_sent；这里必须补本地渲染
                            // 缓存占位行（complete_sent 内 mark_sent 幂等），否则补发
                            // 成功的消息只改了队列状态、缓存里没有，UI 看不到已发送。
                            self.complete_sent(task, msg_id);
                            Ok(())
                        }
                        Err(failure) => Err(failure),
                    }
                })
                .map_err(|e| WxlikeError::unexpected(format!("flush: {e}")))?;
            Ok(FlushReport {
                sent: i64::from(report.sent),
                retrying: i64::from(report.retrying),
                failed: i64::from(report.failed),
            })
        })
    }

    /// 队列现状：待发送/失败的行 + 计数（UI 的"待发送"角标与重试按钮）。
    pub fn outbox_status(&self) -> Result<OutboxSummary, WxlikeError> {
        catch_result(|| {
            let mut entries: Vec<OutboxEntry> = Vec::new();
            for task in self.scan_pending()? {
                entries.push(entry_of(task, OutboxState::Pending));
            }
            for task in self.failed_tasks()? {
                entries.push(entry_of(task, OutboxState::Failed));
            }
            Ok(OutboxSummary {
                pending: i64::from(
                    self.outbox
                        .pending_count()
                        .map_err(|e| WxlikeError::unexpected(e.to_string()))?,
                ),
                failed: entries
                    .iter()
                    .filter(|e| e.state == OutboxState::Failed)
                    .count() as i64,
                entries,
            })
        })
    }

    /// 用户点"重试"：清零退避计数，立刻再发这一条。
    pub fn retry_outbox(&self, task_id: String) -> Result<OutboxSummary, WxlikeError> {
        catch_result(|| {
            // 持锁再 requeue：否则补发线程可能在 requeue 之后、send_now 之前
            // 抢到这条任务，于是同一条消息发两次。
            let _sending = self
                .send_lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            self.outbox
                .requeue(&task_id, Self::now_ms())
                .map_err(|e| WxlikeError::unexpected(format!("requeue: {e}")))?;
            let task = self
                .scan_pending()?
                .into_iter()
                .find(|t| t.task_id == task_id)
                .ok_or_else(|| WxlikeError::unexpected(format!("队列里没有 {task_id}")))?;
            self.send_now(&task);
            self.outbox_status()
        })
    }

    /// 用户放弃这条消息。
    pub fn drop_outbox(&self, task_id: String) -> Result<bool, WxlikeError> {
        catch_result(|| {
            self.outbox
                .remove(&task_id)
                .map_err(|e| WxlikeError::unexpected(format!("drop: {e}")))
        })
    }

    // ---------------------------------------------------------------- 媒体上传
}
