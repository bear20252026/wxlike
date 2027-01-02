//! 实时事件回调：`EventSink` 与每个 sink 的专用分发队列。
//!
//! 实时事件来自 `WxlikeClient` 的 WS 长连接（`start_realtime` / `subscribe_events`），
//! 不再有 CoreHandle 的通用 JSON result/error 队列。保留两条性质：
//! * 每个 sink 有独立有界队列与分发线程，慢回调不阻塞网络读线程；
//! * 原生回调 panic 不穿 FFI：分发线程 `catch_unwind` 后继续服务。

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde_json::json;

/// 事件回调接口：原生壳实现它来接收 `WxlikeClient` 推送的实时事件 JSON。
#[uniffi::export(callback_interface)]
pub trait EventSink: Send + Sync {
    /// 收到一条事件（JSON 字符串，`kind` 区分 connected/message/disconnected 等）。
    fn on_event(&self, event_json: String);
}

/// 队列容量上限：满了丢最旧并前置 overflow 帧，避免慢回调导致内存无限增长。
const QUEUE_CAP: usize = 1024;
/// 分发线程空闲等待节拍（毫秒）。
const WORKER_TICK_MS: u64 = 100;

#[derive(Default)]
struct QueueState {
    items: VecDeque<String>,
    dropped: u64,
}

struct BoundedQueue {
    items: Mutex<QueueState>,
    signal: Condvar,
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
    fn push(&self, text: String) {
        let mut state = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if state.items.len() >= QUEUE_CAP {
            state.items.pop_front();
            state.dropped += 1;
        }
        state.items.push_back(text);
        self.signal.notify_all();
    }

    fn drain(&self, timeout: Duration, batch: usize) -> Vec<String> {
        let mut state = self.items.lock().unwrap_or_else(|e| e.into_inner());
        if state.items.is_empty() && state.dropped == 0 {
            let (next, _) = self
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
        while let Some(item) = state.items.pop_front() {
            out.push(item);
            if out.len() >= batch + meta {
                break;
            }
        }
        out
    }
}

struct SinkEntry {
    queue: Arc<BoundedQueue>,
}

/// 所有已注册 sink 的扇出注册表。
#[derive(Default)]
pub(crate) struct Sinks {
    inner: Mutex<Vec<SinkEntry>>,
}

impl Sinks {
    /// 把一条事件扇出给所有已注册 sink（非阻塞：有界入队 + 叫醒各自的分发线程）。
    pub(crate) fn fan_out(&self, text: &str) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for entry in inner.iter() {
            entry.queue.push(text.to_string());
        }
    }

    /// 注册一个 sink 并起一条专属分发线程；`closed` 置位后线程退出。
    pub(crate) fn register(&self, sink: Arc<dyn EventSink>, closed: &Arc<AtomicBool>) {
        let queue = Arc::new(BoundedQueue::default());
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.push(SinkEntry {
                queue: queue.clone(),
            });
        }
        let closed = closed.clone();
        std::thread::Builder::new()
            .name("wxlike-sink".to_string())
            .spawn(move || loop {
                if closed.load(Ordering::SeqCst) {
                    break;
                }
                let batch = queue.drain(Duration::from_millis(WORKER_TICK_MS), 1);
                for text in batch {
                    if closed.load(Ordering::SeqCst) {
                        break;
                    }
                    let _ = catch_unwind(AssertUnwindSafe(|| sink.on_event(text.clone())));
                }
            })
            .ok();
    }

    /// 唤醒全部分发线程（句柄 Drop 后让它们看到 closed 并退出）。
    pub(crate) fn wake_all(&self) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for entry in inner.iter() {
            entry.queue.signal.notify_all();
        }
    }
}
