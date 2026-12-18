//! outbox 幂等发送共享契约：泵节拍与发送 payload 纯数据准备。
//!
//! 桌面 `ui/src-tauri` 的重发泵与 `crates/ffi` 的补发线程各有一份发送路径，
//! 本模块把与 IO 无关的收敛点下沉到 client-core：
//!
//! 1. [`PumpPolicy`]：在线/有积压时的忙节拍与空闲节拍（对齐 ffi/桌面现有常量）；
//! 2. [`prepare_send_payload`]：复刻 ffi `try_send` 的 conv 补齐与幂等键补齐，
//!    纯函数、不改入参。
//!
//! 本模块不发网络、不碰队列存储、不引新依赖；壳侧只负责取任务、执行发送与记账。
//!
//! 注：本模块曾含 `SendFlightGate`（按 `task_id` 的客户端单飞闸门），因无生产调用方
//! （FFI 发送走 `send_lock`、桌面重发泵未接入）已于方向 1 闭环第二波退役删除；
//! 并发发送去重由服务端幂等键与既有发送锁承担。若未来需要客户端单飞，应在
//! `crates/ffi` 发送路径或 `ui/src-tauri` 桌面泵接线后重新引入（见 PR 交接）。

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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
