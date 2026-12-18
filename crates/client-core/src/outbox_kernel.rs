//! outbox 幂等发送共享契约：泵节拍、发送 payload 纯数据准备、按 task_id 的单飞闸门。
//!
//! 桌面 `ui/src-tauri` 的重发泵与 `crates/ffi` 的补发线程各有一份发送路径，
//! 本模块把三处与 IO 无关的收敛点下沉到 client-core：
//!
//! 1. [`PumpPolicy`]：在线/有积压时的忙节拍与空闲节拍（对齐 ffi/桌面现有常量）；
//! 2. [`prepare_send_payload`]：复刻 ffi `try_send` 的 conv 补齐与幂等键补齐，
//!    纯函数、不改入参；
//! 3. [`SendFlightGate`]：按 `task_id` 的单飞闸门，防止补发泵与用户重试并发发同一条任务。
//!
//! 本模块不发网络、不碰队列存储、不引新依赖；壳侧只负责取任务、执行发送与记账。

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;
use thiserror::Error;

/// 队列有活且在线时的补发节拍（对齐 ffi `BUSY_TICK` 与桌面泵口径）。
pub const BUSY_TICK: Duration = Duration::from_millis(1_000);

/// 离线或空队列时的空闲节拍（对齐 ffi `IDLE_TICK`；待机省电，不做秒级空转）。
pub const IDLE_TICK: Duration = Duration::from_secs(30);

/// 一轮 flush 最多发送的任务数（对齐 ffi `FLUSH_BATCH`）。
pub const FLUSH_BATCH: u32 = 20;

/// 泵节拍策略：离线或空队列拉长到空闲节拍，在线且有积压时用忙节拍。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PumpPolicy;

impl PumpPolicy {
    /// 计算下一轮泵的等待时长。
    ///
    /// `online && has_pending` 时返回 [`BUSY_TICK`]，其余情况（离线、空队列）
    /// 一律返回 [`IDLE_TICK`]：离线时反复撞墙只会烧光退避额度，空队列时空转耗电。
    #[must_use]
    pub fn next_tick(online: bool, has_pending: bool) -> Duration {
        if online && has_pending {
            BUSY_TICK
        } else {
            IDLE_TICK
        }
    }
}

/// 发送 payload 准备失败：目标会话缺失且任务级兜底也为空。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SendPayloadError {
    /// payload 没有非空 `conv`，`conv_fallback` 也为空，无法确定发送目标。
    #[error("队列里的这条没有目标会话")]
    EmptyConv,
}

/// 准备一条待发送 payload：补 `conv` 与 `idempotency_key`，返回新对象。
///
/// 规则（与 ffi `try_send` 的纯数据部分一致，并把"空串 conv"也纳入兜底）：
///
/// - `conv`：payload 中已有非空字符串则原样保留；缺失、空串或非字符串时用
///   `conv_fallback`；两者皆空返回 [`SendPayloadError::EmptyConv`]。
/// - `idempotency_key`：缺失或为空串时补 `task_id`；已有非空 key 原样保留，
///   不覆盖调用方（图片/回复）自带的键。
///
/// 所有补齐都在入参的克隆体上进行，**不修改** `payload`。
pub fn prepare_send_payload(
    payload: &Value,
    task_id: &str,
    conv_fallback: &str,
) -> Result<Value, SendPayloadError> {
    let conv = resolve_conv(payload, conv_fallback)?;
    let mut prepared = payload.clone();
    fill_conv(&mut prepared, &conv);
    fill_idempotency_key(&mut prepared, task_id);
    Ok(prepared)
}

/// 解析最终目标会话：优先 payload 内的非空 `conv`，否则用任务级兜底。
fn resolve_conv(payload: &Value, conv_fallback: &str) -> Result<String, SendPayloadError> {
    let from_payload = payload
        .get("conv")
        .and_then(Value::as_str)
        .filter(|conv| !conv.is_empty());
    let conv = from_payload.unwrap_or(conv_fallback);
    if conv.is_empty() {
        return Err(SendPayloadError::EmptyConv);
    }
    Ok(conv.to_owned())
}

/// 仅在 payload 没有非空字符串 `conv` 时写入解析出的会话 id。
fn fill_conv(prepared: &mut Value, conv: &str) {
    let keep_existing = prepared
        .get("conv")
        .and_then(Value::as_str)
        .is_some_and(|existing| !existing.is_empty());
    if !keep_existing {
        prepared["conv"] = Value::String(conv.to_owned());
    }
}

/// `idempotency_key` 缺失或为空串时补 `task_id`；已有非空值不覆盖。
fn fill_idempotency_key(prepared: &mut Value, task_id: &str) {
    let key_missing = prepared
        .get("idempotency_key")
        .and_then(Value::as_str)
        .is_none_or(str::is_empty);
    if key_missing {
        prepared["idempotency_key"] = Value::String(task_id.to_owned());
    }
}

/// 按 `task_id` 的单飞发送闸门：同一任务同一时刻只允许一条发送路径在飞。
///
/// 桌面重发泵与"用户点发送/重试"可能同时看到同一条 pending 任务；没有闸门时
/// 两边各发一次（幂等键相同，服务端会去重，但请求翻倍、测试里请求数翻倍）。
/// 闸门只负责占用/释放，不关心发送结果；`Mutex` poison 时按内部值继续，不 panic。
///
/// **预留原语（reserved primitive，#571 方向 1）**：截至 2026-12-18，本闸门仅被
/// 本模块 [`FlightGuard`] 与单元测试使用；FFI 发送路径（`crates/ffi` 的
/// `send_lock`）与桌面重发泵均未接入，全仓生产调用方为 0。接线计划见
/// `docs/architecture/15-rfc571-direction1-transport-ffi.md` §7 步骤 4。接线完成前，
/// 并发发送去重仍依赖服务端幂等键与既有 `send_lock`，不得据此声称客户端单飞已生效。
#[derive(Debug, Default)]
pub struct SendFlightGate {
    in_flight: Mutex<HashSet<String>>,
}

impl SendFlightGate {
    /// 创建空闸门。
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 尝试占用 `task_id`：已在飞返回 `None`，否则返回 [`FlightGuard`]。
    ///
    /// 守卫 Drop 时自动释放；调用方应把守卫持有到发送结束（含失败）。
    pub fn try_begin(&self, task_id: &str) -> Option<FlightGuard<'_>> {
        let mut in_flight = self.lock();
        if !in_flight.insert(task_id.to_owned()) {
            return None;
        }
        Some(FlightGuard {
            gate: self,
            task_id: task_id.to_owned(),
        })
    }

    /// 是否有任意任务正在飞（诊断/测试用）。
    #[must_use]
    pub fn is_busy(&self) -> bool {
        !self.lock().is_empty()
    }

    /// 释放指定任务的占用（由 [`FlightGuard`] Drop 调用）。
    fn release(&self, task_id: &str) {
        self.lock().remove(task_id);
    }

    /// 取内部集合锁；poison 时取回内部值继续，避免一次 panic 永久卡死发送路径。
    fn lock(&self) -> MutexGuard<'_, HashSet<String>> {
        self.in_flight
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

/// 单飞守卫：Drop 时释放对应 `task_id`，保证发送结束（含 panic 展开）后可再发。
#[derive(Debug)]
pub struct FlightGuard<'a> {
    gate: &'a SendFlightGate,
    task_id: String,
}

impl FlightGuard<'_> {
    /// 被占用的任务 id。
    #[must_use]
    pub fn task_id(&self) -> &str {
        &self.task_id
    }
}

impl Drop for FlightGuard<'_> {
    fn drop(&mut self) {
        self.gate.release(&self.task_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    #[test]
    fn pump_policy_ticks_busy_only_when_online_and_pending() {
        assert_eq!(PumpPolicy::next_tick(true, true), BUSY_TICK);
        assert_eq!(PumpPolicy::next_tick(true, false), IDLE_TICK);
        assert_eq!(PumpPolicy::next_tick(false, true), IDLE_TICK);
        assert_eq!(PumpPolicy::next_tick(false, false), IDLE_TICK);
        assert_eq!(BUSY_TICK, Duration::from_millis(1_000));
        assert_eq!(IDLE_TICK, Duration::from_secs(30));
        assert_eq!(FLUSH_BATCH, 20);
    }

    #[test]
    fn prepare_fills_conv_from_fallback_and_key_from_task_id() -> Result<(), SendPayloadError> {
        let prepared = prepare_send_payload(&json!({"text": "hi"}), "task-1", "conv-fallback")?;
        assert_eq!(prepared["conv"], "conv-fallback");
        assert_eq!(prepared["idempotency_key"], "task-1");
        Ok(())
    }

    #[test]
    fn prepare_keeps_existing_conv_and_nonempty_key() -> Result<(), SendPayloadError> {
        let original = json!({
            "conv": "conv-existing",
            "idempotency_key": "key-existing",
            "text": "hi",
        });
        let prepared = prepare_send_payload(&original, "task-1", "conv-fallback")?;
        assert_eq!(prepared["conv"], "conv-existing");
        assert_eq!(prepared["idempotency_key"], "key-existing");
        Ok(())
    }

    #[test]
    fn prepare_fills_empty_conv_and_empty_key() -> Result<(), SendPayloadError> {
        let prepared = prepare_send_payload(
            &json!({"conv": "", "idempotency_key": ""}),
            "task-1",
            "conv-fallback",
        )?;
        assert_eq!(prepared["conv"], "conv-fallback");
        assert_eq!(prepared["idempotency_key"], "task-1");
        Ok(())
    }

    #[test]
    fn prepare_rejects_when_both_conv_sources_empty() {
        let err = prepare_send_payload(&json!({"text": "hi"}), "task-1", "");
        assert!(matches!(err, Err(SendPayloadError::EmptyConv)));
        let err = prepare_send_payload(&json!({"conv": ""}), "task-1", "");
        assert!(matches!(err, Err(SendPayloadError::EmptyConv)));
    }

    #[test]
    fn prepare_does_not_mutate_original_payload() -> Result<(), SendPayloadError> {
        let original = json!({"text": "hi"});
        let before = original.clone();
        let _prepared = prepare_send_payload(&original, "task-1", "conv-fallback")?;
        assert_eq!(original, before, "入参对象必须保持不变");
        assert!(original.get("conv").is_none());
        assert!(original.get("idempotency_key").is_none());
        Ok(())
    }

    #[test]
    fn gate_rejects_duplicate_begin_and_releases_on_drop() {
        let gate = SendFlightGate::new();
        let first = gate.try_begin("task-1");
        assert!(first.is_some());
        assert!(gate.is_busy());
        assert!(
            gate.try_begin("task-1").is_none(),
            "同 task_id 并发重复 begin 必须被拒"
        );
        drop(first);
        assert!(!gate.is_busy());
        assert!(gate.try_begin("task-1").is_some(), "Drop 后应可再次 begin");
    }

    #[test]
    fn gate_allows_different_tasks_in_parallel() {
        let gate = SendFlightGate::new();
        let a = gate.try_begin("task-a");
        let b = gate.try_begin("task-b");
        assert!(a.is_some());
        assert!(b.is_some());
        assert_eq!(a.as_ref().map(FlightGuard::task_id), Some("task-a"));
        assert_eq!(b.as_ref().map(FlightGuard::task_id), Some("task-b"));
    }

    #[test]
    fn concurrent_begin_same_task_only_one_wins() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        let gate = Arc::new(SendFlightGate::new());
        let start = Arc::new(std::sync::Barrier::new(8));
        // 闸门释放由主线程通过 `released` 标志统一放行；赢家线程自旋等待，
        // 不参与任何需要主线程配合的 Barrier，避免断言失败时互相死等。
        let released = Arc::new(AtomicBool::new(false));
        let winners = Arc::new(AtomicUsize::new(0));
        let (attempted_tx, attempted_rx) = std::sync::mpsc::channel::<bool>();

        let mut wins = 0usize;
        let mut busy_while_held = false;
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..8 {
                let gate = gate.clone();
                let start = start.clone();
                let released = released.clone();
                let winners = winners.clone();
                let attempted_tx = attempted_tx.clone();
                handles.push(scope.spawn(move || {
                    start.wait();
                    // 守卫绑定在局部变量上并显式持有到主线程放行之后。
                    let outcome = gate.try_begin("same-task");
                    if outcome.is_some() {
                        winners.fetch_add(1, Ordering::SeqCst);
                    }
                    let _ = attempted_tx.send(outcome.is_some());
                    while !released.load(Ordering::Acquire) {
                        std::thread::yield_now();
                    }
                    drop(outcome);
                }));
            }
            drop(attempted_tx);
            for _ in 0..8 {
                if attempted_rx
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap_or(false)
                {
                    wins += 1;
                }
            }
            // 8 个线程都已尝试完毕且守卫尚未释放：此时闸门必须仍被占用。
            busy_while_held = gate.is_busy();
            released.store(true, Ordering::Release);
            for handle in handles {
                let _ = handle.join();
            }
        });
        assert_eq!(wins, 1, "同一 task_id 并发抢占只能有一个赢家");
        assert_eq!(winners.load(Ordering::SeqCst), 1);
        assert!(busy_while_held, "赢家持有守卫期间闸门应为占用");
        assert!(!gate.is_busy(), "所有守卫释放后闸门应为空");
    }
}
