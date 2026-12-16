use super::*;

/// 一次 `poll` 最多返回多少条。
pub(super) const POLL_BATCH: usize = 64;
/// `poll` 的超时上限（毫秒）：再长就是在拿 Dart 的线程开玩笑。
pub(super) const MAX_POLL_MS: u64 = 30_000;
/// 队列容量上限（S3 / ADR-29）。**有界**是硬约束：纯回调模式下消费端不 poll，
/// 无界队列会随消息量线性吃内存直到 OOM（2026-11-16 审计探针实证）。满了丢最旧
/// 并累计溢出数，drain 时前置一条 `overflow` 帧让消费者知道丢了多少、据此重同步。
pub(super) const QUEUE_CAP: usize = 1024;

/// 一条排队的请求。
pub(super) struct Job {
    pub(super) request_id: String,
    pub(super) request: ActionRequest,
}

/// 有界事件队列（S3）：results 兜底队列与每个 sink 队列共用此结构。
///
/// 容量 [`QUEUE_CAP`]，满则丢最旧（`pop_front`）并 `dropped += 1`。`drain` 取走
/// 一批时，若期间有溢出，先在批首插一条 `{"kind":"overflow","dropped":N}` 帧
/// 再给真实事件——消费者据此知道"中间丢了 N 条"，可以触发重同步而不是静默缺数据。
pub(super) struct BoundedQueue {
    pub(super) items: Mutex<QueueState>,
    pub(super) signal: Condvar,
}

#[derive(Default)]
pub(super) struct QueueState {
    pub(super) items: VecDeque<String>,
    pub(super) dropped: u64,
}

impl Default for BoundedQueue {
    fn default() -> Self {
        Self {
            items: Mutex::new(QueueState::default()),
            signal: Condvar::new(),
        }
    }
}

impl BoundedQueue {
    /// 入队；满则丢最旧并累计溢出。非阻塞。
    pub(super) fn push(&self, text: String) {
        let mut state = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if state.items.len() >= QUEUE_CAP {
            state.items.pop_front();
            state.dropped += 1;
        }
        state.items.push_back(text);
        self.signal.notify_all();
    }

    /// 取走一批（最多 `batch` 条）。若期间有溢出，批首前置 overflow 帧。
    /// 空则等到超时。overflow 帧不占 batch 名额（它是元信息，不是事件）。
    pub(super) fn drain(&self, timeout: Duration, batch: usize) -> Vec<String> {
        let mut state = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if state.items.is_empty() && state.dropped == 0 {
            let (next, _timeout) = self
                .signal
                .wait_timeout(state, timeout)
                .unwrap_or_else(|e| e.into_inner());
            state = next;
        }
        let mut out = Vec::new();
        let mut meta = 0usize;
        if state.dropped > 0 {
            out.push(json!({"kind": "overflow", "dropped": state.dropped}).to_string());
            state.dropped = 0;
            meta = 1;
        }
        // R5：overflow 是元信息，不占 batch 名额——batch=1 的 sink 线程也能
        // 在同一批里拿到 overflow + 首条真实事件，不再延迟一个 tick。
        while let Some(item) = state.items.pop_front() {
            out.push(item);
            if out.len() >= batch + meta {
                break;
            }
        }
        out
    }

    /// 当前积压条数（测试用）。
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .items
            .len()
    }
}
