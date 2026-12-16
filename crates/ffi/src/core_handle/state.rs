use super::*;

/// 工作线程与它共享的状态。
pub(super) struct Shared {
    pub(super) jobs: Mutex<VecDeque<Job>>,
    pub(super) job_signal: Condvar,
    pub(super) results: BoundedQueue,
    /// D3：已注册的事件回调（扇出推送，poll 仍是兜底）。
    pub(super) sinks: Sinks,
    pub(super) cancelled: Mutex<HashSet<String>>,
    pub(super) closed: Arc<AtomicBool>,
    /// 用于生成 request_id（单调，避免随机数依赖）。
    pub(super) sequence: AtomicU64,
    /// 工作线程退出信号：dispose 带超时等它，而不是无限 join。
    pub(super) worker_exited: Mutex<bool>,
    pub(super) worker_exit_signal: Condvar,
}

impl Shared {
    pub(super) fn is_cancelled(&self, request_id: &str) -> bool {
        self.cancelled
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains(request_id)
    }
}
