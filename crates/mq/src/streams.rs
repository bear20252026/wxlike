//! Redis Streams backend (feature `redis`): at-least-once cross-node delivery.
//!
//! Replaces the BRPOP list backend. Entries live in a stream, hubs read them as
//! members of one consumer group (`wxlike`) with a per-process consumer name,
//! and each entry is removed from the pending set only after local delivery
//! succeeded. A hub that dies mid-delivery leaves the entry pending; the patrol
//! task reclaims it after the idle window, so nothing is lost.

use std::sync::atomic::{AtomicU64, Ordering};

use async_trait::async_trait;

use crate::{ClaimedEntries, MessageQueue, ReliableQueue};

/// Consumer group shared by every hub process.
pub const GROUP: &str = "wxlike";
/// Contract floor: reclaim entries idle for at least this long.
pub const DEFAULT_CLAIM_IDLE_MS: u64 = 60_000;
/// Retention target: once the stream grows past this many entries, a
/// pending-aware sweep may trim already-acked prefixes. It is deliberately
/// **not** a hard `XADD MAXLEN` cap: that command can delete entries that are
/// still pending and would silently lose messages (H-29).
pub const DEFAULT_MAX_LEN: u64 = 100_000;
/// Run the pending-aware trim sweep after this many acks or publishes.
/// One sweep costs a few extra round trips, so it is amortised.
pub const DEFAULT_SWEEP_EVERY: u64 = 256;

/// 所有 hub 队列**合计**的 backlog 上限（H-35）。
///
/// 每队列 `DEFAULT_MAX_LEN` 只在**本队列**超过阈值时触发裁剪，队列数随 hub
/// 数增长时总 backlog 仍然无界。这个上限是全局的：额度耗尽时 `XADD` 直接被
/// 拒绝，背压回到发送方的重试循环，而不是把旧帧裁掉。
pub const DEFAULT_MAX_BACKLOG: u64 = 200_000;
/// Redis key：全局已占用额度（整数）。
const BACKLOG_KEY: &str = "wxlike:mq:backlog";
/// Redis key：当前登记过的 stream key 集合，用于把额度校准到真实长度。
const BACKLOG_INDEX: &str = "wxlike:mq:backlog:streams";

/// 全局 backlog 额度账本。
///
/// 两个实现：生产用 [`RedisBacklog`]（跨进程共享一个 Redis 计数器），测试
/// 用 [`MemoryBacklog`]（进程内原子量），这样预算语义不需要一台真 Redis 也
/// 能被钉住。
#[async_trait]
pub trait BacklogBudget: Send + Sync + 'static {
    /// 为一条即将写入的 entry 占额度。`Err` = 预算已满，调用方**不能**写。
    async fn reserve(&self, stream: &str) -> anyhow::Result<()>;

    /// 归还 `slots` 条额度（ack / 裁剪 / 写失败回滚）。
    async fn release(&self, slots: u64);

    /// 当前已占用额度（指标与测试）。
    async fn total(&self) -> u64;

    /// 额度是否已接近上限。接近时保留策略要更积极：已 ack 但还留在 stream
    /// 里的行占的是真实空间，不裁就只能靠拒绝发布来背压，等于把可回收的空间
    /// 白白攥着。
    fn pressured(&self) -> bool {
        false
    }
}

impl std::fmt::Debug for dyn BacklogBudget {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BacklogBudget")
    }
}

fn backlog_error(max: u64) -> anyhow::Error {
    anyhow::anyhow!("mq backlog budget exceeded: global limit {max} entries")
}

/// 进程内账本：单机测试与单进程部署用，语义与 Redis 版一致。
pub struct MemoryBacklog {
    max: u64,
    used: AtomicU64,
}

impl MemoryBacklog {
    pub fn new(max: u64) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            max,
            used: AtomicU64::new(0),
        })
    }

    pub fn max(&self) -> u64 {
        self.max
    }
}

#[async_trait]
impl BacklogBudget for MemoryBacklog {
    async fn reserve(&self, _stream: &str) -> anyhow::Result<()> {
        // CAS 循环：检查和加一必须在同一步，否则两个并发 publish 可以一起越界。
        let mut current = self.used.load(Ordering::Acquire);
        loop {
            if current >= self.max {
                return Err(backlog_error(self.max));
            }
            match self.used.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Ok(()),
                Err(actual) => current = actual,
            }
        }
    }

    async fn release(&self, slots: u64) {
        if slots == 0 {
            return;
        }
        let mut current = self.used.load(Ordering::Acquire);
        loop {
            let next = current.saturating_sub(slots);
            match self.used.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return,
                Err(actual) => current = actual,
            }
        }
    }

    async fn total(&self) -> u64 {
        self.used.load(Ordering::Acquire)
    }

    /// 用掉四分之三就算吃紧：再拒绝几次就该腾空间了。
    fn pressured(&self) -> bool {
        self.used.load(Ordering::Acquire) * 4 >= self.max * 3
    }
}

/// Redis 账本：`INCR` 占额，`DECR` 归还，所有 hub 共享一个计数器。
///
/// 崩溃可能在“占额之后、写入之前”留下一条虚账。拒绝路径会按真实 `XLEN`
/// 之和重算一次再决定：账本偏大时自愈，真实 backlog 确实满时才背压。这样
/// 不必为校准专门跑定时任务，也不会把误差当成永久拒绝。
pub struct RedisBacklog {
    client: redis::Client,
    max: u64,
    /// `pressured()` 不能 await，这里缓存最近一次观察到的占用值。
    last_seen: AtomicU64,
}

impl RedisBacklog {
    pub fn new(client: redis::Client, max: u64) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            client,
            max: max.max(1),
            last_seen: AtomicU64::new(0),
        })
    }

    async fn conn(&self) -> anyhow::Result<redis::aio::MultiplexedConnection> {
        Ok(self.client.get_multiplexed_tokio_connection().await?)
    }

    /// 真实 backlog：所有登记过的 stream 的 `XLEN` 之和，顺手清掉空队列。
    async fn exact_total(&self) -> anyhow::Result<u64> {
        let mut c = self.conn().await?;
        let keys: Vec<String> = redis::cmd("SMEMBERS")
            .arg(BACKLOG_INDEX)
            .query_async(&mut c)
            .await?;
        if keys.is_empty() {
            return Ok(0);
        }
        let mut pipe = redis::pipe();
        for key in &keys {
            pipe.cmd("XLEN").arg(key);
        }
        let lens: Vec<i64> = pipe.query_async(&mut c).await?;
        let mut total = 0u64;
        let mut empties: Vec<&String> = Vec::new();
        for (key, len) in keys.iter().zip(lens.iter()) {
            if *len <= 0 {
                empties.push(key);
            } else {
                total += *len as u64;
            }
        }
        if !empties.is_empty() {
            let mut pipe = redis::pipe();
            for key in empties {
                pipe.cmd("SREM").arg(BACKLOG_INDEX).arg(key).ignore();
            }
            let _: () = pipe.query_async(&mut c).await?;
        }
        Ok(total)
    }

    async fn set_total(&self, value: u64) -> anyhow::Result<()> {
        let mut c = self.conn().await?;
        let _: () = redis::cmd("SET")
            .arg(BACKLOG_KEY)
            .arg(value as i64)
            .query_async(&mut c)
            .await?;
        Ok(())
    }
}

#[async_trait]
impl BacklogBudget for RedisBacklog {
    async fn reserve(&self, stream: &str) -> anyhow::Result<()> {
        let mut c = self.conn().await?;
        // 登记 + 占额在同一次往返里；登记是幂等的，重复发布没有额外成本。
        let (n,): (i64,) = redis::pipe()
            .cmd("SADD")
            .arg(BACKLOG_INDEX)
            .arg(stream)
            .ignore()
            .cmd("INCR")
            .arg(BACKLOG_KEY)
            .query_async(&mut c)
            .await?;
        drop(c);
        if n > 0 {
            self.last_seen.store(n as u64, Ordering::Release);
        }
        if n >= 0 && (n as u64) <= self.max {
            return Ok(());
        }
        // 超预算：先按真实长度校准，避免崩溃留下的虚账把发送方永久卡死。
        let exact = self.exact_total().await?;
        if exact < self.max {
            // 校准值 + 本次这条（尚未写入）仍然在额度内：保留这次占额。
            self.set_total(exact + 1).await?;
            self.last_seen.store(exact + 1, Ordering::Release);
            return Ok(());
        }
        self.last_seen.store(exact, Ordering::Release);
        self.release(1).await;
        Err(backlog_error(self.max))
    }

    async fn release(&self, slots: u64) {
        if slots == 0 {
            return;
        }
        match self.conn().await {
            Ok(mut c) => {
                let reply: redis::RedisResult<i64> = redis::cmd("DECRBY")
                    .arg(BACKLOG_KEY)
                    .arg(slots as i64)
                    .query_async(&mut c)
                    .await;
                if let Ok(n) = reply {
                    self.last_seen.store(n.max(0) as u64, Ordering::Release);
                }
            }
            // 归还失败只会让账本偏大；下一次拒绝路径会按真实长度校准。
            Err(err) => eprintln!("[mq] backlog release failed: {err}"),
        }
    }

    async fn total(&self) -> u64 {
        let run = async {
            let mut c = self.conn().await?;
            let n: Option<i64> = redis::cmd("GET")
                .arg(BACKLOG_KEY)
                .query_async(&mut c)
                .await?;
            Ok::<u64, anyhow::Error>(n.unwrap_or(0).max(0) as u64)
        };
        let total = run.await.unwrap_or(0);
        self.last_seen.store(total, Ordering::Release);
        total
    }

    fn pressured(&self) -> bool {
        self.last_seen.load(Ordering::Acquire) * 4 >= self.max * 3
    }
}

/// The id the stream should be trimmed **at** (exclusive: everything older goes).
///
/// - pending entries exist -> the oldest pending id. Everything older is
///   already acked, so trimming it is safe. **Never** use
///   "last delivered id" here: that would cut the in-flight entries a crashed
///   hub still needs to reclaim.
/// - no pending -> last delivered id: everything read has been acked.
/// - neither (empty stream) -> `"0"`: trim nothing.
fn trim_boundary(oldest_pending: Option<&str>, last_delivered: &str) -> String {
    if let Some(id) = oldest_pending {
        return id.to_string();
    }
    if last_delivered.is_empty() || last_delivered == "0" {
        return "0".to_string();
    }
    last_delivered.to_string()
}

static CONSUMER_SEQ: AtomicU64 = AtomicU64::new(0);

/// Streams are keyed separately from the legacy list backend so both can point
/// at one Redis during a migration without a WRONGTYPE collision.
fn stream_key(queue: &str) -> String {
    format!("{queue}:stream")
}

pub struct RedisStreamsMq {
    client: redis::Client,
    group: String,
    consumer: String,
    block_ms: u64,
    claim_idle_ms: u64,
    max_len: u64,
    sweep_every: u64,
    /// 全局 backlog 额度（H-35）：所有 hub 队列合计。
    backlog: std::sync::Arc<dyn BacklogBudget>,
    acks: std::sync::atomic::AtomicU64,
    publishes: std::sync::atomic::AtomicU64,
}

impl RedisStreamsMq {
    /// `consumer` identifies this process; pass a stable per-node name (hub id
    /// + pid), or let it be generated.
    pub fn connect(url: &str, consumer: Option<&str>) -> anyhow::Result<Self> {
        let generated = format!(
            "pid-{}-{}",
            std::process::id(),
            CONSUMER_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let client = redis::Client::open(url)?;
        Ok(Self {
            backlog: RedisBacklog::new(client.clone(), DEFAULT_MAX_BACKLOG),
            client,
            group: GROUP.to_string(),
            consumer: consumer.unwrap_or(&generated).to_string(),
            block_ms: 5_000,
            claim_idle_ms: DEFAULT_CLAIM_IDLE_MS,
            max_len: DEFAULT_MAX_LEN,
            sweep_every: DEFAULT_SWEEP_EVERY,
            acks: std::sync::atomic::AtomicU64::new(0),
            publishes: std::sync::atomic::AtomicU64::new(0),
        })
    }

    pub fn with_timeouts(mut self, block_ms: u64, claim_idle_ms: u64) -> Self {
        self.block_ms = block_ms;
        self.claim_idle_ms = claim_idle_ms;
        self
    }

    /// Retention: trigger a pending-aware trim sweep every `sweep_every`
    /// acks/publishes once the stream exceeds `max_len`; pending entries are
    /// never trimmed.
    pub fn with_retention(mut self, max_len: u64, sweep_every: u64) -> Self {
        self.max_len = max_len.max(1);
        self.sweep_every = sweep_every.max(1);
        self
    }

    /// 全局 backlog 上限（所有 hub 队列合计）。超限时 `publish` 直接拒绝，
    /// 不裁任何已有条目。
    pub fn with_backlog_budget(mut self, max: u64) -> Self {
        self.backlog = RedisBacklog::new(self.client.clone(), max);
        self
    }

    /// 换掉额度账本（测试注入进程内实现，生产保持 Redis）。
    pub fn with_backlog(mut self, backlog: std::sync::Arc<dyn BacklogBudget>) -> Self {
        self.backlog = backlog;
        self
    }

    /// 当前已占用的全局额度。
    pub async fn backlog_total(&self) -> u64 {
        self.backlog.total().await
    }

    pub fn consumer(&self) -> &str {
        &self.consumer
    }

    pub fn stream_key(queue: &str) -> String {
        stream_key(queue)
    }

    async fn conn(&self) -> anyhow::Result<redis::aio::MultiplexedConnection> {
        Ok(self.client.get_multiplexed_tokio_connection().await?)
    }

    /// Consumer groups must exist before the first read; idempotent.
    ///
    /// The group starts at `0`, not at the tail: with `$`, an entry published
    /// before the first hub created the group would never be delivered to it —
    /// silent message loss. Starting at `0` means the very first group creation
    /// replays whatever is already in the stream instead, which is the failure
    /// mode at-least-once can tolerate (and dedup by `msg_id` absorbs it).
    /// After creation, `">"` delivers only undelivered entries as usual.
    async fn ensure_group(&self, queue: &str) -> anyhow::Result<()> {
        let key = stream_key(queue);
        let mut c = self.conn().await?;
        let result: redis::RedisResult<redis::Value> = redis::cmd("XGROUP")
            .arg("CREATE")
            .arg(&key)
            .arg(&self.group)
            .arg("0")
            .arg("MKSTREAM")
            .query_async(&mut c)
            .await;
        // every hub calls this on its read loop, so "group already exists" is
        // the normal case, not a failure
        match result {
            Ok(_) => Ok(()),
            Err(err) if err.to_string().contains("BUSYGROUP") => Ok(()),
            Err(err) => Err(err.into()),
        }
    }
}

#[async_trait]
impl MessageQueue for RedisStreamsMq {
    async fn publish(&self, queue: &str, payload: Vec<u8>) -> anyhow::Result<()> {
        let key = stream_key(queue);
        // H-35：先占全局额度，再碰 Redis 的数据面。额度满了就地背压，绝不
        // 通过裁剪已有条目来“腾地方”——裁掉的可能是别的 hub 还没取走的帧。
        self.backlog.reserve(&key).await?;
        let added = async {
            let mut c = self.conn().await?;
            // H-29: no `MAXLEN` here. Redis trims by entry age, not ack state, so
            // a hard cap can delete a crashed consumer's still-pending entry before
            // XAUTOCLAIM sees it. The pending-aware sweep below is the only trim
            // path and never cuts into pending.
            let _: String = redis::cmd("XADD")
                .arg(&key)
                .arg("*")
                .arg("p")
                .arg(payload.as_slice())
                .query_async(&mut c)
                .await?;
            Ok::<(), anyhow::Error>(())
        }
        .await;
        if let Err(err) = added {
            // 没写进去就把额度还回去，否则一次 Redis 抖动会永久吃掉一格预算。
            self.backlog.release(1).await;
            return Err(err);
        }
        let n = self.publishes.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_multiple_of(self.sweep_every) {
            if let Err(err) = self.sweep(queue).await {
                eprintln!("[mq] stream trim sweep failed for {queue}: {err:#}");
            }
        }
        Ok(())
    }

    /// Reads one entry and leaves it pending; prefer [`ReliableQueue`] so the
    /// caller can ack. Without an ack the entry will be reclaimed later and
    /// delivered a second time — at-least-once, which is the point.
    async fn consume(&self, queue: &str) -> anyhow::Result<Vec<u8>> {
        let (_, payload) = self.consume_entry(queue).await?;
        Ok(payload)
    }
}

#[async_trait]
impl ReliableQueue for RedisStreamsMq {
    async fn consume_entry(&self, queue: &str) -> anyhow::Result<(String, Vec<u8>)> {
        self.ensure_group(queue).await?;
        let key = stream_key(queue);
        let mut c = self.conn().await?;
        loop {
            let reply: redis::Value = redis::cmd("XREADGROUP")
                .arg("GROUP")
                .arg(&self.group)
                .arg(&self.consumer)
                .arg("COUNT")
                .arg(1)
                .arg("BLOCK")
                .arg(self.block_ms)
                .arg("STREAMS")
                .arg(&key)
                .arg(">")
                .query_async(&mut c)
                .await?;
            if let Some(entry) = first_entry(&reply) {
                return Ok(entry);
            }
            // BLOCK timed out: keep long-polling, same contract as BRPOP
        }
    }

    async fn ack(&self, queue: &str, id: &str) -> anyhow::Result<()> {
        let key = stream_key(queue);
        let mut c = self.conn().await?;
        // 只 ack 不归还额度：`XACK` 把条目从 pending 集合摘掉，但**行还在
        // stream 里**，真正释放空间的是 `XTRIM`（见 `sweep`）。按“物理行”
        // 记账，额度才和 Redis 实际占用一致。
        let _: i64 = redis::cmd("XACK")
            .arg(&key)
            .arg(&self.group)
            .arg(id)
            .query_async(&mut c)
            .await?;
        drop(c);
        // Every `sweep_every` acks, do the precise trim (issue #20).
        // Failing is fine: no trim is safer than an unsafe trim, and the next
        // sweep catches up.
        let n = self.acks.fetch_add(1, Ordering::Relaxed) + 1;
        if n.is_multiple_of(self.sweep_every) {
            if let Err(err) = self.sweep(queue).await {
                eprintln!("[mq] stream trim sweep failed for {queue}: {err:#}");
            }
        }
        Ok(())
    }

    async fn claim_stale(&self, queue: &str, min_idle_ms: u64) -> anyhow::Result<ClaimedEntries> {
        self.ensure_group(queue).await?;
        let key = stream_key(queue);
        let mut c = self.conn().await?;
        // XAUTOCLAIM answers [next-cursor, [[id, [field, value], ...], ...] ].
        let reply: redis::Value = redis::cmd("XAUTOCLAIM")
            .arg(&key)
            .arg(&self.group)
            .arg(&self.consumer)
            .arg(min_idle_ms)
            .arg("0-0")
            .arg("COUNT")
            .arg(100)
            .query_async(&mut c)
            .await?;
        Ok(entries_of_claim(&reply))
    }

    async fn pending_count(&self, queue: &str) -> anyhow::Result<u64> {
        self.ensure_group(queue).await?;
        let key = stream_key(queue);
        let mut c = self.conn().await?;
        // XPENDING <key> <group> -> [pending, min-id, max-id, consumers]
        let reply: redis::Value = redis::cmd("XPENDING")
            .arg(&key)
            .arg(&self.group)
            .query_async(&mut c)
            .await?;
        Ok(match reply {
            redis::Value::Array(items) => match items.first() {
                Some(redis::Value::Int(n)) => *n as u64,
                // RESP2 can hand the count back as a bulk string
                Some(redis::Value::BulkString(bytes)) => String::from_utf8_lossy(bytes)
                    .trim()
                    .parse::<u64>()
                    .unwrap_or(0),
                _ => 0,
            },
            _ => 0,
        })
    }
}

/// Default idle window from the contract (>= 60s).
impl RedisStreamsMq {
    pub fn claim_idle_ms(&self) -> u64 {
        self.claim_idle_ms
    }

    /// Trim the part that is acked **and** has no pending entry in front of it.
    ///
    /// The boundary comes from [`trim_boundary`]: it never cuts into pending,
    /// which is exactly what lets a crashed hub's entries be reclaimed later.
    async fn sweep(&self, queue: &str) -> anyhow::Result<()> {
        let key = stream_key(queue);
        let mut c = self.conn().await?;
        // Oldest pending entry (IDLE 0 - + 1): one is enough to place the line.
        let pending: redis::Value = redis::cmd("XPENDING")
            .arg(&key)
            .arg(&self.group)
            .arg("IDLE")
            .arg(0)
            .arg("-")
            .arg("+")
            .arg(1)
            .query_async(&mut c)
            .await?;
        let oldest = pending_first_id(&pending);
        let last_delivered = if oldest.is_some() {
            String::new()
        } else {
            self.last_delivered_id(&mut c, &key).await?
        };
        let boundary = trim_boundary(oldest.as_deref(), &last_delivered);
        if boundary == "0" {
            return Ok(());
        }
        // `max_len` is a sweep threshold, not a hard cap: below it there is
        // nothing worth the extra round trip, above it trim only the safe
        // prefix (never pending, never undelivered).
        //
        // 额度吃紧时**不再是"低于阈值就不裁"**：已 ack 但还留在 stream 里的行
        // 占的是真实空间，不裁就只能靠拒绝发布来背压，把可回收的空间攥死。
        let len: u64 = redis::cmd("XLEN").arg(&key).query_async(&mut c).await?;
        if len <= self.max_len && !self.backlog.pressured() {
            return Ok(());
        }
        let deleted: i64 = {
            // 平时用 `~`（按节点近似裁剪，代价低）；额度吃紧时改成 `=` 精确
            // 裁剪——近似裁剪经常一条都不删，账本上的空间就永远收不回来，
            // 只能靠拒绝发布背压。边界本身已经保证不碰 pending / 未投递，
            // 所以精确删这段前缀是安全的。
            let mode = if self.backlog.pressured() { "=" } else { "~" };
            redis::cmd("XTRIM")
                .arg(&key)
                .arg("MINID")
                .arg(mode)
                .arg(&boundary)
                .query_async(&mut c)
                .await?
        };
        drop(c);
        // 只有真的删掉了行才归还额度；`~` 近似裁剪可以一行都没删。
        if deleted > 0 {
            self.backlog.release(deleted as u64).await;
        }
        Ok(())
    }

    /// Stream length (issue #20: tests and ops need to see retention working).
    pub async fn stream_len(&self, queue: &str) -> anyhow::Result<u64> {
        let key = stream_key(queue);
        let mut c = self.conn().await?;
        Ok(redis::cmd("XLEN").arg(&key).query_async(&mut c).await?)
    }

    /// `last-delivered-id` of this group from `XINFO GROUPS` (empty when the
    /// group does not exist).
    async fn last_delivered_id(
        &self,
        c: &mut redis::aio::MultiplexedConnection,
        key: &str,
    ) -> anyhow::Result<String> {
        let groups: redis::Value = redis::cmd("XINFO")
            .arg("GROUPS")
            .arg(key)
            .query_async(c)
            .await?;
        Ok(xinfo_last_delivered(&groups, &self.group).unwrap_or_default())
    }
}

/// Pull `(id, payload)` pairs out of an **XREADGROUP** reply.
///
/// RESP2 shape: `[ [stream-key, [ [id, [field, value], ...], ... ]], ... ]`
fn entries_of(value: &redis::Value) -> Vec<(String, Vec<u8>)> {
    let redis::Value::Array(outer) = value else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in outer {
        // each item is a (stream key, entries) pair
        let redis::Value::Array(pair) = item else {
            continue;
        };
        let Some(entries) = pair.get(1) else { continue };
        out.extend(entry_list(entries));
    }
    out
}

/// Pull `(id, payload)` pairs out of an **XAUTOCLAIM** reply.
///
/// RESP2 shape: `[ next-cursor, [ [id, [field, value], ...], ... ], [deleted-ids] ]`
/// — a different nesting depth from XREADGROUP, so it needs its own reader.
fn entries_of_claim(value: &redis::Value) -> Vec<(String, Vec<u8>)> {
    let redis::Value::Array(outer) = value else {
        return Vec::new();
    };
    match outer.get(1) {
        Some(entries) => entry_list(entries),
        None => Vec::new(),
    }
}

/// A list of `[id, [field, value], ...]` entries.
fn entry_list(list: &redis::Value) -> Vec<(String, Vec<u8>)> {
    let redis::Value::Array(items) = list else {
        return Vec::new();
    };
    items.iter().filter_map(one_entry).collect()
}

fn one_entry(value: &redis::Value) -> Option<(String, Vec<u8>)> {
    let redis::Value::Array(parts) = value else {
        return None;
    };
    if parts.len() < 2 {
        return None;
    }
    let id = match &parts[0] {
        redis::Value::BulkString(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        _ => return None,
    };
    // field/value pairs arrive flattened: [p, <bytes>]
    let redis::Value::Array(fields) = &parts[1] else {
        return None;
    };
    let mut window = fields.iter();
    while let Some(key) = window.next() {
        let is_payload = matches!(key, redis::Value::BulkString(b) if b.as_slice() == b"p");
        if is_payload {
            return match window.next() {
                Some(redis::Value::BulkString(payload)) => Some((id, payload.clone())),
                _ => None,
            };
        }
    }
    None
}

fn first_entry(value: &redis::Value) -> Option<(String, Vec<u8>)> {
    entries_of(value).into_iter().next()
}

/// The id of the first row in an `XPENDING ... IDLE 0 - + 1` reply.
///
/// Shape: `[[id, consumer, idle_ms, deliveries], ...]`; an empty pending set
/// comes back as `Nil` or an empty array.
fn pending_first_id(reply: &redis::Value) -> Option<String> {
    let redis::Value::Array(rows) = reply else {
        return None;
    };
    let first = rows.first()?;
    let redis::Value::Array(cols) = first else {
        return None;
    };
    match cols.first()? {
        redis::Value::BulkString(bytes) => Some(String::from_utf8_lossy(bytes).to_string()),
        _ => None,
    }
}

/// `last-delivered-id` of `group` from `XINFO GROUPS`.
///
/// Each group is a flat array `[name, consumers, pending, last-delivered-id,
/// ...]`, so: find the group name, then skip two fields.
fn xinfo_last_delivered(reply: &redis::Value, group: &str) -> Option<String> {
    let redis::Value::Array(groups) = reply else {
        return None;
    };
    for entry in groups {
        let redis::Value::Array(fields) = entry else {
            continue;
        };
        let mut iter = fields.iter();
        while let Some(field) = iter.next() {
            let redis::Value::BulkString(name) = field else {
                continue;
            };
            if String::from_utf8_lossy(name) != group {
                continue;
            }
            // name, consumers, pending, last-delivered-id
            iter.next();
            iter.next();
            return match iter.next()? {
                redis::Value::BulkString(bytes) => Some(String::from_utf8_lossy(bytes).to_string()),
                _ => None,
            };
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_never_cuts_into_pending() {
        // pending present: the boundary is the oldest pending id
        assert_eq!(trim_boundary(Some("111-1"), "999-9"), "111-1");
        // no pending: everything read is acked, so the last delivered id is safe
        assert_eq!(trim_boundary(None, "999-9"), "999-9");
        // empty stream: trim nothing
        assert_eq!(trim_boundary(None, ""), "0");
        assert_eq!(trim_boundary(None, "0"), "0");
    }

    #[test]
    fn pending_reply_without_rows_means_no_pending() {
        assert_eq!(pending_first_id(&redis::Value::Nil), None);
        assert_eq!(pending_first_id(&redis::Value::Array(vec![])), None);
    }

    #[test]
    fn pending_reply_reads_the_first_id() {
        let row = redis::Value::Array(vec![
            redis::Value::BulkString(b"111-1".to_vec()),
            redis::Value::BulkString(b"pid-1-0".to_vec()),
            redis::Value::Int(5_000),
            redis::Value::Int(1),
        ]);
        let reply = redis::Value::Array(vec![row]);
        assert_eq!(pending_first_id(&reply).as_deref(), Some("111-1"));
    }

    #[test]
    fn xinfo_reads_last_delivered_of_the_right_group() {
        let group = |name: &str, last: &str| {
            redis::Value::Array(vec![
                redis::Value::BulkString(name.as_bytes().to_vec()),
                redis::Value::Int(1),
                redis::Value::Int(0),
                redis::Value::BulkString(last.as_bytes().to_vec()),
                redis::Value::Int(0),
            ])
        };
        let reply = redis::Value::Array(vec![group("other", "1-1"), group("wxlike", "42-7")]);
        assert_eq!(
            xinfo_last_delivered(&reply, "wxlike").as_deref(),
            Some("42-7")
        );
        assert_eq!(xinfo_last_delivered(&reply, "missing"), None);
    }

    // ---- H-35: 全局 backlog 额度 -------------------------------------------

    #[tokio::test]
    async fn memory_backlog_stops_at_the_global_limit() {
        let budget = MemoryBacklog::new(2);
        budget.reserve("a:stream").await.unwrap();
        budget.reserve("b:stream").await.unwrap();
        assert_eq!(budget.total().await, 2);

        let err = budget.reserve("c:stream").await.unwrap_err();
        assert!(err.to_string().contains("budget"), "{err}");
        // 被拒的那次不能占额。
        assert_eq!(budget.total().await, 2);

        // 归还一格就又能写一条；归还不能把计数打到负数。
        budget.release(1).await;
        budget.reserve("c:stream").await.unwrap();
        assert_eq!(budget.total().await, 2);
        budget.release(99).await;
        assert_eq!(budget.total().await, 0);
    }

    #[tokio::test]
    async fn memory_backlog_reports_pressure_before_it_blocks() {
        let budget = MemoryBacklog::new(4);
        assert!(!budget.pressured());
        budget.reserve("a:stream").await.unwrap();
        budget.reserve("a:stream").await.unwrap();
        assert!(!budget.pressured(), "2/4 还不算吃紧");
        budget.reserve("a:stream").await.unwrap();
        assert!(budget.pressured(), "3/4 就该开始回收已 ack 的行");
    }

    /// 额度耗尽时 `publish` 必须在**碰 Redis 之前**就失败：地址故意指向一个
    /// 不存在的端口，如果实现先连接，错误会是连接错误而不是预算错误。
    #[tokio::test]
    async fn publish_refuses_before_touching_redis_when_budget_is_gone() {
        let budget = MemoryBacklog::new(0);
        let mq = RedisStreamsMq::connect("redis://127.0.0.1:1", Some("test"))
            .unwrap()
            .with_backlog(budget.clone());

        let err = mq.publish("hub-a", b"payload".to_vec()).await.unwrap_err();
        assert!(err.to_string().contains("budget"), "{err}");
        assert_eq!(mq.backlog_total().await, 0);
    }

    /// 占额成功但写入失败（连不上 Redis）时必须把额度还回去，否则一次抖动
    /// 就永久吃掉一格预算，攒够次数后整个 hub 再也发不出消息。
    #[tokio::test]
    async fn failed_publish_returns_the_reserved_slot() {
        let budget = MemoryBacklog::new(10);
        let mq = RedisStreamsMq::connect("redis://127.0.0.1:1", Some("test"))
            .unwrap()
            .with_backlog(budget.clone());

        let err = mq.publish("hub-a", b"payload".to_vec()).await.unwrap_err();
        assert!(!err.to_string().contains("budget"), "应是连接错误：{err}");
        assert_eq!(mq.backlog_total().await, 0);
        // 额度完整可用：连续 10 次失败也不会把预算耗光。
        for _ in 0..10 {
            let _ = mq.publish("hub-a", b"payload".to_vec()).await;
        }
        assert_eq!(mq.backlog_total().await, 0);
    }

    #[test]
    fn default_budget_covers_several_hub_queues() {
        // 单个队列的保留阈值是 100k；全局额度必须显著大于它，否则两个 hub
        // 就能把预算顶满、把第三个 hub 的正常发送也拒掉。
        assert!(DEFAULT_MAX_BACKLOG >= DEFAULT_MAX_LEN * 2);
    }
}
