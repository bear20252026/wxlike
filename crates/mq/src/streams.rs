//! Redis Streams backend (feature `redis`): at-least-once cross-node delivery.
//!
//! Replaces the BRPOP list backend. Entries live in a stream, hubs read them as
//! members of one consumer group (`wxlike`) with a per-process consumer name,
//! and each entry is removed from the pending set only after local delivery
//! succeeded. A hub that dies mid-delivery leaves the entry pending; the patrol
//! task reclaims it after the idle window, so nothing is lost.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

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
/// Redis key：拒绝路径慢校准/回收的跨进程互斥锁，避免并发拒绝互相覆盖账本。
const BACKLOG_LOCK: &str = "wxlike:mq:backlog:lock";
/// Redis key 前缀：`claim_stale` 的持久化 XAUTOCLAIM 游标（每队列一个）。
const CLAIM_CURSOR_PREFIX: &str = "wxlike:mq:claim:cursor:";
/// 死信 stream 后缀：超过最大投递次数或字段畸形的条目隔离到这里。
const DLQ_SUFFIX: &str = ":dlq";
/// 死信 stream 的近似保留上限：DLQ 仅用于人工排查，不能无界增长。
/// `XADD MAXLEN ~` 近似裁剪只删最老条目，刚写入的那条是最新条目，绝不会被
/// 本次裁剪删掉；`~` 在高吞吐下代价低，少量超出上限可接受（DLQ 非可靠存储）。
const DLQ_MAX_LEN: u64 = 10_000;
/// 一条消息被认领多少次后移入死信，防止毒消息在 PEL 里无限饥饿。
const DEFAULT_MAX_DELIVERIES: u64 = 10;
/// 慢路径锁的持有上限（毫秒）；持有者崩溃也会自动释放。
const BACKLOG_LOCK_TTL_MS: u64 = 2_000;
/// 抢锁重试次数与间隔（毫秒）。
const BACKLOG_LOCK_RETRIES: u32 = 50;
const BACKLOG_LOCK_RETRY_MS: u64 = 20;
/// Redis key：校准锁的单调世代计数器（每次抢锁 INCR，世代写进锁值作为 fencing 世代）。
const BACKLOG_LOCK_GEN_KEY: &str = "wxlike:mq:backlog:lock:gen";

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

/// 慢路径校准锁的持有者凭证。`token` 即写入 Redis `BACKLOG_LOCK` 的完整值
/// （内含单调世代）；写回账本与释放锁都必须校验它，防止 TTL 过期后旧持有者
/// 误写新账本或误删新持有者的锁（fencing）。
#[derive(Debug, Clone)]
struct ReconcileLock {
    token: String,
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

    /// 原子钳位 DECRBY：计数器不会被扣成负数。崩溃虚账、重复归还或账本被
    /// `SET` 校准成更小值时，`cur - slots` 都被钳到 0，而不是下溢成巨大负数。
    /// Lua 单脚本完成“读-减-钳-写”，避免先读后写的竞态。
    async fn decr_backlog_clamped(&self, slots: u64) -> anyhow::Result<u64> {
        let mut c = self.conn().await?;
        let value: i64 = redis::cmd("EVAL")
            .arg(concat!(
                "local cur = tonumber(redis.call('GET', KEYS[1]) or '0') ",
                "local next = math.max(0, cur - tonumber(ARGV[1])) ",
                "redis.call('SET', KEYS[1], next) ",
                "return next"
            ))
            .arg(1)
            .arg(BACKLOG_KEY)
            .arg(slots as i64)
            .query_async(&mut c)
            .await?;
        Ok(value.max(0) as u64)
    }

    /// 持锁者围栏写：仅当 `BACKLOG_LOCK` 仍等于本 token（锁未过期、未被他人
    /// 抢占）时才把 `BACKLOG_KEY` 写成 `value`；否则返回 `Err`，调用方必须放弃
    /// 本次校准（fail-closed），绝不能覆盖新持有者的账本。
    async fn fenced_set_total(&self, lock: &ReconcileLock, value: u64) -> anyhow::Result<()> {
        let mut c = self.conn().await?;
        let applied: i64 = redis::cmd("EVAL")
            .arg(concat!(
                "if redis.call('get', KEYS[2]) == ARGV[1] then ",
                "redis.call('set', KEYS[1], ARGV[2]); return 1 ",
                "else return 0 end"
            ))
            .arg(2)
            .arg(BACKLOG_KEY)
            .arg(BACKLOG_LOCK)
            .arg(&lock.token)
            .arg(value as i64)
            .query_async(&mut c)
            .await?;
        if applied != 1 {
            return Err(anyhow::anyhow!(
                "reconcile lock fencing rejected SET (lock expired or stolen)"
            ));
        }
        Ok(())
    }

    /// 围栏版钳位 DECRBY：先校验锁所有权，通过后才原子扣减并钳到 0；
    /// 锁已丢失（过期/被抢占）时返回 `Err` 且不执行任何写。
    async fn fenced_decr_backlog(&self, lock: &ReconcileLock, slots: u64) -> anyhow::Result<u64> {
        let mut c = self.conn().await?;
        let result: i64 = redis::cmd("EVAL")
            .arg(concat!(
                "if redis.call('get', KEYS[2]) ~= ARGV[1] then return -1 end ",
                "local cur = tonumber(redis.call('GET', KEYS[1]) or '0') ",
                "local next = math.max(0, cur - tonumber(ARGV[2])) ",
                "redis.call('SET', KEYS[1], next) ",
                "return next"
            ))
            .arg(2)
            .arg(BACKLOG_KEY)
            .arg(BACKLOG_LOCK)
            .arg(&lock.token)
            .arg(slots as i64)
            .query_async(&mut c)
            .await?;
        if result < 0 {
            return Err(anyhow::anyhow!(
                "reconcile lock fencing rejected DECRBY (lock expired or stolen)"
            ));
        }
        Ok(result.max(0) as u64)
    }

    /// 拒绝路径上的安全回收：遍历登记过的 stream，按“最老 pending /
    /// 最后投递”边界精确裁掉**已 ack 前缀**。与 [`RedisStreamsMq::sweep`]
    /// 同一套边界规则，绝不切进仍在 PEL 的条目。
    ///
    /// 这是解除“队列满且全部已确认 → publish 永久失败、sweep 又只在成功
    /// publish/ack 后触发”死锁的关键：拒绝路径自己也能腾空间。
    async fn sweep_acked(&self, lock: &ReconcileLock) -> anyhow::Result<u64> {
        let mut c = self.conn().await?;
        let keys: Vec<String> = redis::cmd("SMEMBERS")
            .arg(BACKLOG_INDEX)
            .query_async(&mut c)
            .await?;
        let mut freed = 0u64;
        for key in &keys {
            let pending: redis::Value = redis::cmd("XPENDING")
                .arg(key)
                .arg(GROUP)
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
                let groups: redis::Value = redis::cmd("XINFO")
                    .arg("GROUPS")
                    .arg(key)
                    .query_async(&mut c)
                    .await?;
                xinfo_last_delivered(&groups, GROUP).unwrap_or_default()
            };
            let boundary = trim_boundary(oldest.as_deref(), &last_delivered);
            if boundary == "0" {
                continue;
            }
            let deleted: i64 = redis::cmd("XTRIM")
                .arg(key)
                .arg("MINID")
                .arg("=")
                .arg(&boundary)
                .query_async(&mut c)
                .await?;
            if deleted > 0 {
                freed = freed.saturating_add(deleted as u64);
            }
        }
        if freed > 0 {
            // Redis 侧：围栏校验所有权后原子钳位扣减（锁丢失则拒绝写并上抛）。
            self.fenced_decr_backlog(lock, freed).await?;
            // 本地缓存：饱和 CAS 减法，绝不在 last_seen < freed 时下溢到 u64::MAX。
            saturating_fetch_sub(&self.last_seen, freed);
        }
        Ok(freed)
    }

    /// 抢慢路径互斥锁。成功返回带单调世代的持有者凭证；重试耗尽返回 `Err`。
    /// **抢锁失败绝不允许无锁执行校准**（见 [`Self::reconcile_slow_path`]）：
    /// 否则并发拒绝会各自 `SET exact+1` 互相覆盖账本，串行化形同虚设。
    async fn acquire_reconcile_lock(&self) -> anyhow::Result<ReconcileLock> {
        let mut last_error: Option<anyhow::Error> = None;
        for _ in 0..BACKLOG_LOCK_RETRIES {
            match self.try_acquire_reconcile_lock().await {
                Ok(Some(lock)) => return Ok(lock),
                Ok(None) => {
                    tokio::time::sleep(Duration::from_millis(BACKLOG_LOCK_RETRY_MS)).await;
                }
                Err(err) => {
                    // 瞬时 Redis 故障：记录后重试，耗尽后随最终 Err 上抛，不静默吞掉。
                    eprintln!("[mq] reconcile lock acquire transient error: {err:#}");
                    last_error = Some(err);
                    tokio::time::sleep(Duration::from_millis(BACKLOG_LOCK_RETRY_MS)).await;
                }
            }
        }
        Err(match last_error {
            Some(err) => anyhow::anyhow!(
                "failed to acquire reconcile lock after {BACKLOG_LOCK_RETRIES} retries: {err:#}"
            ),
            None => anyhow::anyhow!(
                "reconcile lock busy after {BACKLOG_LOCK_RETRIES} retries"
            ),
        })
    }

    /// 单次抢锁：`Ok(Some)` 成功，`Ok(None)` 锁被占用（可重试），`Err` 为 Redis 故障。
    async fn try_acquire_reconcile_lock(&self) -> anyhow::Result<Option<ReconcileLock>> {
        let mut c = self.conn().await?;
        // 单调世代：每次抢锁 INCR，写进锁值，使旧持有者的 token 不可能与新锁相等。
        let generation: i64 = redis::cmd("INCR")
            .arg(BACKLOG_LOCK_GEN_KEY)
            .query_async(&mut c)
            .await?;
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let token = build_reconcile_token(
            generation.max(0) as u64,
            std::process::id(),
            CONSUMER_SEQ.fetch_add(1, Ordering::Relaxed),
            nanos,
        );
        let ok: Option<String> = redis::cmd("SET")
            .arg(BACKLOG_LOCK)
            .arg(&token)
            .arg("NX")
            .arg("PX")
            .arg(BACKLOG_LOCK_TTL_MS)
            .query_async(&mut c)
            .await?;
        Ok(ok.map(|_| ReconcileLock { token }))
    }

    /// CAS 释放：仅当锁值仍等于本 token 时才 DEL，避免 TTL 过期后误删新持有者的锁。
    /// 释放失败只记录日志（锁有 TTL 兜底），但绝不静默吞错。
    async fn release_reconcile_lock(&self, lock: &ReconcileLock) {
        let mut c = match self.conn().await {
            Ok(c) => c,
            Err(err) => {
                eprintln!("[mq] reconcile lock release conn failed: {err:#}");
                return;
            }
        };
        let deleted: redis::RedisResult<i64> = redis::cmd("EVAL")
            .arg(
                "if redis.call('get',KEYS[1])==ARGV[1] then \
                 return redis.call('del',KEYS[1]) else return 0 end",
            )
            .arg(1)
            .arg(BACKLOG_LOCK)
            .arg(&lock.token)
            .query_async(&mut c)
            .await;
        if let Err(err) = deleted {
            eprintln!("[mq] reconcile lock release failed: {err:#}");
        }
    }

    /// 拒绝后的慢路径：加锁 → 真实长度校准 → 必要时安全回收 → 再校准。
    /// 串行化保证并发拒绝不会各自 `SET exact+1` 互相覆盖、丢掉对方的占额。
    /// 抢锁失败直接返回 `Err`：**绝不无锁执行校准**（fail-closed）。
    async fn reconcile_slow_path(&self) -> anyhow::Result<()> {
        let lock = self.acquire_reconcile_lock().await?;
        let result = self.reconcile_locked(&lock).await;
        self.release_reconcile_lock(&lock).await;
        result
    }

    async fn reconcile_locked(&self, lock: &ReconcileLock) -> anyhow::Result<()> {
        let exact = self.exact_total().await?;
        if exact < self.max {
            // 校准值 + 本次这条（尚未写入）仍在额度内：保留这次占额。
            // 围栏写：锁过期/被抢占时拒绝覆盖，避免旧持有者写回错误账本。
            self.fenced_set_total(lock, exact + 1).await?;
            self.last_seen.store(exact + 1, Ordering::Release);
            return Ok(());
        }
        // 真实满：先裁掉已 ack 前缀解除死锁，再按物理长度复核。
        // sweep_acked 内部扣减同样走围栏；错误必须上抛，不能 unwrap_or(0) 吞掉。
        self.sweep_acked(lock).await?;
        let exact2 = self.exact_total().await?;
        if exact2 < self.max {
            self.fenced_set_total(lock, exact2 + 1).await?;
            self.last_seen.store(exact2 + 1, Ordering::Release);
            return Ok(());
        }
        self.last_seen.store(exact2, Ordering::Release);
        self.release(1).await;
        Err(backlog_error(self.max))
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
        // 超预算：串行化校准 + 拒绝路径安全回收（见 reconcile_slow_path），
        // 既避免崩溃虚账永久卡死，也避免“全已确认但未 trim”时的永久死锁。
        self.reconcile_slow_path().await
    }

    async fn release(&self, slots: u64) {
        if slots == 0 {
            return;
        }
        // 原子钳位 DECRBY：即使账本被校准成更小值也不会扣成负数。
        match self.decr_backlog_clamped(slots).await {
            Ok(remaining) => self.last_seen.store(remaining, Ordering::Release),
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

/// 饱和扣减原子计数器：`current < slots` 时落到 0，而不是无符号下溢到 `u64::MAX`。
/// CAS 循环保证并发扣减不丢更新（与 [`MemoryBacklog::release`] 同一套语义）。
fn saturating_fetch_sub(counter: &AtomicU64, slots: u64) -> u64 {
    let mut current = counter.load(Ordering::Acquire);
    loop {
        let next = current.saturating_sub(slots);
        match counter.compare_exchange_weak(
            current,
            next,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return next,
            Err(actual) => current = actual,
        }
    }
}

/// 围栏所有权判定（与 Redis Lua 脚本同语义）：锁当前值必须与本持有者 token
/// **完全相等**。锁不存在/已过期（`None`）或被其他持有者抢占都必须拒绝写。
/// 仅用于单元测试钉住 Lua 脚本的判定语义；生产围栏写在 Redis 侧原子执行。
#[cfg(test)]
fn fence_allows(current_lock_value: Option<&str>, token: &str) -> bool {
    matches!(current_lock_value, Some(value) if value == token)
}

/// 构造校准锁值：单调世代 + pid + 进程内序号 + 纳秒时间戳，保证跨进程/跨轮次唯一。
fn build_reconcile_token(generation: u64, pid: u32, seq: u64, nanos: u128) -> String {
    format!("{generation}-{pid}-{seq}-{nanos}")
}

/// 投递次数达到上限即判毒消息（`>=`，与既有判定一致；不修改 10 次阈值）。
fn is_poison_delivery(deliveries: u64, max_deliveries: u64) -> bool {
    deliveries >= max_deliveries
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
    /// 一条消息被认领多少次后移入死信（防毒消息饥饿）。
    max_deliveries: u64,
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
            max_deliveries: DEFAULT_MAX_DELIVERIES,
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

    /// 覆盖最大投递次数（超过即进死信）。默认 [`DEFAULT_MAX_DELIVERIES`]。
    pub fn with_max_deliveries(mut self, max: u64) -> Self {
        self.max_deliveries = max.max(1);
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
            let (good, bad) = readgroup_batch(&reply);
            if !bad.is_empty() {
                // 缺 `p` 字段的畸形条目无法投递：XACK 清掉 PEL，否则它会被
                // 反复投递/认领并永久堵住该消费者的读取循环。
                for id in &bad {
                    let _: i64 = redis::cmd("XACK")
                        .arg(&key)
                        .arg(&self.group)
                        .arg(id)
                        .query_async(&mut c)
                        .await?;
                }
                eprintln!(
                    "[mq] dropped {} malformed entry(ies) missing payload field in {queue}",
                    bad.len()
                );
            }
            if let Some(entry) = good.into_iter().next() {
                return Ok(entry);
            }
            // BLOCK timed out (or only malformed entries were acked): keep
            // long-polling, same contract as BRPOP.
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
        let cursor_key = format!("{CLAIM_CURSOR_PREFIX}{queue}");
        let mut c = self.conn().await?;
        // 持久化游标：固定 "0-0" 会让每轮都从头扫描，队列大时反复认领同一批
        // 条目；游标落 Redis 后跨进程/重启接续推进。
        let cursor: Option<String> = redis::cmd("GET")
            .arg(&cursor_key)
            .query_async(&mut c)
            .await?;
        let cursor = cursor.unwrap_or_else(|| "0-0".to_string());
        // XAUTOCLAIM answers [next-cursor, [[id, [field, value], ...], ...], [deleted-ids]].
        let reply: redis::Value = redis::cmd("XAUTOCLAIM")
            .arg(&key)
            .arg(&self.group)
            .arg(&self.consumer)
            .arg(min_idle_ms)
            .arg(&cursor)
            .arg("COUNT")
            .arg(100)
            .query_async(&mut c)
            .await?;
        let next_cursor = claim_next_cursor(&reply);
        if !next_cursor.is_empty() && next_cursor != cursor {
            let _: () = redis::cmd("SET")
                .arg(&cursor_key)
                .arg(&next_cursor)
                .query_async(&mut c)
                .await?;
        }
        let batch = parse_claim_batch(&reply);
        // XAUTOCLAIM 第三段是“已从 stream 删除但仍挂在 PEL”的 id：XACK 清掉，
        // 否则它们永久占着 pending 计数。
        for id in &batch.deleted {
            let _: i64 = redis::cmd("XACK")
                .arg(&key)
                .arg(&self.group)
                .arg(id)
                .query_async(&mut c)
                .await?;
        }
        if batch.good.is_empty() && batch.missing_payload.is_empty() {
            return Ok(Vec::new());
        }
        // 投递次数：只查本批已认领/待判定的消息 ID（XPENDING 按 id 区间精确查），
        // 不再固定只扫前 100 条 PEL——否则第 101+ 条毒消息读不到真实投递次数、
        // 永远进不了 DLQ。XPENDING 行形状 [id, consumer, idle_ms, deliveries]。
        let claimed_ids: Vec<String> = batch.good.iter().map(|(id, _)| id.clone()).collect();
        let counts = self
            .pending_delivery_counts_for_ids(&mut c, &key, &claimed_ids)
            .await?;
        let dlq_key = format!("{key}{DLQ_SUFFIX}");
        let mut out = Vec::new();
        for (id, payload) in batch.good {
            let deliveries = counts.get(&id).copied().unwrap_or(1);
            if is_poison_delivery(deliveries, self.max_deliveries) {
                // 毒消息：先确认 DLQ XADD 成功，才 XACK；XADD 失败时 `?` 使整个
                // claim_stale 失败，条目留在 PEL 下轮 XAUTOCLAIM 重试，绝不静默丢消息。
                self.move_to_dlq(&mut c, &dlq_key, &id, deliveries, &payload)
                    .await?;
                let _: i64 = redis::cmd("XACK")
                    .arg(&key)
                    .arg(&self.group)
                    .arg(&id)
                    .query_async(&mut c)
                    .await?;
                eprintln!(
                    "[mq] claim_stale moved poison entry {id} (deliveries={deliveries}) to {dlq_key}"
                );
            } else {
                out.push((id, payload));
            }
        }
        // 缺 `p` 字段的畸形条目无法投递：写一条墓碑到死信并 XACK，不再滞留 PEL。
        // 同样先 XADD 成功（`?` 上抛）才 XACK；DLQ 有界保留，避免无界增长。
        for id in &batch.missing_payload {
            let _: String = redis::cmd("XADD")
                .arg(&dlq_key)
                .arg("MAXLEN")
                .arg("~")
                .arg(DLQ_MAX_LEN as i64)
                .arg("*")
                .arg("orig-id")
                .arg(id)
                .arg("reason")
                .arg("missing-payload")
                .query_async(&mut c)
                .await?;
            let _: i64 = redis::cmd("XACK")
                .arg(&key)
                .arg(&self.group)
                .arg(id)
                .query_async(&mut c)
                .await?;
        }
        Ok(out)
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
    /// 读取本批已认领消息的累计投递次数。
    ///
    /// `XPENDING key group IDLE 0 <id> <id> 1` 按消息 ID 精确查询（start/end 均为
    /// 该 id，闭区间），只返回仍在 PEL 中的该行。逐 id 组命令并经 pipeline 一次
    /// 往返，避免旧实现固定 `COUNT 100` 截断第 101+ 条 PEL——那会让排在后面的
    /// 毒消息读不到真实投递次数、永远进不了 DLQ。
    async fn pending_delivery_counts_for_ids(
        &self,
        c: &mut redis::aio::MultiplexedConnection,
        key: &str,
        ids: &[String],
    ) -> anyhow::Result<HashMap<String, u64>> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut pipe = redis::pipe();
        for id in ids {
            pipe.cmd("XPENDING")
                .arg(key)
                .arg(&self.group)
                .arg("IDLE")
                .arg(0)
                .arg(id)
                .arg(id)
                .arg(1);
        }
        let replies: Vec<redis::Value> = pipe.query_async(c).await?;
        Ok(Self::parse_pending_delivery_replies(&replies))
    }

    /// 把每条 XPENDING 回复中的 `[id, consumer, idle_ms, deliveries]` 行收集成 map。
    /// 纯解析函数，不设条数上限（回归：旧实现只取前 100 条）。
    fn parse_pending_delivery_replies(replies: &[redis::Value]) -> HashMap<String, u64> {
        let mut map = HashMap::new();
        for reply in replies {
            if let redis::Value::Array(rows) = reply {
                for row in rows {
                    if let Some((id, deliveries)) = Self::parse_pending_delivery_row(row) {
                        map.insert(id, deliveries);
                    }
                }
            }
        }
        map
    }

    /// 解析 XPENDING 单行：`[id, consumer, idle_ms, deliveries]`；结构不符返回 `None`。
    fn parse_pending_delivery_row(row: &redis::Value) -> Option<(String, u64)> {
        let redis::Value::Array(cols) = row else {
            return None;
        };
        if cols.len() < 4 {
            return None;
        }
        let id = match &cols[0] {
            redis::Value::BulkString(b) => String::from_utf8_lossy(b).into_owned(),
            _ => return None,
        };
        let deliveries = match &cols[3] {
            redis::Value::Int(n) => *n as u64,
            redis::Value::BulkString(b) => String::from_utf8_lossy(b)
                .trim()
                .parse::<u64>()
                .unwrap_or(0),
            _ => 0,
        };
        Some((id, deliveries))
    }

    /// 把一条毒消息原样复制进死信 stream（保留原始 payload 供人工排查）。
    ///
    /// **fail-closed**：XADD 失败时返回 `Err`，调用方**不得** XACK——否则消息既没
    /// 进 DLQ 又被移出 PEL，等于永久丢失。DLQ 用 `MAXLEN ~` 做有界保留：近似裁剪
    /// 只删最老条目，刚写入的这条是最新条目，绝不会被本次裁剪删掉；`~` 近似在高
    /// 吞吐下代价低，少量超出上限可接受（DLQ 仅用于人工排查，不是可靠存储）。
    async fn move_to_dlq(
        &self,
        c: &mut redis::aio::MultiplexedConnection,
        dlq_key: &str,
        id: &str,
        deliveries: u64,
        payload: &[u8],
    ) -> anyhow::Result<()> {
        let _: String = redis::cmd("XADD")
            .arg(dlq_key)
            .arg("MAXLEN")
            .arg("~")
            .arg(DLQ_MAX_LEN as i64)
            .arg("*")
            .arg("orig-id")
            .arg(id)
            .arg("deliveries")
            .arg(deliveries as i64)
            .arg("p")
            .arg(payload)
            .query_async(c)
            .await?;
        Ok(())
    }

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

/// 一条 XREADGROUP/XAUTOCLAIM entry 的分类结果。
enum ParsedStreamEntry {
    /// 成功解析出 `(id, payload)`。
    Good((String, Vec<u8>)),
    /// 拿到 id 但 payload 缺失/畸形，调用方应 XACK 以免卡死 PEL。
    MissingPayload(String),
}

/// 取 entry 数组首元素的 stream id（BulkString）；结构不符返回 `None`。
fn entry_stream_id(entry: &redis::Value) -> Option<String> {
    let redis::Value::Array(parts) = entry else {
        return None;
    };
    match parts.first() {
        Some(redis::Value::BulkString(b)) => Some(String::from_utf8_lossy(b).into_owned()),
        _ => None,
    }
}

/// 解析单条 entry：无 id 时跳过（`None`）；有 id 但 payload 坏时返回
/// [`ParsedStreamEntry::MissingPayload`]，供调用方 XACK。
fn parse_stream_entry(entry: &redis::Value) -> Option<ParsedStreamEntry> {
    let id = entry_stream_id(entry)?;
    Some(match one_entry(entry) {
        Some(pair) => ParsedStreamEntry::Good(pair),
        None => ParsedStreamEntry::MissingPayload(id),
    })
}

/// Pull `(id, payload)` pairs out of an **XREADGROUP** reply, also returning
/// ids of entries that could not be parsed (e.g. missing the `p` field) so the
/// caller can XACK them instead of leaving them stuck in the PEL.
///
/// RESP2 shape: `[ [stream-key, [ [id, [field, value], ...], ... ]], ... ]`
fn readgroup_batch(value: &redis::Value) -> (Vec<(String, Vec<u8>)>, Vec<String>) {
    let mut good = Vec::new();
    let mut bad = Vec::new();
    let redis::Value::Array(outer) = value else {
        return (good, bad);
    };
    for item in outer {
        collect_readgroup_item(item, &mut good, &mut bad);
    }
    (good, bad)
}

/// 处理 XREADGROUP 回复中的单个 `(stream-key, entries)` 项。
fn collect_readgroup_item(
    item: &redis::Value,
    good: &mut Vec<(String, Vec<u8>)>,
    bad: &mut Vec<String>,
) {
    // each item is a (stream key, entries) pair
    let redis::Value::Array(pair) = item else {
        return;
    };
    let Some(entries) = pair.get(1) else { return };
    let redis::Value::Array(items) = entries else {
        return;
    };
    for entry in items {
        match parse_stream_entry(entry) {
            Some(ParsedStreamEntry::Good(pair)) => good.push(pair),
            Some(ParsedStreamEntry::MissingPayload(id)) => bad.push(id),
            None => {}
        }
    }
}

/// The next cursor (outer[0]) of an **XAUTOCLAIM** reply.
fn claim_next_cursor(value: &redis::Value) -> String {
    let redis::Value::Array(outer) = value else {
        return String::new();
    };
    match outer.first() {
        Some(redis::Value::BulkString(b)) => String::from_utf8_lossy(b).into_owned(),
        _ => String::new(),
    }
}

/// Parsed **XAUTOCLAIM** reply.
#[derive(Default)]
struct ClaimBatch {
    /// Successfully parsed `(id, payload)` entries.
    good: Vec<(String, Vec<u8>)>,
    /// Entries whose payload field is missing/unparseable (must be XACKed).
    missing_payload: Vec<String>,
    /// Ids reported as deleted from the stream but still in the PEL.
    deleted: Vec<String>,
}

/// Parse an **XAUTOCLAIM** reply:
/// `[ next-cursor, [ [id, [field, value], ...], ... ], [deleted-ids] ]`.
fn parse_claim_batch(value: &redis::Value) -> ClaimBatch {
    let mut batch = ClaimBatch::default();
    let redis::Value::Array(outer) = value else {
        return batch;
    };
    if let Some(entries) = outer.get(1) {
        collect_claim_entries(entries, &mut batch);
    }
    if let Some(deleted) = outer.get(2) {
        collect_deleted_ids(deleted, &mut batch);
    }
    batch
}

/// 解析 XAUTOCLAIM 回复中的 entries 段。
fn collect_claim_entries(entries: &redis::Value, batch: &mut ClaimBatch) {
    let redis::Value::Array(items) = entries else {
        return;
    };
    for entry in items {
        match parse_stream_entry(entry) {
            Some(ParsedStreamEntry::Good(pair)) => batch.good.push(pair),
            Some(ParsedStreamEntry::MissingPayload(id)) => batch.missing_payload.push(id),
            None => {}
        }
    }
}

/// 解析 XAUTOCLAIM 回复中的 deleted-ids 段。
fn collect_deleted_ids(deleted: &redis::Value, batch: &mut ClaimBatch) {
    let redis::Value::Array(ids) = deleted else {
        return;
    };
    for id in ids {
        if let redis::Value::BulkString(b) = id {
            batch.deleted.push(String::from_utf8_lossy(b).into_owned());
        }
    }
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
    fn claim_batch_parses_good_bad_and_deleted() {
        let good_entry = redis::Value::Array(vec![
            redis::Value::BulkString(b"1-0".to_vec()),
            redis::Value::Array(vec![
                redis::Value::BulkString(b"p".to_vec()),
                redis::Value::BulkString(b"payload".to_vec()),
            ]),
        ]);
        let bad_entry = redis::Value::Array(vec![
            redis::Value::BulkString(b"2-0".to_vec()),
            redis::Value::Array(vec![redis::Value::BulkString(b"other".to_vec())]),
        ]);
        let reply = redis::Value::Array(vec![
            redis::Value::BulkString(b"3-0".to_vec()),
            redis::Value::Array(vec![good_entry, bad_entry]),
            redis::Value::Array(vec![redis::Value::BulkString(b"9-9".to_vec())]),
        ]);
        let batch = parse_claim_batch(&reply);
        assert_eq!(batch.good, vec![("1-0".to_string(), b"payload".to_vec())]);
        assert_eq!(batch.missing_payload, vec!["2-0".to_string()]);
        assert_eq!(batch.deleted, vec!["9-9".to_string()]);
        assert_eq!(claim_next_cursor(&reply), "3-0");
    }

    #[test]
    fn readgroup_batch_separates_good_and_malformed() {
        let good = redis::Value::Array(vec![
            redis::Value::BulkString(b"1-0".to_vec()),
            redis::Value::Array(vec![
                redis::Value::BulkString(b"p".to_vec()),
                redis::Value::BulkString(b"x".to_vec()),
            ]),
        ]);
        let bad = redis::Value::Array(vec![
            redis::Value::BulkString(b"2-0".to_vec()),
            redis::Value::Array(vec![]),
        ]);
        let reply = redis::Value::Array(vec![redis::Value::Array(vec![
            redis::Value::BulkString(b"q:stream".to_vec()),
            redis::Value::Array(vec![good, bad]),
        ])]);
        let (good, bad) = readgroup_batch(&reply);
        assert_eq!(good, vec![("1-0".to_string(), b"x".to_vec())]);
        assert_eq!(bad, vec!["2-0".to_string()]);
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

    // ---- #653 问题1 子项1+4：账本饱和扣减 / DECRBY 钳位 / 校准锁 fencing ----

    fn test_redis_url() -> Option<String> {
        std::env::var("REDIS_URL")
            .ok()
            .or_else(|| std::env::var("WXLIKE_REDIS_URL").ok())
    }

    fn unique_test_queue(tag: &str) -> String {
        format!("wxlike:test:653:{tag}:{}", std::process::id())
    }

    #[test]
    fn saturating_fetch_sub_never_underflows() {
        // 旧实现 fetch_sub 在 last_seen < freed 时会下溢到 u64::MAX。
        let counter = AtomicU64::new(3);
        assert_eq!(saturating_fetch_sub(&counter, 99), 0);
        assert_eq!(counter.load(Ordering::Acquire), 0);

        let counter = AtomicU64::new(10);
        assert_eq!(saturating_fetch_sub(&counter, 4), 6);
        assert_eq!(counter.load(Ordering::Acquire), 6);
        assert_eq!(saturating_fetch_sub(&counter, 6), 0);
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }

    #[test]
    fn saturating_fetch_sub_concurrent_never_underflows() {
        // 10 个线程各扣 10，初始仅 5：饱和到 0，绝不能变成 u64::MAX，也不能丢更新。
        let counter = std::sync::Arc::new(AtomicU64::new(5));
        let mut handles = Vec::new();
        for _ in 0..10 {
            let counter = counter.clone();
            handles.push(std::thread::spawn(move || {
                saturating_fetch_sub(&counter, 10);
            }));
        }
        for handle in handles {
            handle.join().unwrap();
        }
        assert_eq!(counter.load(Ordering::Acquire), 0);
    }

    #[test]
    fn fence_allows_only_exact_owner_token() {
        let token = "7-123-0-999";
        assert!(fence_allows(Some(token), token));
        // 锁不存在/已过期：必须拒绝。
        assert!(!fence_allows(None, token));
        // 被其他持有者抢占：必须拒绝。
        assert!(!fence_allows(Some("7-123-0-998"), token));
        // 世代不同（即使前缀相似）也必须拒绝：fencing 靠完整 token 相等。
        assert!(!fence_allows(Some("8-123-0-999"), token));
    }

    #[test]
    fn build_reconcile_token_encodes_generation_and_is_unique() {
        let a = build_reconcile_token(1, 100, 0, 123);
        let b = build_reconcile_token(2, 100, 1, 123);
        assert!(a.starts_with("1-"), "{a}");
        assert!(b.starts_with("2-"), "{b}");
        assert_ne!(a, b);
    }

    /// 真实 Redis 门控：无 REDIS_URL 时直接 return（不使用忽略属性），有则执行。
    #[tokio::test]
    async fn redis_backlog_release_never_goes_negative() {
        let Some(url) = test_redis_url() else { return };
        let client = redis::Client::open(url).unwrap();
        let backlog = RedisBacklog::new(client.clone(), 1_000_000);
        let mut raw = client
            .get_multiplexed_tokio_connection()
            .await
            .unwrap();
        let _: () = redis::cmd("SET")
            .arg(BACKLOG_KEY)
            .arg(3)
            .query_async(&mut raw)
            .await
            .unwrap();

        // 归还 99 格但账本只有 3：Lua 钳位到 0，不能扣成负数。
        backlog.release(99).await;
        assert_eq!(backlog.total().await, 0);

        let _: () = redis::cmd("DEL")
            .arg(BACKLOG_KEY)
            .query_async(&mut raw)
            .await
            .unwrap();
    }

    /// 锁过期/被抢占后，旧持有者的围栏写必须被拒，CAS 释放也不能误删新锁。
    #[tokio::test]
    async fn reconcile_lock_fencing_rejects_stale_owner_writes() {
        let Some(url) = test_redis_url() else { return };
        let client = redis::Client::open(url).unwrap();
        let backlog = RedisBacklog::new(client.clone(), 1_000_000);
        let lock = backlog.acquire_reconcile_lock().await.expect("first acquire");

        // 持有者围栏写成功。
        backlog.fenced_set_total(&lock, 123).await.unwrap();
        assert_eq!(backlog.total().await, 123);

        // 模拟锁 TTL 过期后被他人抢占：直接改写锁值。
        let mut raw = client
            .get_multiplexed_tokio_connection()
            .await
            .unwrap();
        let _: () = redis::cmd("SET")
            .arg(BACKLOG_LOCK)
            .arg("other-owner-token")
            .query_async(&mut raw)
            .await
            .unwrap();

        // 旧持有者的写必须被 fencing 拒绝，账本保持 123。
        let err = backlog.fenced_set_total(&lock, 999).await.unwrap_err();
        assert!(err.to_string().contains("fencing"), "{err}");
        assert_eq!(backlog.total().await, 123);

        // 旧持有者 CAS 释放不得删掉新持有者的锁。
        backlog.release_reconcile_lock(&lock).await;
        let current: Option<String> = redis::cmd("GET")
            .arg(BACKLOG_LOCK)
            .query_async(&mut raw)
            .await
            .unwrap();
        assert_eq!(current.as_deref(), Some("other-owner-token"));

        // 新持有者用自己的 token 可以 CAS 释放。
        let _: () = redis::cmd("SET")
            .arg(BACKLOG_LOCK)
            .arg("new-owner")
            .query_async(&mut raw)
            .await
            .unwrap();
        let new_lock = ReconcileLock {
            token: "new-owner".to_string(),
        };
        backlog.release_reconcile_lock(&new_lock).await;
        let after: Option<String> = redis::cmd("GET")
            .arg(BACKLOG_LOCK)
            .query_async(&mut raw)
            .await
            .unwrap();
        assert_eq!(after, None);

        let _: () = redis::cmd("DEL")
            .arg(BACKLOG_KEY)
            .query_async(&mut raw)
            .await
            .unwrap();
    }

    /// 抢锁失败（锁被长期占用）时必须 fail-closed：reconcile 直接报错，
    /// 绝不无锁执行校准写回账本。
    #[tokio::test]
    async fn reconcile_slow_path_fails_closed_when_lock_busy() {
        let Some(url) = test_redis_url() else { return };
        let client = redis::Client::open(url).unwrap();
        let backlog = RedisBacklog::new(client.clone(), 1_000_000);
        let mut raw = client
            .get_multiplexed_tokio_connection()
            .await
            .unwrap();
        let _: () = redis::cmd("SET")
            .arg(BACKLOG_LOCK)
            .arg("holder")
            .arg("PX")
            .arg(10_000)
            .query_async(&mut raw)
            .await
            .unwrap();
        let before: Option<String> = redis::cmd("GET")
            .arg(BACKLOG_KEY)
            .query_async(&mut raw)
            .await
            .unwrap();

        let err = backlog.reconcile_slow_path().await.unwrap_err();
        assert!(err.to_string().contains("reconcile lock"), "{err}");

        let after: Option<String> = redis::cmd("GET")
            .arg(BACKLOG_KEY)
            .query_async(&mut raw)
            .await
            .unwrap();
        assert_eq!(before, after, "抢锁失败不得无锁写回账本");

        let _: () = redis::cmd("DEL")
            .arg(BACKLOG_LOCK)
            .query_async(&mut raw)
            .await
            .unwrap();
    }

    // ---- #653 问题1 子项2+3：DLQ 成功才 ACK / 有界保留 / 按 ID 查投递次数 ----

    #[test]
    fn poison_delivery_threshold_is_inclusive() {
        // 阈值 10 不变：达到即毒消息（>=）。
        assert!(is_poison_delivery(10, 10));
        assert!(is_poison_delivery(11, 10));
        assert!(!is_poison_delivery(9, 10));
        assert!(is_poison_delivery(1, 1));
    }

    #[test]
    fn pending_delivery_replies_parse_beyond_100_rows() {
        // 回归：旧实现固定 COUNT 100，第 101+ 条 PEL 读不到；解析层不得有 100 上限。
        let mut replies = Vec::new();
        for i in 0..150u64 {
            let row = redis::Value::Array(vec![
                redis::Value::BulkString(format!("{i}-0").into_bytes()),
                redis::Value::BulkString(b"consumer".to_vec()),
                redis::Value::Int(100),
                redis::Value::Int(i + 1),
            ]);
            replies.push(redis::Value::Array(vec![row]));
        }
        let map = RedisStreamsMq::parse_pending_delivery_replies(&replies);
        assert_eq!(map.len(), 150);
        assert_eq!(map.get("149-0"), Some(&150));
    }

    #[test]
    fn dlq_retention_is_bounded_and_positive() {
        assert!(DLQ_MAX_LEN > 0);
        assert!(DLQ_MAX_LEN <= DEFAULT_MAX_LEN);
    }

    /// 101+ 条毒消息必须全部进入 DLQ：旧实现只查前 100 条 PEL 投递次数，
    /// 排在后面的毒消息会被当成正常消息返回。真实 Redis 门控（无 REDIS_URL 跳过）。
    #[tokio::test]
    async fn claim_stale_101_plus_poison_all_go_to_dlq() {
        let Some(url) = test_redis_url() else { return };
        let queue = unique_test_queue("poison101");
        let mq = RedisStreamsMq::connect(&url, Some("poison101-consumer"))
            .unwrap()
            .with_timeouts(2_000, 1_000)
            .with_max_deliveries(1);
        const N: usize = 120;
        for i in 0..N {
            mq.publish(&queue, format!("poison-{i}").into_bytes())
                .await
                .unwrap();
        }
        // 全部读走但不 ack，使其进入 PEL。
        for _ in 0..N {
            tokio::time::timeout(Duration::from_secs(15), mq.consume_entry(&queue))
                .await
                .expect("consume timeout")
                .unwrap();
        }
        assert_eq!(mq.pending_count(&queue).await.unwrap(), N as u64);

        // 多轮 claim_stale（XAUTOCLAIM 每轮 COUNT 100）；max_deliveries=1 时
        // 所有认领条目都应判毒并进 DLQ，不能作为 good 返回。
        let mut claimed_good = 0usize;
        for _ in 0..6 {
            let batch = mq.claim_stale(&queue, 0).await.unwrap();
            claimed_good += batch.len();
            if batch.is_empty() {
                break;
            }
        }
        assert_eq!(claimed_good, 0, "毒消息不应作为 good 条目返回");
        assert_eq!(
            mq.pending_count(&queue).await.unwrap(),
            0,
            "毒消息全部 XACK 出 PEL"
        );

        let dlq_key = format!("{}:stream:dlq", queue);
        let client = redis::Client::open(url).unwrap();
        let mut raw = client
            .get_multiplexed_tokio_connection()
            .await
            .unwrap();
        let dlq_len: i64 = redis::cmd("XLEN")
            .arg(&dlq_key)
            .query_async(&mut raw)
            .await
            .unwrap();
        assert_eq!(dlq_len, N as i64, "101+ 条毒消息必须全部进 DLQ");

        let _: () = redis::cmd("DEL")
            .arg(format!("{}:stream", queue))
            .query_async(&mut raw)
            .await
            .unwrap();
        let _: () = redis::cmd("DEL")
            .arg(&dlq_key)
            .query_async(&mut raw)
            .await
            .unwrap();
        let _: () = redis::cmd("DEL")
            .arg(format!("{CLAIM_CURSOR_PREFIX}{queue}"))
            .query_async(&mut raw)
            .await
            .unwrap();
    }

    /// DLQ XADD 失败（这里用 WRONGTYPE 强制）时绝不能 XACK：消息必须留在 PEL，
    /// 下轮可重试，而不是被静默丢弃。真实 Redis 门控。
    #[tokio::test]
    async fn dlq_xadd_failure_does_not_ack_poison_entry() {
        let Some(url) = test_redis_url() else { return };
        let queue = unique_test_queue("dlq-fail");
        let mq = RedisStreamsMq::connect(&url, Some("dlq-fail-consumer"))
            .unwrap()
            .with_timeouts(2_000, 1_000)
            .with_max_deliveries(1);
        mq.publish(&queue, b"poison".to_vec()).await.unwrap();
        let _id = tokio::time::timeout(Duration::from_secs(15), mq.consume_entry(&queue))
            .await
            .expect("consume timeout")
            .unwrap()
            .0;
        assert_eq!(mq.pending_count(&queue).await.unwrap(), 1);

        let client = redis::Client::open(url).unwrap();
        let mut raw = client
            .get_multiplexed_tokio_connection()
            .await
            .unwrap();
        let dlq_key = format!("{}:stream:dlq", queue);
        // DLQ key 预先写成 string：XADD 必报 WRONGTYPE。
        let _: () = redis::cmd("SET")
            .arg(&dlq_key)
            .arg("wrong-type")
            .query_async(&mut raw)
            .await
            .unwrap();

        let err = mq.claim_stale(&queue, 0).await.unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("WRONGTYPE") || msg.contains("wrong type"),
            "{msg}"
        );

        // fail-closed 核心断言：DLQ XADD 失败后没有 XACK，消息仍在 PEL。
        assert_eq!(
            mq.pending_count(&queue).await.unwrap(),
            1,
            "DLQ 写失败不得 XACK，消息必须保留待重试"
        );

        let _: () = redis::cmd("DEL")
            .arg(&dlq_key)
            .query_async(&mut raw)
            .await
            .unwrap();
        let _: () = redis::cmd("DEL")
            .arg(format!("{}:stream", queue))
            .query_async(&mut raw)
            .await
            .unwrap();
        let _: () = redis::cmd("DEL")
            .arg(format!("{CLAIM_CURSOR_PREFIX}{queue}"))
            .query_async(&mut raw)
            .await
            .unwrap();
    }
}
