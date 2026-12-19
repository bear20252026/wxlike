//! 取消信号：贯穿"界面点取消 → 传输层中断 → 结果丢弃"整条链路。
//!
//! 一个取消语义要成立，得同时满足四件事，缺一件就会变成"取消了但没用"：
//!
//! 1. **可被观测**：传输层在发请求前、收响应后各查一次（[`Cancellation::check`]）；
//! 2. **可传递**：`Clone` 出去的所有副本指向同一个标志（`Arc<AtomicBool>`）；
//! 3. **可唤醒**：等待中的异步操作（空闲的事件源、长轮询）要在 `cancel()`
//!    的**当次调用**里被叫醒，而不是等它自己的下一次轮询——那是
//!    [`Wake`] 的职责：`cancel()` 既置标志也 `notify()`；
//! 4. **不误伤**：取消是"调用方不要了"，不是失败——所以它有自己的错误码
//!    `cancelled`，不进重试队列（否则用户点了取消，队列还在后台重试 5 次）。
//!
//! [`Wake`] 与 [`race`] 不依赖 tokio（client-core 的 src 侧零运行时依赖，
//! wasm 上也没有多线程），用 `std` 的原子量 + Waker 列表手写。

use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use wxlike_types::DomainError;

/// 取消信号。默认未取消，`Clone` 共享同一个标志与唤醒通道。
pub struct Cancellation(Arc<Inner>);

struct Inner {
    flag: AtomicBool,
    wake: Wake,
}

impl Cancellation {
    /// 新的（未取消）标志。
    #[must_use]
    pub fn new() -> Self {
        Self(Arc::new(Inner {
            flag: AtomicBool::new(false),
            wake: Wake::new(),
        }))
    }

    /// 取消。幂等：重复调用没有副作用。**会唤醒**所有挂在
    /// [`Cancellation::wake`] 上的等待者。
    pub fn cancel(&self) {
        self.0.flag.store(true, Ordering::SeqCst);
        self.0.wake.notify();
    }

    /// 是否已取消。
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.flag.load(Ordering::SeqCst)
    }

    /// 已取消则返回 `cancelled` 错误，否则 `Ok(())`。
    ///
    /// # Errors
    /// 已取消时返回 [`DomainError::Cancelled`]。
    pub fn check(&self) -> Result<(), DomainError> {
        if self.is_cancelled() {
            return Err(DomainError::cancelled());
        }
        Ok(())
    }

    /// 唤醒通道：把它与任意 Future 一起 [`race`]，`cancel()` 一调即返回。
    #[must_use]
    pub fn wake(&self) -> &Wake {
        &self.0.wake
    }
}

impl Default for Cancellation {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for Cancellation {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl std::fmt::Debug for Cancellation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cancellation")
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}

/// 一次性唤醒通道：`notify()` 之后所有 `notified()` 等待立即完成。
///
/// 手写而不是用 `tokio::sync::Notify`：client-core 不依赖任何运行时
/// （tokio 只在 dev-dependencies 里），wasm32 上也没有别的选择。
/// 语义上它是一次性的——`notify` 之后**所有现在与将来的** `notified()`
/// 都立刻完成，恰好就是"取消"要的行为（取消之后不该再有人睡过去）。
pub struct Wake {
    notified: AtomicBool,
    /// 自增 id 索引的等待者表：每个 [`Notified`] 持有自己的 `registration_id`，
    /// drop 时只按 id 精确注销。旧实现用 `Waker::will_wake` 清理，同任务多个
    /// Notified 共享同一 waker 时会误删存活者，导致其永久挂起（issue #653 问题6）。
    wakers: Mutex<Vec<(u64, Waker)>>,
    next_id: AtomicU64,
}

impl Wake {
    /// 新的（未通知）通道。
    #[must_use]
    pub fn new() -> Self {
        Self {
            notified: AtomicBool::new(false),
            wakers: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
        }
    }

    /// 唤醒所有等待者；之后的等待立即完成。幂等。
    pub fn notify(&self) {
        self.notified.store(true, Ordering::Release);
        let mut wakers = self.wakers.lock().unwrap_or_else(|e| e.into_inner());
        let pending = std::mem::take(&mut *wakers);
        drop(wakers);
        for (_, waker) in pending {
            waker.wake();
        }
    }

    /// 等待通知。已通知（含通知多次）时立即完成。
    pub fn notified(&self) -> Notified<'_> {
        Notified {
            source: self,
            registration_id: None,
        }
    }

    /// 注册一个等待者；若 `prev` 为上一轮 id（重复 poll / 任务迁移），先精确摘除旧条目。
    fn register(&self, waker: Waker, prev: Option<u64>) -> u64 {
        let mut wakers = self.wakers.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(prev_id) = prev {
            wakers.retain(|(id, _)| *id != prev_id);
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        wakers.push((id, waker));
        id
    }

    /// 只注销指定 id 的条目；同任务其它 Notified 的 waker 不受影响。
    fn unregister(&self, id: u64) {
        let mut wakers = self.wakers.lock().unwrap_or_else(|e| e.into_inner());
        wakers.retain(|(entry_id, _)| *entry_id != id);
    }
}

impl Default for Wake {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Wake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Wake")
            .field("notified", &self.notified.load(Ordering::Acquire))
            .finish_non_exhaustive()
    }
}

/// [`Wake::notified`] 返回的 Future（借用 [`Wake`]，天然 Unpin）。
pub struct Notified<'a> {
    source: &'a Wake,
    /// 本 future 当前在 [`Wake::wakers`] 中的条目 id；Drop 时只注销自己。
    registration_id: Option<u64>,
}

impl Future for Notified<'_> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        if this.source.notified.load(Ordering::Acquire) {
            return Poll::Ready(());
        }
        // 重复 poll（任务迁移导致 waker 变化）时先取走上一轮 id，register 内精确替换，
        // 避免旧条目残留；不同 Notified 各持独立 id，互不干扰。
        let prev = this.registration_id.take();
        let id = this.source.register(cx.waker().clone(), prev);
        this.registration_id = Some(id);
        // 注册后再查一次：notify 与注册之间的窗口不能漏
        if this.source.notified.load(Ordering::Acquire) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

impl Drop for Notified<'_> {
    fn drop(&mut self) {
        // race 落败 / 订阅被取消时按 id 精确摘除自己的 waker。
        // 不能用 `Waker::will_wake` 清理：同一任务的两个 Notified 共享同一 waker，
        // 旧实现会把存活者的条目一并 retain 掉，导致其再也收不到唤醒而永久挂起
        // （issue #653 问题6）。
        let Some(id) = self.registration_id.take() else {
            return;
        };
        self.source.unregister(id);
    }
}

/// 谁先完成。`Left` / `Right` 对应输入顺序。
pub enum RaceOutcome<A, B> {
    /// 第一个 Future 先完成。
    Left(A),
    /// 第二个 Future 先完成（第一个被丢弃，不再推进）。
    Right(B),
}

/// 两个 Future 赛跑：先完成者胜出，另一个被**丢弃**（其 Drop 即取消）。
///
/// 只支持 `Unpin` 的 Future——`EventSource::next` 返回装箱 Future
/// （async_trait），[`Notified`] 天然 Unpin，两边都满足；这个约束让我们
/// 不需要 pin-project、也不需要 `unsafe`（本 crate `forbid(unsafe_code)`）。
pub fn race<A, B>(left: A, right: B) -> Race<A, B>
where
    A: Future + Unpin,
    B: Future + Unpin,
{
    Race { left, right }
}

/// [`race`] 返回的 Future。
pub struct Race<A, B> {
    left: A,
    right: B,
}

impl<A, B> Future for Race<A, B>
where
    A: Future + Unpin,
    B: Future + Unpin,
{
    type Output = RaceOutcome<A::Output, B::Output>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        if let Poll::Ready(value) = Pin::new(&mut this.left).poll(cx) {
            return Poll::Ready(RaceOutcome::Left(value));
        }
        if let Poll::Ready(value) = Pin::new(&mut this.right).poll(cx) {
            return Poll::Ready(RaceOutcome::Right(value));
        }
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clones_share_one_flag() {
        let a = Cancellation::new();
        let b = a.clone();
        assert!(!b.is_cancelled());
        a.cancel();
        assert!(b.is_cancelled(), "副本必须看到取消");
        assert_eq!(b.check().expect_err("cancelled").code(), "cancelled");
    }

    #[test]
    fn cancel_is_idempotent() {
        let flag = Cancellation::new();
        flag.cancel();
        flag.cancel();
        assert!(flag.is_cancelled());
    }

    /// 取消必须**立刻**唤醒挂在 wake 上的等待者：等下一次轮询不算数。
    #[tokio::test]
    async fn cancel_wakes_pending_waiters_immediately() {
        let flag = Cancellation::new();
        let waiter = flag.wake().notified();
        tokio::pin!(waiter);
        // 未取消时挂起
        tokio::select! {
            _ = &mut waiter => panic!("未通知就完成了"),
            _ = tokio::task::yield_now() => {}
        }
        flag.cancel();
        // 现在 notified 必须 already ready（不是等超时才返回）
        tokio::time::timeout(
            std::time::Duration::from_millis(1_000),
            flag.wake().notified(),
        )
        .await
        .expect("cancel 之后 notified 必须立刻完成");
    }

    /// race：右（取消通道）先完成时，左边的 Future 被丢弃。
    #[tokio::test]
    async fn race_returns_the_first_finisher() {
        let flag = Cancellation::new();
        let never = std::future::pending::<()>();
        let outcome = race(never, flag.wake().notified());
        tokio::pin!(outcome);
        // 没有取消时整体挂起
        tokio::select! {
            _ = &mut outcome => panic!("没取消就出结果了"),
            _ = tokio::task::yield_now() => {}
        }
        flag.cancel();
        match outcome.await {
            RaceOutcome::Right(()) => {}
            RaceOutcome::Left(()) => panic!("never future 不该先完成"),
        }
    }

    /// Notified 被丢弃（race 落败 / 任务取消）时必须清理注册的 waker，
    /// 否则长期运行反复订阅会让 Wake.wakers 无限增长。
    #[tokio::test]
    async fn notified_drop_removes_registered_waker() {
        let wake = std::sync::Arc::new(Wake::new());
        let wake_for_task = wake.clone();
        let handle = tokio::spawn(async move {
            // 一直挂起，直到任务被 abort（Notified 随之 drop）。
            let _ = wake_for_task.notified().await;
        });
        // 等后台任务完成首次 poll 并把 waker 注册进列表。
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert_eq!(
            wake.wakers.lock().unwrap_or_else(|e| e.into_inner()).len(),
            1,
            "挂起的 Notified 应注册一个 waker"
        );
        handle.abort();
        let _ = handle.await;
        assert!(
            wake.wakers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty(),
            "Notified drop 后必须摘除 waker"
        );
    }

    /// 手写计数 Waker：不依赖 tokio 运行时即可验证 notify 是否真的唤醒了存活者。
    #[derive(Default)]
    struct CountWake {
        wakes: std::sync::atomic::AtomicUsize,
    }

    impl std::task::Wake for CountWake {
        fn wake(self: Arc<Self>) {
            self.wakes.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// 回归 issue #653 问题6：同一任务的两个 Notified 共享同一 waker，
    /// drop 其中一个只能移除自己的条目；存活者必须仍在表中且能被 notify 唤醒。
    /// 旧实现用 `retain(|w| !w.will_wake(&waker))` 会把存活者一并误删 → 永久挂起。
    #[test]
    fn drop_one_notified_keeps_same_task_sibling_waker() {
        let wake = Wake::new();
        let counter = Arc::new(CountWake::default());
        let waker = Waker::from(counter.clone());
        let mut cx = Context::from_waker(&waker);

        let mut n1 = wake.notified();
        let mut n2 = wake.notified();
        assert!(Pin::new(&mut n1).poll(&mut cx).is_pending());
        assert!(Pin::new(&mut n2).poll(&mut cx).is_pending());
        assert_eq!(
            wake.wakers.lock().unwrap_or_else(|e| e.into_inner()).len(),
            2,
            "两个 Notified 应各占一个条目"
        );

        // drop 同任务的 n1：旧实现会因 will_wake 把 n2 也删掉。
        drop(n1);
        {
            let remaining = wake.wakers.lock().unwrap_or_else(|e| e.into_inner());
            assert_eq!(
                remaining.len(),
                1,
                "drop 一个 Notified 不得误删同任务存活者的 waker"
            );
            assert!(
                remaining[0].1.will_wake(&waker),
                "存活条目应仍是本任务 waker"
            );
        }

        // notify 必须唤醒仍在表中的 n2（旧实现此处表已空，wakes=0，存活者永久挂起）。
        wake.notify();
        assert_eq!(
            counter.wakes.load(Ordering::SeqCst),
            1,
            "存活的 Notified 必须被 notify 唤醒一次"
        );
        assert!(Pin::new(&mut n2).poll(&mut cx).is_ready());
    }

    /// 同一 Notified 重复 poll（任务迁移）应替换旧条目，而不是堆积多个 waker。
    #[test]
    fn notified_repoll_replaces_registration_without_duplicate() {
        let wake = Wake::new();
        let counter = Arc::new(CountWake::default());
        let waker = Waker::from(counter);
        let mut cx = Context::from_waker(&waker);

        let mut n = wake.notified();
        assert!(Pin::new(&mut n).poll(&mut cx).is_pending());
        assert_eq!(
            wake.wakers.lock().unwrap_or_else(|e| e.into_inner()).len(),
            1
        );

        assert!(Pin::new(&mut n).poll(&mut cx).is_pending());
        assert_eq!(
            wake.wakers.lock().unwrap_or_else(|e| e.into_inner()).len(),
            1,
            "重复 poll 应替换旧条目而非堆积"
        );

        drop(n);
        assert!(
            wake.wakers
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty(),
            "drop 后应清空自己的条目"
        );
    }
}
