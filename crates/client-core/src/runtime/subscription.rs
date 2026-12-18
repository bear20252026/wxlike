//! 事件订阅：**先落盘、再交付**。
//!
//! 顺序不能反。反过来（先交给 UI、再落盘）时，用户看到的最后几条消息在
//! 刷新之后会消失——因为刷新是从本地库重放的，而那几条还没进库。
//!
//! 三条规则：
//!
//! 1. `next()` 拿到事件先 `append_event`（幂等），落盘成功才推进游标，
//!    然后才交给调用方；
//! 2. 同一 `event_id` 重投只交付一次（重连重放是常态，不是异常）；
//! 3. `cancel()` 之后 `next()` 立刻返回 `cancelled`，不再碰网络与存储。

use wxlike_types::{Cursor, CursorKind, DomainError, EventEnvelope, Seq, SubscribeRequest};

use crate::cancel::{Cancellation, RaceOutcome};
use crate::ports::{decode_event_cursor, EventSource, Ports, StoreError};

/// 一条事件订阅。
pub struct EventSubscription {
    source: Box<dyn EventSource>,
    ports: Ports,
    request: SubscribeRequest,
    cancel: Cancellation,
}

impl EventSubscription {
    /// 由 `Session::subscribe` 构造。
    #[must_use]
    pub fn new(
        source: Box<dyn EventSource>,
        ports: Ports,
        request: SubscribeRequest,
        cancel: Cancellation,
    ) -> Self {
        Self {
            source,
            ports,
            request,
            cancel,
        }
    }

    /// 下一条要交付给调用方的事件。
    ///
    /// 返回 `None` 表示流正常结束（服务端要求换连接），调用方应重新订阅。
    ///
    /// # Errors
    /// 被取消、传输失败、本地落盘失败。
    pub async fn next(&mut self) -> Result<Option<EventEnvelope>, DomainError> {
        loop {
            self.cancel.check()?;
            let Some(event) = self.pull().await? else {
                return Ok(None);
            };
            let fresh = self.persist(&event).await?;
            if fresh && self.request.accepts(&event) {
                return Ok(Some(event));
            }
            // 重复投递、或调用方不关心这一类：继续拉，不打扰调用方
        }
    }

    async fn pull(&mut self) -> Result<Option<EventEnvelope>, DomainError> {
        // 与取消通道赛跑：`cancel()` 一调，`source.next()` 的 Future 被
        // 丢弃——WebSocket 的轮询循环 / 长轮询的 sleep 都随它一起结束，
        // `next()` 立刻以 `cancelled` 返回，而不是等源自己吐下一条。
        // （`self.source` 可变借用与 `self.cancel` 共享借用不相交。）
        let cancelled = self.cancel.wake().notified();
        match crate::cancel::race(self.source.next(), cancelled).await {
            RaceOutcome::Left(result) => result.map_err(|err| err.into_domain()),
            RaceOutcome::Right(()) => Err(DomainError::cancelled()),
        }
    }

    /// 落盘 + 推进游标。返回"是不是新事件"。
    async fn persist(&self, event: &EventEnvelope) -> Result<bool, DomainError> {
        let fresh = self
            .ports
            .store
            .append_event(event)
            .await
            .map_err(store_error)?;
        // 游标必须绑定事件所属会话：不同会话的 seq 各自从 1 开始，
        // 用一个全局游标推进会在两个会话之间来回“前进/回退”。
        let target = cursor_for_event(event);
        // 单调保护 + 重复事件补推进：
        // - 崩溃在 append 之后、put_cursor 之前，重连重放时 append 返回 false，
        //   旧实现直接 return 不推进游标，导致游标永久卡在崩溃点（卡死/重复重放）；
        // - 乱序到达（seq 5 后又来 seq 3）时不能回退游标，也不能让 store 的
        //   拒绝回退错误冒泡成 next() 失败。这里先读当前游标，仅在前进时写入。
        let current = self
            .ports
            .store
            .cursor(event.conv.as_ref())
            .await
            .map_err(store_error)?;
        if cursor_advances(current.as_ref(), &target)? {
            self.ports
                .store
                .put_cursor(&target)
                .await
                .map_err(store_error)?;
        }
        Ok(fresh)
    }

    /// 取消订阅。幂等，可在另一个任务里调用。
    pub fn cancel(&self) {
        self.cancel.cancel();
    }

    /// 是否已取消。
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// 主动关闭底层连接。
    pub async fn close(&mut self) {
        self.cancel.cancel();
        self.source.close().await;
    }
}

fn store_error(error: StoreError) -> DomainError {
    match error {
        StoreError::QuotaExceeded => DomainError::unavailable("本地存储空间不足，事件无法落盘"),
        StoreError::Busy => DomainError::unavailable("本地存储正忙"),
        StoreError::Unavailable(why) => DomainError::unavailable(format!("本地存储不可用：{why}")),
        StoreError::Corrupt(why) => DomainError::internal(format!("本地数据损坏：{why}")),
    }
}

/// 由事件构造绑定其所属会话的 Event 游标（不同会话 seq 各自独立）。
fn cursor_for_event(event: &EventEnvelope) -> Cursor {
    match event.conv.as_ref() {
        Some(conv) => Cursor::at_conv(CursorKind::Event, conv, Seq::new(event.seq.get())),
        None => Cursor::at(CursorKind::Event, Seq::new(event.seq.get())),
    }
}

/// 目标游标是否严格领先于当前游标。
///
/// `current = None`（首次订阅）允许写入；相等（重复事件）或回退（乱序迟到）
/// 都返回 `false`，避免游标倒退或无谓写盘。当前游标损坏时按存储错误上抛，
/// 不静默覆盖。
fn cursor_advances(current: Option<&Cursor>, target: &Cursor) -> Result<bool, DomainError> {
    let Some(current) = current else {
        return Ok(true);
    };
    let current_value = decode_event_cursor(current).map_err(store_error)?;
    let target_value = target
        .decode()
        .map_err(|err| DomainError::internal(format!("目标事件游标非法：{err}")))?;
    Ok(target_value.seq.get() > current_value.seq.get())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cursor(seq: u64) -> Cursor {
        Cursor::at(CursorKind::Event, Seq::new(seq))
    }

    #[test]
    fn cursor_advances_only_on_strictly_greater_seq() {
        // 首次（None）允许写入。
        assert!(cursor_advances(None, &cursor(1)).unwrap());
        // 前进。
        assert!(cursor_advances(Some(&cursor(1)), &cursor(2)).unwrap());
        // 相等（重复投递）不写。
        assert!(!cursor_advances(Some(&cursor(2)), &cursor(2)).unwrap());
        // 回退（乱序迟到）不写，避免游标倒退。
        assert!(!cursor_advances(Some(&cursor(5)), &cursor(3)).unwrap());
    }
}
