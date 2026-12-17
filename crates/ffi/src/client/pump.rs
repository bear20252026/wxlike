//! 后台补发线程：唤醒、轮询与单轮扫描发送。

use super::*;

/// 补发线程：一条就够，跟着客户端活。
///
/// 它只在 `online` 时真发——离线时反复撞墙会把 5 次退避额度烧光，用户还没开机
/// 消息就"失败"了（`Outbox::MAX_ATTEMPTS`）。空闲节拍拉长到 30 秒是为了待机省电。
pub(super) fn spawn_pump(weak: Weak<WxlikeClient>, stop: Arc<AtomicBool>, wake: Receiver<()>) {
    std::thread::spawn(move || pump_loop(&weak, &stop, &wake));
}

pub(super) fn pump_loop(weak: &Weak<WxlikeClient>, stop: &AtomicBool, wake: &Receiver<()>) {
    while !stop.load(Ordering::SeqCst) {
        // 客户端已经释放：线程跟着退，别留一个没有主人的轮询
        let Some(this) = weak.upgrade() else { break };
        let tick = pump_once(&this);
        drop(this);
        // 用 recv_timeout 而不是 sleep：停机与状态变化要能立刻打断这一觉
        match wake.recv_timeout(tick) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
}

/// 跑一轮补发，返回下一觉的节拍。
pub(super) fn pump_once(this: &WxlikeClient) -> Duration {
    let online = this.online.load(Ordering::SeqCst);
    let pending = match this.outbox.pending_count() {
        Ok(count) => count > 0,
        Err(err) => {
            this.note_pump_error(&format!("队列读不出来: {err}"));
            false
        }
    };
    if online && pending {
        match this.flush_outbox() {
            Ok(_) => this.clear_pump_error(),
            Err(err) => this.note_pump_error(&err.to_string()),
        }
    }
    // 节拍由共享内核决定：在线且有积压走 BUSY_TICK，其余走 IDLE_TICK；
    // 两者之间的状态抖动已由 online/pending 的实际值覆盖。
    PumpPolicy::next_tick(online, pending)
}
