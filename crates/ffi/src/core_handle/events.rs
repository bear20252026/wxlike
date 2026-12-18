use super::*;

/// 已注册的事件回调 + 它们的专用分发队列（D3）。
///
/// 扇出语义：每条结果既进 `results`（poll 兜底），也进这里每个 sink 的队列。
/// 每个 sink 配一条分发线程，回调在那条线程上触发——慢回调不阻塞工作线程。
#[derive(Default)]
pub(crate) struct Sinks {
    pub(super) inner: Mutex<Vec<SinkEntry>>,
}

/// 每个 sink 一条队列 + **自己的** condvar。condvar 必须与它等待的那把
/// mutex 一一绑定：pthread（macOS/Linux）禁止同一个 condvar 配多把 mutex
/// （"attempted to use a condition variable with two mutexes"），所以不能
/// 全体 sink 共享一条 condvar——每个 sink 各带一条。
pub(super) struct SinkEntry {
    pub(super) queue: Arc<BoundedQueue>,
}

impl Sinks {
    /// 把一条事件扇出给所有已注册 sink（非阻塞：有界入队 + 叫醒各自的 condvar）。
    pub(crate) fn fan_out(&self, text: &str) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for entry in inner.iter() {
            entry.queue.push(text.to_string());
        }
    }

    /// 注册一个 sink，起一条分发线程。`closed` 用 Shared 的销毁标志，
    /// dispose 置位后分发线程随之退出。
    pub(crate) fn register(&self, sink: Arc<dyn EventSink>, closed: &Arc<AtomicBool>) {
        let queue = Arc::new(BoundedQueue::default());
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.push(SinkEntry {
                queue: queue.clone(),
            });
        }
        let closed = closed.clone();
        // 分发线程：从有界队列取事件 → 调回调。closed 后退出（dispose 会叫醒）。
        // 每次取一条（batch=1），溢出时 drain 会前置 overflow 帧，回调据此重同步。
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
                    // 原生回调（Kotlin/Swift/Dart）内部 panic 不得穿过 FFI 杀掉
                    // 分发线程：catch_unwind 后继续服务后续事件。
                    let _ = catch_unwind(AssertUnwindSafe(|| sink.on_event(text.clone())));
                }
            })
            .ok();
    }

    /// 叫醒所有分发线程（dispose 时让它们看到 closed 后退出）。
    pub(crate) fn wake_all(&self) {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        for entry in inner.iter() {
            entry.queue.signal.notify_all();
        }
    }
}

/// 工作线程空闲等待的节拍（毫秒）。只影响"销毁后多久退出"与补发频率。
pub(super) const WORKER_TICK_MS: u64 = 100;
