//! outbox 幂等发送共享契约：泵节拍、payload 准备与 SQLite 发送队列。
//!
//! 桌面 `ui/src-tauri` 的重发泵与 `crates/ffi` 的补发线程各有一份发送路径，
//! 本模块把与 IO 无关的收敛点下沉到 client-core：
//!
//! 1. [`PumpPolicy`]：在线/有积压时的忙节拍与空闲节拍（对齐 ffi/桌面现有常量）；
//! 2. [`prepare_send_payload`]：复刻 ffi `try_send` 的 conv 补齐与幂等键补齐，
//!    纯函数、不改入参；
//! 3. 发送队列共享类型 [`OutboxTask`] / [`SendFailure`] / [`FlushReport`] 与
//!    退避常量（默认特性即可用，wasm 安全）；
//! 4. `sqlite` feature 下的 [`Outbox`]：SQLite 持久化、重试退避、重启续跑与
//!    带防雪崩漏斗的 [`Outbox::flush_with_limiter`]。
//!
//! 本模块的纯数据部分不发网络、不碰队列存储、不引新依赖；SQLite 实现仅在
//! `sqlite` feature 下编译，壳侧只负责取任务、执行发送与记账。
//!
//! 注：本模块曾含 `SendFlightGate`（按 `task_id` 的客户端单飞闸门），因无生产调用方
//! （FFI 发送走 `send_lock`、桌面重发泵未接入）已于方向 1 闭环第二波退役删除；
//! 并发发送去重由服务端幂等键与既有发送锁承担。若未来需要客户端单飞，应在
//! `crates/ffi` 发送路径或 `ui/src-tauri` 桌面泵接线后重新引入（见 PR 交接）。

use std::time::Duration;

use serde_json::Value;
use thiserror::Error;

use crate::runtime::Backoff;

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

// ===========================================================================
// 客户端发送队列（outbox）：自旧 core crate 的 outbox 实现下沉到 client-core。
//
// 幂等靠 `task_id`：同一个任务重试时 `task_id` 不变，服务端用它派生 `msg_id`
// （`POST /api/conv/{c}/send` 的 `idempotency_key`），重试不会变成两条消息。
// 纯类型在默认特性下即可用（wasm 安全）；`Outbox` 与 SQLite 测试仅在 `sqlite`
// feature 下编译。
// ===========================================================================

/// 最多尝试几次（含首次）。超过就进入 `failed`，等用户点重试。
///
/// 数值来自 [`Backoff::DEFAULT`]——退避策略全仓库只有一份，这里保留常量名
/// 是为了不破坏已有调用点。
pub const MAX_ATTEMPTS: u32 = Backoff::DEFAULT.max_attempts;
/// 首次重试延迟（见 [`Backoff`]）。
pub const BASE_DELAY_MS: u64 = Backoff::DEFAULT.base_ms;
/// 退避上限（见 [`Backoff`]）。
pub const MAX_DELAY_MS: u64 = Backoff::DEFAULT.max_ms;

/// 一条待发送的消息。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxTask {
    /// 幂等任务 id（重试不变，服务端据此去重）。
    pub task_id: String,
    /// 目标会话 id。
    pub conv_id: String,
    /// 业务类型：`text` / `image` / `redpacket` …（由调用方定义，队列不解释）。
    pub kind: String,
    /// 消息 payload（JSON）。
    pub payload: serde_json::Value,
    /// 已尝试次数。
    pub attempts: u32,
    /// 毫秒时间戳；`due()` 只取 `<= now` 的行。
    pub next_retry_at: i64,
    /// 最近一次失败原因。
    pub last_error: Option<String>,
}

/// 发送失败的原因，决定"重试"还是"放弃"。
///
/// 这个区分很关键：403（不是群成员）重试 5 次也不会成功，只会让用户等 30 秒
/// 才看到失败；而连接断开值得重试。把判断交给**知道错误语义的那一层**（调用方），
/// 队列只负责执行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendFailure {
    /// 失败描述（写入 `last_error` / 展示给用户）。
    pub message: String,
    /// 是否可重试（连接层错误为 true；403/格式错误为 false）。
    pub retryable: bool,
    /// 被本地漏斗挡下：**不计入尝试次数**。
    ///
    /// 这一条很关键：限流不是"这条消息发不出去"，是"现在别发"。把它算成失败，
    /// 用户会看到"发送失败"——而实际上再等一秒就好了，而且重试 5 次就把额度烧光、
    /// 消息直接进 failed 状态。
    pub throttled: bool,
}

impl SendFailure {
    /// 通用错误归类：**默认可重试**。不知道错误语义时不要猜"永久失败"，
    /// 一次偶发的磁盘满被归成永久，用户看到的就是"永远发不出去"。
    ///
    /// 接受任意 [`std::fmt::Display`] 错误（含 `anyhow::Error`），因此
    /// client-core 默认特性不必依赖 anyhow。
    pub fn from_err<E: std::fmt::Display>(err: &E) -> Self {
        Self::retryable(format!("{err}"))
    }

    /// 构造一个可重试失败。
    pub fn retryable(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
            throttled: false,
        }
    }

    /// 构造一个永久失败（不再自动重试）。
    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: false,
            throttled: false,
        }
    }

    /// 本地限流：这一轮到此为止，**不动 attempts**。
    pub fn throttled(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            retryable: true,
            throttled: true,
        }
    }
}

/// 一轮 flush 的结果。
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FlushReport {
    /// 本轮成功发送数。
    pub sent: u32,
    /// 失败但会重试。
    pub retrying: u32,
    /// 失败且不再重试（非重试错误，或次数用尽）。
    pub failed: u32,
    /// 被本地漏斗挡下（不计尝试次数，下一轮再来）。
    pub throttled: u32,
}

/// 指数退避：1s、2s、4s、8s、16s，上限 30s。
///
/// `attempts` 是**已经失败的次数**（首次失败传 1）。实现只有一份：
/// [`Backoff::DEFAULT`] 的 1-based 兼容方法 [`Backoff::delay_ms_1based`]。
#[must_use]
pub fn backoff_ms(attempts: u32) -> u64 {
    Backoff::DEFAULT.delay_ms_1based(attempts)
}

/// 为一条新的 outbox 任务生成稳定 128-bit 十六进制 id。
///
/// FFI 侧需要先拿到 id 再按任务加发送闸（避免同一任务被补发线程和用户发送
/// 并发送出），因此把生成器开放为 `sqlite` 特性下的公共函数；`Outbox::enqueue`
/// 与 FFI 的显式入队路径共用同一份实现，不再各写一套随机 id。
#[cfg(feature = "sqlite")]
pub fn new_task_id() -> String {
    use rand::RngCore as _;
    let mut id = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut id);
    hex::encode(id)
}

#[cfg(feature = "sqlite")]
mod sqlite_outbox {
    use super::{backoff_ms, new_task_id, FlushReport, OutboxTask, SendFailure, MAX_ATTEMPTS};
    use crate::avalanche::{Avalanche, Verdict};
    use anyhow::Context as _;
    use rusqlite::{params, Connection, OptionalExtension};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// SQLite 持久化发送队列（`sqlite` feature）。
    ///
    /// `None` = 内存库（测试用）；文件库与壳侧 `LocalStore` 同路径，
    /// 各自一条连接：WAL + busy_timeout 下并发写是安全的。
    pub struct Outbox {
        conn: Mutex<Connection>,
    }

    impl Outbox {
        /// 打开队列：`path = None` 用内存库；文件库开启 WAL 与 5s busy_timeout。
        pub fn open(path: Option<&str>) -> anyhow::Result<Self> {
            let conn = match path {
                Some(p) => Connection::open(p).with_context(|| format!("open outbox db {p}"))?,
                None => Connection::open_in_memory()?,
            };
            // 与 LocalStore / MessageStore 共用同一个文件时，写锁竞争靠它等
            conn.busy_timeout(std::time::Duration::from_secs(5))?;
            conn.execute_batch(
                r#"
                PRAGMA journal_mode = WAL;
                CREATE TABLE IF NOT EXISTS outbox (
                    task_id       TEXT PRIMARY KEY,
                    conv_id       TEXT NOT NULL,
                    kind          TEXT NOT NULL,
                    payload       TEXT NOT NULL,
                    attempts      INTEGER NOT NULL DEFAULT 0,
                    next_retry_at INTEGER NOT NULL,
                    created_at    INTEGER NOT NULL,
                    last_error    TEXT,
                    -- pending: 等待发送；sent: 已送达；failed: 不再自动重试
                    state         TEXT NOT NULL
                );
                -- due() 的热路径：按状态筛 + 按时间排序
                CREATE INDEX IF NOT EXISTS outbox_ready ON outbox(state, next_retry_at);
                "#,
            )
            .context("outbox schema")?;
            Ok(Self {
                conn: Mutex::new(conn),
            })
        }

        fn c(&self) -> MutexGuard<'_, Connection> {
            self.conn.lock().unwrap_or_else(PoisonError::into_inner)
        }

        /// 入队，返回 `task_id`。**调用方要把这个 id 当作幂等键**：
        /// 重试用同一个 id，服务端就不会产生第二条消息。
        pub fn enqueue(
            &self,
            conv_id: &str,
            kind: &str,
            payload: &serde_json::Value,
        ) -> anyhow::Result<String> {
            let task_id = new_task_id();
            self.enqueue_with_id(&task_id, conv_id, kind, payload, now_ms())?;
            Ok(task_id)
        }

        /// 指定 id 入队（重试/重放时用）。已存在则**忽略**——同一条消息不该入队两次。
        pub fn enqueue_with_id(
            &self,
            task_id: &str,
            conv_id: &str,
            kind: &str,
            payload: &serde_json::Value,
            now_ms: i64,
        ) -> anyhow::Result<()> {
            self.c().execute(
                "INSERT INTO outbox(task_id, conv_id, kind, payload, attempts, next_retry_at, created_at, state)
                 VALUES(?1, ?2, ?3, ?4, 0, ?5, ?5, 'pending')
                 ON CONFLICT(task_id) DO NOTHING",
                params![
                    task_id,
                    conv_id,
                    kind,
                    serde_json::to_string(payload).context("serialize payload")?,
                    now_ms
                ],
            )?;
            Ok(())
        }

        /// 到点该发的任务，按"最早该发"优先。
        pub fn due(&self, now_ms: i64, limit: u32) -> anyhow::Result<Vec<OutboxTask>> {
            let c = self.c();
            let mut stmt = c.prepare(
                "SELECT task_id, conv_id, kind, payload, attempts, next_retry_at, last_error
                 FROM outbox
                 WHERE state = 'pending' AND next_retry_at <= ?1
                 ORDER BY next_retry_at, created_at
                 LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![now_ms, limit], row_to_task)?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        }

        /// 标记任务已送达。
        pub fn mark_sent(&self, task_id: &str) -> anyhow::Result<()> {
            self.c().execute(
                "UPDATE outbox SET state = 'sent', last_error = NULL WHERE task_id = ?1",
                params![task_id],
            )?;
            Ok(())
        }

        /// 记一次失败。返回下一次重试的时间；`None` = 不再重试（已标记 failed）。
        pub fn record_failure(
            &self,
            task_id: &str,
            error: &str,
            now_ms: i64,
        ) -> anyhow::Result<Option<i64>> {
            let c = self.c();
            let attempts: Option<u32> = c
                .query_row(
                    "SELECT attempts FROM outbox WHERE task_id = ?1",
                    params![task_id],
                    |r| r.get::<_, i64>(0).map(|v| v as u32),
                )
                .optional()?;
            let Some(attempts) = attempts else {
                return Ok(None);
            };
            let attempts = attempts + 1;
            if attempts >= MAX_ATTEMPTS {
                c.execute(
                    "UPDATE outbox SET state = 'failed', attempts = ?2, last_error = ?3
                     WHERE task_id = ?1",
                    params![task_id, attempts, error],
                )?;
                return Ok(None);
            }
            let next = now_ms + backoff_ms(attempts) as i64;
            c.execute(
                "UPDATE outbox SET attempts = ?2, next_retry_at = ?3, last_error = ?4
                 WHERE task_id = ?1",
                params![task_id, attempts, next, error],
            )?;
            Ok(Some(next))
        }

        /// 直接判死（非重试错误：403、格式错误…）。重试只会浪费用户的时间。
        pub fn mark_failed(&self, task_id: &str, error: &str) -> anyhow::Result<()> {
            self.c().execute(
                "UPDATE outbox SET state = 'failed', last_error = ?2 WHERE task_id = ?1",
                params![task_id, error],
            )?;
            Ok(())
        }

        /// 用户点"重试"：清零计数、立刻可发。
        pub fn requeue(&self, task_id: &str, now_ms: i64) -> anyhow::Result<()> {
            self.c().execute(
                "UPDATE outbox SET state = 'pending', attempts = 0, next_retry_at = ?2
                 WHERE task_id = ?1",
                params![task_id, now_ms],
            )?;
            Ok(())
        }

        /// 彻底删掉一条（用户点"删除"放弃它）。返回是否真的删到了行。
        pub fn remove(&self, task_id: &str) -> anyhow::Result<bool> {
            Ok(self
                .c()
                .execute("DELETE FROM outbox WHERE task_id = ?1", params![task_id])?
                > 0)
        }

        /// 当前 pending 任务数。
        pub fn pending_count(&self) -> anyhow::Result<u32> {
            Ok(self.c().query_row(
                "SELECT COUNT(*) FROM outbox WHERE state = 'pending'",
                [],
                |r| r.get::<_, i64>(0),
            )? as u32)
        }

        /// 失败的任务（UI 显示"发送失败，点击重试"）。
        pub fn failed(&self, limit: u32) -> anyhow::Result<Vec<OutboxTask>> {
            let c = self.c();
            let mut stmt = c.prepare(
                "SELECT task_id, conv_id, kind, payload, attempts, next_retry_at, last_error
                 FROM outbox WHERE state = 'failed'
                 ORDER BY created_at DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map(params![limit], row_to_task)?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        }

        /// 清掉已送达的老行（按 `created_at`，送达即可删，不必留证据）。
        pub fn purge_sent(&self, created_before_ms: i64) -> anyhow::Result<usize> {
            Ok(self.c().execute(
                "DELETE FROM outbox WHERE state = 'sent' AND created_at <= ?1",
                params![created_before_ms],
            )?)
        }

        /// 清空整个 outbox（退出登录时调用）。
        ///
        /// 与逐条 `remove` + `purge_sent` 不同：后者受 `due`/`failed` 的 LIMIT
        /// 上限约束，超过 200 条的 pending/failed 任务会漏删并泄漏给下一个登录账号。
        /// 登出必须把上一个账号的全部待发/失败/已送行一次性删净。
        pub fn clear_all(&self) -> anyhow::Result<usize> {
            Ok(self.c().execute("DELETE FROM outbox", [])?)
        }

        /// 跑一轮：取到点的任务，逐条交给 `sender`。
        ///
        /// **遇到可重试的失败就停**，不再继续往下发。理由：这种失败通常意味着
        /// 连接已经不可用（`send` 报错、超时），继续发只会让每条都失败一遍、
        /// 各自 +1 次尝试——这就是 Mars `anti_avalanche` 要挡的东西，只是它按频率
        /// 算，我们按"同一轮内不重复撞墙"算。
        pub fn flush_with<F>(
            &self,
            now_ms: i64,
            limit: u32,
            mut sender: F,
        ) -> anyhow::Result<FlushReport>
        where
            F: FnMut(&OutboxTask) -> Result<(), SendFailure>,
        {
            let mut report = FlushReport::default();
            for task in self.due(now_ms, limit)? {
                if !self.deliver_one(&task, &mut sender, now_ms, &mut report)? {
                    break;
                }
            }
            Ok(report)
        }

        /// 带本地防雪崩漏斗的一轮 flush：每条任务发送前先过 [`Avalanche`]。
        ///
        /// 与 [`Outbox::flush_with`] 的区别：限流检查在队列侧、调用 `sender` 之前
        /// 完成。被 [`Verdict::Deny`] 挡下的任务计入 [`FlushReport::throttled`]，
        /// **不调用 sender、不累计 attempts**，并立即结束本轮（与 sender 返回
        /// [`SendFailure::throttled`] 时的处理一致）；放行的任务走与
        /// [`Outbox::flush_with`] 完全相同的成功/重试/判死记账。
        pub fn flush_with_limiter<F>(
            &self,
            now_ms: i64,
            limit: u32,
            limiter: &Avalanche,
            mut sender: F,
        ) -> anyhow::Result<FlushReport>
        where
            F: FnMut(&OutboxTask) -> Result<(), SendFailure>,
        {
            let mut report = FlushReport::default();
            for task in self.due(now_ms, limit)? {
                let bytes = task.payload.to_string().len();
                if matches!(
                    limiter.check(&task.conv_id, bytes, now_ms),
                    Verdict::Deny { .. }
                ) {
                    report.throttled += 1;
                    // 不记账、不调用 sender、停止本轮；下一轮泵再试。
                    break;
                }
                if !self.deliver_one(&task, &mut sender, now_ms, &mut report)? {
                    break;
                }
            }
            Ok(report)
        }

        /// 发一条并记账；返回 `false` 表示这一轮该停（限流或连接层失败）。
        fn deliver_one<F>(
            &self,
            task: &OutboxTask,
            sender: &mut F,
            now_ms: i64,
            report: &mut FlushReport,
        ) -> anyhow::Result<bool>
        where
            F: FnMut(&OutboxTask) -> Result<(), SendFailure>,
        {
            match sender(task) {
                Ok(()) => {
                    self.mark_sent(&task.task_id)?;
                    report.sent += 1;
                    Ok(true)
                }
                // 本地限流：不记账、这一轮结束。连"失败"都不算——否则用户会看到
                // "发送失败"，而实际只是等一下就好。
                Err(fail) if fail.throttled => {
                    report.throttled += 1;
                    Ok(false)
                }
                Err(fail) if fail.retryable => {
                    // 连接层大概率已经坏了：剩下的任务这一轮不再试
                    let next = self.record_failure(&task.task_id, &fail.message, now_ms)?;
                    if next.is_some() {
                        report.retrying += 1;
                    } else {
                        report.failed += 1;
                    }
                    Ok(false)
                }
                Err(fail) => {
                    self.mark_failed(&task.task_id, &fail.message)?;
                    report.failed += 1;
                    Ok(true)
                }
            }
        }
    }

    fn row_to_task(r: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxTask> {
        let payload: String = r.get(3)?;
        Ok(OutboxTask {
            task_id: r.get(0)?,
            conv_id: r.get(1)?,
            kind: r.get(2)?,
            // 坏 JSON 不该让整个队列卡死：退化成字符串，发送时会失败并被判死
            payload: serde_json::from_str(&payload).unwrap_or(serde_json::Value::String(payload)),
            attempts: r.get::<_, i64>(4)? as u32,
            next_retry_at: r.get(5)?,
            last_error: r.get(6)?,
        })
    }

    /// 队列内部时间戳：sqlite 实现只在原生侧编译，直接用系统时钟；
    /// 不依赖 wxlike-core，避免循环依赖与重依赖。
    fn now_ms() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use serde_json::json;

        fn now() -> i64 {
            now_ms()
        }

        #[test]
        fn enqueue_is_due_immediately() {
            let ob = Outbox::open(None).unwrap();
            let id = ob.enqueue("d-a~b", "text", &json!({"text": "hi"})).unwrap();
            assert_eq!(ob.pending_count().unwrap(), 1);

            let due = ob.due(now(), 10).unwrap();
            assert_eq!(due.len(), 1);
            assert_eq!(due[0].task_id, id);
            assert_eq!(due[0].payload["text"], "hi");
            assert_eq!(due[0].attempts, 0);
        }

        #[test]
        fn backoff_doubles_then_caps() {
            assert_eq!(backoff_ms(1), 1_000);
            assert_eq!(backoff_ms(2), 2_000);
            assert_eq!(backoff_ms(3), 4_000);
            assert_eq!(backoff_ms(4), 8_000);
            assert_eq!(backoff_ms(5), 16_000);
            assert_eq!(backoff_ms(6), 30_000, "16s 之后到上限 30s");
            assert_eq!(backoff_ms(99), 30_000, "再多次也不溢出");
        }

        #[test]
        fn failure_backs_off_then_gives_up_after_max_attempts() {
            let ob = Outbox::open(None).unwrap();
            let t0 = now();
            let id = ob.enqueue("c", "text", &json!({})).unwrap();

            let mut clock = t0;
            for attempt in 1..MAX_ATTEMPTS {
                let next = ob
                    .record_failure(&id, "boom", clock)
                    .unwrap()
                    .expect("还没到上限，应当安排重试");
                assert_eq!(next, clock + backoff_ms(attempt) as i64);
                clock = next;
                // 未到点不发
                assert!(ob.due(clock - 1, 10).unwrap().is_empty());
                assert_eq!(ob.due(clock, 10).unwrap().len(), 1);
            }

            // 第 MAX_ATTEMPTS 次失败 → 判死
            let next = ob.record_failure(&id, "boom", clock).unwrap();
            assert!(next.is_none(), "次数用尽后不该再安排重试");
            assert!(ob.due(clock + 1_000_000, 10).unwrap().is_empty());
            assert_eq!(ob.pending_count().unwrap(), 0);
            let failed = ob.failed(10).unwrap();
            assert_eq!(failed.len(), 1);
            assert_eq!(failed[0].attempts, MAX_ATTEMPTS);
            assert_eq!(failed[0].last_error.as_deref(), Some("boom"));
        }

        #[test]
        fn requeue_resets_attempts_for_a_user_initiated_retry() {
            let ob = Outbox::open(None).unwrap();
            let id = ob.enqueue("c", "text", &json!({})).unwrap();
            ob.mark_failed(&id, "403 not a member").unwrap();
            assert!(ob.due(now(), 10).unwrap().is_empty());

            ob.requeue(&id, now()).unwrap();
            let due = ob.due(now(), 10).unwrap();
            assert_eq!(due.len(), 1);
            assert_eq!(due[0].attempts, 0, "用户重试要重新给满次数");
        }

        #[test]
        fn flush_marks_sent_and_stops_at_the_first_retryable_failure() {
            let ob = Outbox::open(None).unwrap();
            ob.enqueue("c", "text", &json!({"n": 1})).unwrap();
            ob.enqueue("c", "text", &json!({"n": 2})).unwrap();
            ob.enqueue("c", "text", &json!({"n": 3})).unwrap();

            let mut seen = 0;
            let report = ob
                .flush_with(now(), 10, |task| {
                    seen += 1;
                    if task.payload["n"] == 2 {
                        Err(SendFailure::retryable("connection reset"))
                    } else {
                        Ok(())
                    }
                })
                .unwrap();

            assert_eq!(report.sent, 1);
            assert_eq!(report.retrying, 1);
            assert_eq!(report.failed, 0);
            // 第 3 条这一轮**没被尝试**：连接坏了，接着撞墙只会把每条都 +1
            assert_eq!(seen, 2, "遇到可重试失败必须停下，而不是硬跑完");
            assert_eq!(ob.pending_count().unwrap(), 2);
        }

        #[test]
        fn permanent_failure_does_not_waste_four_retries() {
            let ob = Outbox::open(None).unwrap();
            ob.enqueue("c", "text", &json!({})).unwrap();

            let report = ob
                .flush_with(now(), 10, |_| {
                    Err(SendFailure::permanent("403 not a member"))
                })
                .unwrap();
            assert_eq!(report.failed, 1);
            assert_eq!(report.retrying, 0);
            // 一次就判死：403 重试 5 次也不会变成 200
            assert!(ob.due(now() + 10_000, 10).unwrap().is_empty());
        }

        #[test]
        fn same_task_id_is_enqueued_once() {
            let ob = Outbox::open(None).unwrap();
            let t = now();
            ob.enqueue_with_id("fixed", "c", "text", &json!({"v": 1}), t)
                .unwrap();
            // 重放（比如进程重启后把本地日志里的未确认消息重新入队）
            ob.enqueue_with_id("fixed", "c", "text", &json!({"v": 2}), t)
                .unwrap();
            let due = ob.due(t, 10).unwrap();
            assert_eq!(due.len(), 1, "同 task_id 不该出现两行");
            assert_eq!(due[0].payload["v"], 1, "先入队的为准，不被覆盖");
        }

        /// 被本地漏斗挡下**不能**算一次失败：否则等 1 秒就能发出去的消息，
        /// 会先被记 5 次失败直接进 failed 状态。
        #[test]
        fn a_throttled_send_does_not_burn_an_attempt() {
            let ob = Outbox::open(None).unwrap();
            let id = ob.enqueue("c", "text", &json!({})).unwrap();

            for _ in 0..3 {
                let report = ob
                    .flush_with(now(), 10, |_| Err(SendFailure::throttled("本地限流")))
                    .unwrap();
                assert_eq!(report.throttled, 1);
                assert_eq!(report.failed, 0);
                assert_eq!(report.retrying, 0);
            }

            // 仍是 0 次尝试、仍然 pending、仍然到点可发
            let due = ob.due(now() + 1, 10).unwrap();
            assert_eq!(due.len(), 1);
            assert_eq!(due[0].task_id, id);
            assert_eq!(due[0].attempts, 0, "限流不该累加 attempts");
        }

        /// 进程重启续跑：文件库关掉再打开，pending 还在。
        #[test]
        fn pending_tasks_survive_a_restart() {
            let path =
                std::env::temp_dir().join(format!("wxlike-outbox-{}.db", std::process::id()));
            let _ = std::fs::remove_file(&path);
            let p = path.to_string_lossy().to_string();

            let id = {
                let ob = Outbox::open(Some(&p)).unwrap();
                ob.enqueue("d-a~b", "text", &json!({"text": "在地铁里发的"}))
                    .unwrap()
            };

            // 模拟进程被杀：连接随 drop 关闭，重新打开
            let ob = Outbox::open(Some(&p)).unwrap();
            let due = ob.due(now() + 1_000, 10).unwrap();
            assert_eq!(due.len(), 1, "重启后未发送的消息必须还在");
            assert_eq!(due[0].task_id, id);
            assert_eq!(due[0].payload["text"], "在地铁里发的");

            let _ = std::fs::remove_file(&path);
        }

        /// `flush_with_limiter`：漏斗 Deny 时不调用 sender、不累计 attempts、
        /// 本轮立即停止；放行时走正常发送记账。
        #[test]
        fn flush_with_limiter_denies_without_burning_attempts() {
            let ob = Outbox::open(None).unwrap();
            ob.enqueue_with_id("t1", "c", "text", &json!({"n": 1}), 1_000)
                .unwrap();
            ob.enqueue_with_id("t2", "c", "text", &json!({"n": 2}), 1_000)
                .unwrap();
            // 桶容量 1 字节：任何真实 payload 都超桶，第一次检查即 Deny。
            let limiter = Avalanche::new(crate::avalanche::AvalancheConfig {
                freq_window_ms: 60_000,
                freq_max: 100,
                flow_rate_bps: 1,
                flow_burst_bytes: 1,
            });

            let mut sent = 0;
            let report = ob
                .flush_with_limiter(1_000, 10, &limiter, |_| {
                    sent += 1;
                    Ok(())
                })
                .unwrap();
            assert_eq!(report.throttled, 1);
            assert_eq!(report.sent, 0);
            assert_eq!(sent, 0, "Deny 时不得调用 sender");

            let due = ob.due(1_000, 10).unwrap();
            assert_eq!(due.len(), 2, "两条任务都应保持 pending");
            assert!(due.iter().all(|t| t.attempts == 0), "限流不累计 attempts");
        }

        #[test]
        fn flush_with_limiter_allows_and_marks_sent() {
            let ob = Outbox::open(None).unwrap();
            ob.enqueue_with_id("t1", "c", "text", &json!({"n": 1}), 1_000)
                .unwrap();
            let limiter = Avalanche::new(crate::avalanche::AvalancheConfig::messages());

            let report = ob
                .flush_with_limiter(1_000, 10, &limiter, |_| Ok(()))
                .unwrap();
            assert_eq!(report.sent, 1);
            assert_eq!(report.throttled, 0);
            assert_eq!(ob.pending_count().unwrap(), 0);
        }
    }
}

#[cfg(feature = "sqlite")]
pub use sqlite_outbox::Outbox;
