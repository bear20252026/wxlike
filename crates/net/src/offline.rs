//! Offline store-and-forward: messages for users who are not connected are
//! parked and delivered when they say Hello.
//!
//! Two implementations of [`OfflineStore`]:
//! * [`MemoryOffline`] — per-user FIFO in RAM, capped; tests and single-node dev;
//! * [`SqliteOffline`] — the same FIFO on disk, so restarting a hub does not
//!   lose what was parked for someone who was away.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use async_trait::async_trait;
use rusqlite::{params, Connection, OptionalExtension};
use tokio::sync::Mutex as AsyncMutex;

/// 领取后多久没确认就重新可见（进程被杀 / 连接断在半路）。
///
/// 30 秒：够一次握手 + 发一批的时间，又不至于让"重连后要等很久才补发"。
///
/// rusqlite 0.41 起 `u64` 不再实现 `ToSql`，SQLite 的 INTEGER 就是有符号
/// 64 位。lease 时长是正数且远小于 `i64::MAX`，用 `i64` 与数据库列类型
/// 直接对齐，避免在每个绑定处 `as i64`。
pub const LEASE_MS: i64 = 30_000;

/// 全局离线队列预算。按**所有用户合计**计，不是每用户上限的简单叠加：
/// 每用户 5,000 条乘以任意多账号仍可把磁盘吃光。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OfflineLimits {
    /// 所有用户合计的最多行数。
    pub max_total_rows: usize,
    /// 所有用户合计的帧字节上限（不含 SQLite 页/索引开销）。
    pub max_total_bytes: usize,
}

impl Default for OfflineLimits {
    fn default() -> Self {
        Self {
            max_total_rows: 100_000,
            max_total_bytes: 256 * 1024 * 1024,
        }
    }
}

/// 预算不足时的统一拒绝信息；调用方据此让投递任务保持 pending。
pub(crate) fn budget_error(rows: usize, bytes: usize, limits: OfflineLimits) -> anyhow::Error {
    anyhow::anyhow!(
        "offline queue budget exceeded: rows {rows}/{} bytes {bytes}/{}",
        limits.max_total_rows,
        limits.max_total_bytes
    )
}

/// Parked-message store. Semantics: per-user FIFO, capped, oldest dropped past
/// the cap; rows are optionally scoped to one device (H-35).
///
/// # 为什么是 claim/ack 而不是 drain（issue #10）
///
/// `drain` 在事务里"读全部 + 删全部"，然后才逐条发。发到一半连接断了，
/// 剩下的**已经不在表里**——事务保证的是读删原子，不是"发送与接收原子"。
/// 排队 100 条、只发出 1 条就断连，另外 99 条就永久丢了（源端归档还能靠
/// 拉历史找回，但"实时投递"这条承诺破了）。
///
/// 现在分成三步：`claim`（标记领取，不删）→ 逐条 `ack`（删）→ 失败 `release`
/// （立刻重新可见）。没 ack 的条目在 [`LEASE_MS`] 之后也会自己回来。
/// 一次领取得到的行。`claim_token` 是这次领取的 ownership proof；
/// ack/release 必须带同一个 token，旧 claimant 不能动新 claimant 的行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimedFrame {
    pub id: i64,
    pub claim_token: String,
    pub frame: Vec<u8>,
}

#[async_trait]
pub trait OfflineStore: Send + Sync + 'static {
    /// 落一条离线帧。`device = Some(id)` 只让该设备领取；`None` 是
    /// any-device 行，任一台设备都能领（路由完全未知时用）。
    async fn enqueue(&self, user: &str, device: Option<&str>, frame: Vec<u8>)
        -> anyhow::Result<()>;

    /// 领取最多 `limit` 条（**不删除**），最老的在前。
    ///
    /// `device = Some(id)` 可领 any-device 行 + 该设备专属行；`None` 只领
    /// any-device 行，不会偷走别的设备的专属补发。
    ///
    /// 已被别人领取且未过期的条目不会被返回——同一用户的两次并发 Hello
    /// 不会重复发同一批。每次领取生成新的 `claim_token`；lease 过期后
    /// 新 claimant 拿到的是新 token，旧 token 的 ack/release 影响 0 行。
    async fn claim(
        &self,
        user: &str,
        device: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ClaimedFrame>>;

    /// 投递成功 → 删掉这一条。`claim_token` 不匹配时什么都不做。
    async fn ack(&self, id: i64, claim_token: &str) -> anyhow::Result<()>;

    /// 投递失败 → 立刻重新可见（不等 lease 到期）。token 不匹配时不动。
    async fn release(&self, id: i64, claim_token: &str) -> anyhow::Result<()>;

    /// 便捷封装：领取全部 any-device 行并立刻 ack（"拿走就不管"的调用方，主要是测试）。
    ///
    /// **不要**在真实投递路径上用它——那正是 #10 的 bug。设备专项行不会
    /// 被它领走，避免测试/工具误删别的设备的补发。
    async fn drain(&self, user: &str) -> anyhow::Result<Vec<Vec<u8>>> {
        let batch = self.claim(user, None, usize::MAX).await?;
        let mut out = Vec::with_capacity(batch.len());
        for claimed in batch {
            self.ack(claimed.id, &claimed.claim_token).await?;
            out.push(claimed.frame);
        }
        Ok(out)
    }

    /// How many frames are waiting (metrics, tests).
    async fn depth(&self, user: &str) -> anyhow::Result<usize>;
}

/// 领取 token：每次 claim 一个，不按行复用。16 字节随机十六进制。
pub(crate) fn claim_token() -> String {
    use rand::RngCore as _;
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

/// 队列里的一条：id 给 ack/release 用，`claimed_until` 是 lease 到期时间（ms）。
///
/// `i64`：SQLite 的 INTEGER 列就是有符号 64 位；rusqlite 0.41 不再给
/// `u64` 实现 `ToSql`，内存表示与磁盘表示统一成一种类型，比较和写入
/// 都不需要 `as` 转换。
struct MemEntry {
    id: i64,
    /// `Some` = 只补发给这台设备；`None` = 任一台设备可领。
    device: Option<String>,
    frame: Vec<u8>,
    claimed_until: i64,
    claim_token: String,
}

/// Per-user FIFO with a cap (oldest dropped beyond cap).
pub struct MemoryOffline {
    inner: AsyncMutex<HashMap<String, VecDeque<MemEntry>>>,
    cap_per_user: usize,
    limits: OfflineLimits,
    total_rows: AtomicUsize,
    total_bytes: AtomicUsize,
    next_id: std::sync::atomic::AtomicI64,
}

impl MemoryOffline {
    pub fn new(cap_per_user: usize) -> Arc<Self> {
        Self::with_limits(cap_per_user, OfflineLimits::default())
    }

    /// 测试与小规模部署可以收紧全局预算；生产走默认值。
    pub fn with_limits(cap_per_user: usize, limits: OfflineLimits) -> Arc<Self> {
        Arc::new(Self {
            inner: AsyncMutex::new(HashMap::new()),
            cap_per_user: cap_per_user.max(1),
            limits,
            total_rows: AtomicUsize::new(0),
            total_bytes: AtomicUsize::new(0),
            next_id: std::sync::atomic::AtomicI64::new(1),
        })
    }
}

#[async_trait]
impl OfflineStore for MemoryOffline {
    async fn enqueue(
        &self,
        user: &str,
        device: Option<&str>,
        frame: Vec<u8>,
    ) -> anyhow::Result<()> {
        let device = device.filter(|d| !d.is_empty());
        let mut m = self.inner.lock().await;
        let rows = self.total_rows.load(Ordering::Relaxed);
        let bytes = self.total_bytes.load(Ordering::Relaxed);
        if rows + 1 > self.limits.max_total_rows
            || bytes.saturating_add(frame.len()) > self.limits.max_total_bytes
        {
            return Err(budget_error(
                rows + 1,
                bytes.saturating_add(frame.len()),
                self.limits,
            ));
        }
        let id = self
            .next_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dq = m.entry(user.to_string()).or_default();
        let mut dropped_rows = 0usize;
        let mut dropped_bytes = 0usize;
        while dq.len() >= self.cap_per_user {
            if let Some(dropped) = dq.pop_front() {
                dropped_rows += 1;
                dropped_bytes = dropped_bytes.saturating_add(dropped.frame.len());
            }
        }
        let added_bytes = frame.len();
        dq.push_back(MemEntry {
            id,
            device: device.map(str::to_string),
            frame,
            claimed_until: 0,
            claim_token: String::new(),
        });
        self.total_rows.fetch_sub(dropped_rows, Ordering::Relaxed);
        self.total_bytes.fetch_sub(dropped_bytes, Ordering::Relaxed);
        self.total_rows.fetch_add(1, Ordering::Relaxed);
        self.total_bytes.fetch_add(added_bytes, Ordering::Relaxed);
        Ok(())
    }

    async fn claim(
        &self,
        user: &str,
        device: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ClaimedFrame>> {
        let now = wxlike_core::types::now_ms() as i64;
        let token = claim_token();
        let device = device.filter(|d| !d.is_empty());
        let mut m = self.inner.lock().await;
        let Some(dq) = m.get_mut(user) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for e in dq.iter_mut() {
            if out.len() >= limit {
                break;
            }
            let for_me =
                e.device.is_none() || device.is_some_and(|d| e.device.as_deref() == Some(d));
            if for_me && e.claimed_until <= now {
                e.claimed_until = now + LEASE_MS;
                e.claim_token = token.clone();
                out.push(ClaimedFrame {
                    id: e.id,
                    claim_token: token.clone(),
                    frame: e.frame.clone(),
                });
            }
        }
        Ok(out)
    }

    async fn ack(&self, id: i64, claim_token: &str) -> anyhow::Result<()> {
        let mut m = self.inner.lock().await;
        for dq in m.values_mut() {
            if let Some(pos) = dq
                .iter()
                .position(|e| e.id == id && e.claim_token == claim_token)
            {
                let Some(removed) = dq.remove(pos) else {
                    break;
                };
                self.total_rows.fetch_sub(1, Ordering::Relaxed);
                self.total_bytes
                    .fetch_sub(removed.frame.len(), Ordering::Relaxed);
                break;
            }
        }
        Ok(())
    }

    async fn release(&self, id: i64, claim_token: &str) -> anyhow::Result<()> {
        let mut m = self.inner.lock().await;
        for dq in m.values_mut() {
            if let Some(e) = dq
                .iter_mut()
                .find(|e| e.id == id && e.claim_token == claim_token)
            {
                e.claimed_until = 0;
                e.claim_token.clear();
                break;
            }
        }
        Ok(())
    }

    async fn depth(&self, user: &str) -> anyhow::Result<usize> {
        Ok(self
            .inner
            .lock()
            .await
            .get(user)
            .map(|dq| dq.len())
            .unwrap_or_default())
    }
}

/// Durable parked inbox, one row per frame.
///
/// 投递用 `claim`（标记 `claimed_until`，不删）→ `ack`（删）/ `release`（立刻可见）。
/// 以前是"事务里读全部 + 删全部再发"，发一半断连就把剩下的丢了（issue #10）。
/// 未 ack 的条目在 [`LEASE_MS`] 后自动重新可见，所以进程被杀也不会吞消息。
#[derive(Clone)]
pub struct SqliteOffline {
    conn: Arc<Mutex<Connection>>,
    cap_per_user: usize,
    limits: OfflineLimits,
    total_rows: Arc<AtomicUsize>,
    total_bytes: Arc<AtomicUsize>,
}

impl SqliteOffline {
    /// `None` uses a temporary on-disk database; `Some(path)` is `WXLIKE_DB`.
    pub fn open(path: Option<&str>, cap_per_user: usize) -> anyhow::Result<Arc<Self>> {
        Self::open_with_limits(path, cap_per_user, OfflineLimits::default())
    }

    /// 打开并应用全局预算；已有库也会按实际行数初始化计数。
    pub fn open_with_limits(
        path: Option<&str>,
        cap_per_user: usize,
        limits: OfflineLimits,
    ) -> anyhow::Result<Arc<Self>> {
        let conn = open_connection(path)?;
        init_schema(&conn)?;
        migrate_claimed_until(&conn)?;
        migrate_device(&conn)?;
        conn.execute(
            "CREATE INDEX IF NOT EXISTS idx_offline_user_device \
             ON offline_inbox(user, device, id)",
            [],
        )?;
        let (rows, bytes): (i64, i64) = conn.query_row(
            "SELECT COUNT(*), COALESCE(SUM(LENGTH(frame)), 0) FROM offline_inbox",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(Arc::new(Self {
            conn: Arc::new(Mutex::new(conn)),
            cap_per_user: cap_per_user.max(1),
            limits,
            total_rows: Arc::new(AtomicUsize::new(
                usize::try_from(rows).unwrap_or(usize::MAX),
            )),
            total_bytes: Arc::new(AtomicUsize::new(
                usize::try_from(bytes).unwrap_or(usize::MAX),
            )),
        }))
    }

    fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 打开配置的库；路径带父目录时先建目录。
fn open_connection(path: Option<&str>) -> anyhow::Result<Connection> {
    let Some(path) = path else {
        return Ok(Connection::open_in_memory()?);
    };
    if let Some(dir) = std::path::Path::new(path).parent() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    Ok(Connection::open(path)?)
}

fn init_schema(conn: &Connection) -> anyhow::Result<()> {
    conn.execute_batch(
        r#"
            PRAGMA journal_mode = WAL;
            PRAGMA busy_timeout = 5000;
            CREATE TABLE IF NOT EXISTS offline_inbox (
                id           INTEGER PRIMARY KEY AUTOINCREMENT,
                user         TEXT NOT NULL,
                -- NULL = 任一台设备可领；否则只有这台设备能领。
                device       TEXT,
                frame        BLOB NOT NULL,
                enqueued_at  INTEGER NOT NULL,
                -- 0 = 未领取；否则是 lease 到期时间（ms）。老库靠下面的
                -- ALTER 补这一列，不能只改 CREATE TABLE（已存在的表不会重建）。
                claimed_until INTEGER NOT NULL DEFAULT 0,
                -- 本次领取的 ownership proof；ack/release 必须匹配，
                -- 防止 lease 过期后的旧 claimant 动新 claimant 的行。
                claim_token  TEXT NOT NULL DEFAULT ''
            );
            CREATE INDEX IF NOT EXISTS idx_offline_user ON offline_inbox(user, id);
            "#,
    )?;
    Ok(())
}

/// 老库迁移：`CREATE TABLE IF NOT EXISTS` 不会给已有表加列。
fn migrate_claimed_until(conn: &Connection) -> anyhow::Result<()> {
    migrate_column(
        conn,
        "claimed_until",
        "ALTER TABLE offline_inbox ADD COLUMN claimed_until INTEGER NOT NULL DEFAULT 0",
    )?;
    migrate_column(
        conn,
        "claim_token",
        "ALTER TABLE offline_inbox ADD COLUMN claim_token TEXT NOT NULL DEFAULT ''",
    )?;
    Ok(())
}

/// H-35：老库的离线行没有设备维度。补成 `NULL`，继续按 any-device 语义
/// 补发；不会把历史行错误地绑定到某个设备。
fn migrate_device(conn: &Connection) -> anyhow::Result<()> {
    migrate_column(
        conn,
        "device",
        "ALTER TABLE offline_inbox ADD COLUMN device TEXT",
    )
}

fn migrate_column(conn: &Connection, name: &str, sql: &str) -> anyhow::Result<()> {
    let exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM pragma_table_info('offline_inbox') WHERE name = ?1",
        params![name],
        |r| r.get(0),
    )?;
    if exists == 0 {
        conn.execute(sql, [])?;
    }
    Ok(())
}

impl SqliteOffline {
    fn enqueue_blocking(
        &self,
        user: &str,
        device: Option<&str>,
        frame: Vec<u8>,
    ) -> anyhow::Result<()> {
        let device = device.filter(|d| !d.is_empty());
        let c = self.c();
        let rows = self.total_rows.load(Ordering::Relaxed);
        let bytes = self.total_bytes.load(Ordering::Relaxed);
        if rows + 1 > self.limits.max_total_rows
            || bytes.saturating_add(frame.len()) > self.limits.max_total_bytes
        {
            return Err(budget_error(
                rows + 1,
                bytes.saturating_add(frame.len()),
                self.limits,
            ));
        }
        let added_bytes = frame.len();
        c.execute(
            "INSERT INTO offline_inbox(user, device, frame, enqueued_at) \
             VALUES(?1, ?2, ?3, ?4)",
            params![user, device, frame, wxlike_core::types::now_ms() as i64],
        )?;
        // trim to the newest `cap` rows for this user
        let mut stmt = c.prepare(
            "DELETE FROM offline_inbox WHERE user = ?1 AND id NOT IN
             (SELECT id FROM offline_inbox WHERE user = ?1 ORDER BY id DESC LIMIT ?2)
             RETURNING LENGTH(frame)",
        )?;
        let removed: Vec<i64> = stmt
            .query_map(params![user, self.cap_per_user as i64], |row| row.get(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let dropped_rows = removed.len();
        let dropped_bytes: usize = removed
            .into_iter()
            .map(|n| usize::try_from(n).unwrap_or(0))
            .sum();
        self.total_rows.fetch_sub(dropped_rows, Ordering::Relaxed);
        self.total_bytes.fetch_sub(dropped_bytes, Ordering::Relaxed);
        self.total_rows.fetch_add(1, Ordering::Relaxed);
        self.total_bytes.fetch_add(added_bytes, Ordering::Relaxed);
        Ok(())
    }

    fn claim_blocking(
        &self,
        user: &str,
        device: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ClaimedFrame>> {
        let now = wxlike_core::types::now_ms() as i64;
        // `usize::MAX`（drain 的便捷封装会传）不能直接塞进 SQLite 的 LIMIT
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let token = claim_token();
        let device = device.filter(|d| !d.is_empty()).unwrap_or("");
        let c = self.c();
        let mut stmt = c.prepare(
            r#"
            UPDATE offline_inbox SET claimed_until = ?3, claim_token = ?4
            WHERE id IN (
                SELECT id FROM offline_inbox
                WHERE user = ?1
                  AND (device IS NULL OR device = ?2)
                  AND claimed_until <= ?5
                ORDER BY id LIMIT ?6
            )
            RETURNING id, frame
            "#,
        )?;
        let rows = stmt
            .query_map(
                params![user, device, now + LEASE_MS, token, now, limit],
                |r| {
                    Ok(ClaimedFrame {
                        id: r.get(0)?,
                        claim_token: token.clone(),
                        frame: r.get(1)?,
                    })
                },
            )?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn ack_blocking(&self, id: i64, claim_token: &str) -> anyhow::Result<()> {
        let c = self.c();
        let removed: Option<i64> = c
            .query_row(
                "DELETE FROM offline_inbox WHERE id = ?1 AND claim_token = ?2
                 RETURNING LENGTH(frame)",
                params![id, claim_token],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(bytes) = removed {
            self.total_rows.fetch_sub(1, Ordering::Relaxed);
            self.total_bytes
                .fetch_sub(usize::try_from(bytes).unwrap_or(0), Ordering::Relaxed);
        }
        Ok(())
    }

    fn release_blocking(&self, id: i64, claim_token: &str) -> anyhow::Result<()> {
        self.c().execute(
            "UPDATE offline_inbox SET claimed_until = 0, claim_token = '' \
             WHERE id = ?1 AND claim_token = ?2",
            params![id, claim_token],
        )?;
        Ok(())
    }

    fn depth_blocking(&self, user: &str) -> anyhow::Result<usize> {
        let n: i64 = self.c().query_row(
            "SELECT COUNT(*) FROM offline_inbox WHERE user = ?1",
            params![user],
            |r| r.get(0),
        )?;
        Ok(n.max(0) as usize)
    }
}

/// 把同步 SQLite 离线队列调用卸到 blocking pool；MqHub 的 Tokio worker 上
/// 不直接做 DB/文件操作（Phase A3）。
async fn run_sqlite_offline_blocking<T, F>(store: SqliteOffline, op: F) -> anyhow::Result<T>
where
    T: Send + 'static,
    F: FnOnce(&SqliteOffline) -> anyhow::Result<T> + Send + 'static,
{
    tokio::task::spawn_blocking(move || op(&store))
        .await
        .map_err(|err| anyhow::anyhow!("offline sqlite blocking task failed: {err}"))?
}

#[async_trait]
impl OfflineStore for SqliteOffline {
    async fn enqueue(
        &self,
        user: &str,
        device: Option<&str>,
        frame: Vec<u8>,
    ) -> anyhow::Result<()> {
        let store = self.clone();
        let user = user.to_owned();
        let device = device.filter(|d| !d.is_empty()).map(str::to_owned);
        run_sqlite_offline_blocking(store, move |store| {
            store.enqueue_blocking(&user, device.as_deref(), frame)
        })
        .await
    }

    async fn claim(
        &self,
        user: &str,
        device: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ClaimedFrame>> {
        let store = self.clone();
        let user = user.to_owned();
        let device = device.filter(|d| !d.is_empty()).map(str::to_owned);
        run_sqlite_offline_blocking(store, move |store| {
            store.claim_blocking(&user, device.as_deref(), limit)
        })
        .await
    }

    async fn ack(&self, id: i64, claim_token: &str) -> anyhow::Result<()> {
        let store = self.clone();
        let claim_token = claim_token.to_owned();
        run_sqlite_offline_blocking(store, move |store| store.ack_blocking(id, &claim_token)).await
    }

    async fn release(&self, id: i64, claim_token: &str) -> anyhow::Result<()> {
        let store = self.clone();
        let claim_token = claim_token.to_owned();
        run_sqlite_offline_blocking(store, move |store| store.release_blocking(id, &claim_token))
            .await
    }

    async fn depth(&self, user: &str) -> anyhow::Result<usize> {
        let store = self.clone();
        let user = user.to_owned();
        run_sqlite_offline_blocking(store, move |store| store.depth_blocking(&user)).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn park_and_drain() {
        let store = MemoryOffline::new(3);
        store.enqueue("bob", None, b"m1".to_vec()).await.unwrap();
        store.enqueue("bob", None, b"m2".to_vec()).await.unwrap();
        assert_eq!(
            store.drain("bob").await.unwrap(),
            vec![b"m1".to_vec(), b"m2".to_vec()]
        );
        assert!(
            store.drain("bob").await.unwrap().is_empty(),
            "drain empties"
        );
    }

    /// issue #10：**claim 不删除，ack 才删除**。
    ///
    /// 旧 `drain` 是"读全部 + 删全部再发"，发一半断连就丢。这里钉住新语义：
    /// 领取后 depth 不变；lease 未过期时不会被重复领取；release 后立刻可见。
    #[tokio::test]
    async fn claim_does_not_delete_until_ack() {
        let store = MemoryOffline::new(10);
        store.enqueue("bob", None, b"m1".to_vec()).await.unwrap();
        store.enqueue("bob", None, b"m2".to_vec()).await.unwrap();

        let first = store.claim("bob", None, 1).await.unwrap();
        assert_eq!(first.len(), 1);
        assert_eq!(
            store.depth("bob").await.unwrap(),
            2,
            "领取之后不能从队列里消失（否则断连就丢了）"
        );

        // lease 未过期：同一条不会被再次领取
        let second = store.claim("bob", None, 10).await.unwrap();
        assert_eq!(second.len(), 1, "只剩第二条可领");
        assert_ne!(second[0].id, first[0].id, "第一条还在 lease 里");

        // ack 掉第一条 → depth 减一
        store.ack(first[0].id, &first[0].claim_token).await.unwrap();
        assert_eq!(store.depth("bob").await.unwrap(), 1);

        // release 第二条 → 立刻重新可见（不用等 30 秒）
        store
            .release(second[0].id, &second[0].claim_token)
            .await
            .unwrap();
        let third = store.claim("bob", None, 10).await.unwrap();
        assert_eq!(third.len(), 1, "release 之后应当立刻能再领");
        assert_eq!(third[0].id, second[0].id);
    }

    /// 同一个语义在 SQLite 上也要成立（生产用的是它）。
    #[tokio::test]
    async fn sqlite_claim_and_release_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-offline-lease-{}-{}",
            std::process::id(),
            wxlike_core::types::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.db");
        let store = SqliteOffline::open(path.to_str(), 10).unwrap();

        for m in ["a", "b", "c"] {
            store
                .enqueue("bob", None, m.as_bytes().to_vec())
                .await
                .unwrap();
        }
        let claimed = store.claim("bob", None, 2).await.unwrap();
        assert_eq!(claimed.len(), 2);
        assert_eq!(store.depth("bob").await.unwrap(), 3, "claim 不删行");

        // 没 ack 的两条在 lease 里，只剩第三条可领
        let third = store.claim("bob", None, 10).await.unwrap();
        assert_eq!(third.len(), 1, "只剩第三条（前两条还在 lease 里）");
        assert!(
            !claimed.iter().any(|c| c.id == third[0].id),
            "已经在 lease 里的条目不该被重复领取"
        );

        store
            .ack(claimed[0].id, &claimed[0].claim_token)
            .await
            .unwrap();
        store
            .release(claimed[1].id, &claimed[1].claim_token)
            .await
            .unwrap();
        assert_eq!(
            store.depth("bob").await.unwrap(),
            2,
            "ack 删一条，release 不删"
        );

        // release 的那条立刻重新可见；第三条仍在 lease 里
        let again = store.claim("bob", None, 10).await.unwrap();
        assert_eq!(again.len(), 1, "只有 release 的那条重新可见");
        assert_eq!(again[0].id, claimed[1].id);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// H-31：lease 过期后新 claimant 拿到新 token；旧 claimant 的 ack/release
    /// 必须影响 0 行，不能删掉/释放别人刚领到的行。
    #[tokio::test]
    async fn stale_claimant_cannot_ack_or_release_the_reclaimed_row() {
        let store = SqliteOffline::open(None, 10).unwrap();
        store.enqueue("bob", None, b"m1".to_vec()).await.unwrap();

        let old = store.claim("bob", None, 1).await.unwrap();
        assert_eq!(old.len(), 1);
        // 模拟 30s lease 到期：直接把这行的 lease 归零，不睡 30 秒。
        store
            .c()
            .execute(
                "UPDATE offline_inbox SET claimed_until = 0 WHERE id = ?1",
                params![old[0].id],
            )
            .unwrap();

        let fresh = store.claim("bob", None, 1).await.unwrap();
        assert_eq!(fresh.len(), 1, "过期行必须能被新 claimant 领到");
        assert_eq!(fresh[0].id, old[0].id);
        assert_ne!(fresh[0].claim_token, old[0].claim_token);

        // 旧 claimant 的 ack/release 都是 no-op
        store.ack(old[0].id, &old[0].claim_token).await.unwrap();
        store.release(old[0].id, &old[0].claim_token).await.unwrap();
        assert_eq!(store.depth("bob").await.unwrap(), 1);
        let still_leased = store.claim("bob", None, 1).await.unwrap();
        assert!(
            still_leased.is_empty(),
            "旧 token 的 release 不能把新 lease 提前放出来"
        );

        // 新 claimant 才能真正退休这一行
        store.ack(fresh[0].id, &fresh[0].claim_token).await.unwrap();
        assert_eq!(store.depth("bob").await.unwrap(), 0);
    }

    #[tokio::test]
    async fn cap_drops_oldest() {
        let store = MemoryOffline::new(2);
        for m in ["a", "b", "c"] {
            store
                .enqueue("u", None, m.as_bytes().to_vec())
                .await
                .unwrap();
        }
        assert_eq!(
            store.drain("u").await.unwrap(),
            vec![b"b".to_vec(), b"c".to_vec()]
        );
    }

    #[tokio::test]
    async fn sqlite_persists_across_reopen() {
        let dir = std::env::temp_dir().join(format!("wxlike-offline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.db");
        let p = path.to_str().unwrap().to_string();

        let first = SqliteOffline::open(Some(&p), 10).unwrap();
        first
            .enqueue("bob", None, b"parked".to_vec())
            .await
            .unwrap();
        assert_eq!(first.depth("bob").await.unwrap(), 1);
        drop(first);

        // a brand new connection to the same file still holds the frame
        let after = SqliteOffline::open(Some(&p), 10).unwrap();
        assert_eq!(after.depth("bob").await.unwrap(), 1);
        assert_eq!(after.drain("bob").await.unwrap(), vec![b"parked".to_vec()]);
        assert_eq!(after.depth("bob").await.unwrap(), 0);

        std::fs::remove_dir_all(&dir).ok();
    }

    #[tokio::test]
    async fn sqlite_cap_keeps_newest() {
        let store = SqliteOffline::open(None, 3).unwrap();
        for i in 0..5u8 {
            store.enqueue("u", None, vec![b'x', i]).await.unwrap();
        }
        let got = store.drain("u").await.unwrap();
        assert_eq!(got.len(), 3, "cap enforced");
        assert_eq!(got[0], vec![b'x', 2], "oldest dropped");
        assert_eq!(got[2], vec![b'x', 4], "newest kept");
        assert!(store.drain("u").await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn sqlite_users_are_isolated() {
        let store = SqliteOffline::open(None, 10).unwrap();
        store.enqueue("alice", None, b"a".to_vec()).await.unwrap();
        store.enqueue("bob", None, b"b".to_vec()).await.unwrap();
        assert_eq!(store.drain("alice").await.unwrap(), vec![b"a".to_vec()]);
        assert_eq!(store.depth("bob").await.unwrap(), 1);
    }

    #[tokio::test]
    async fn memory_global_row_budget_rejects_and_recovers() {
        let store = MemoryOffline::with_limits(
            10,
            OfflineLimits {
                max_total_rows: 2,
                max_total_bytes: usize::MAX,
            },
        );
        store.enqueue("a", None, b"1".to_vec()).await.unwrap();
        store.enqueue("b", None, b"2".to_vec()).await.unwrap();
        let err = store
            .enqueue("c", None, b"3".to_vec())
            .await
            .expect_err("third row exceeds the global budget");
        assert!(err.to_string().contains("budget exceeded"), "{err}");
        assert_eq!(
            store.depth("c").await.unwrap(),
            0,
            "rejected row is not parked"
        );

        // 消费掉已有行后预算释放，新行可以重新入队
        assert_eq!(store.drain("a").await.unwrap(), vec![b"1".to_vec()]);
        store.enqueue("c", None, b"3".to_vec()).await.unwrap();
        assert_eq!(store.depth("c").await.unwrap(), 1);
    }

    #[tokio::test]
    async fn memory_global_byte_budget_counts_every_user() {
        let store = MemoryOffline::with_limits(
            10,
            OfflineLimits {
                max_total_rows: 10,
                max_total_bytes: 4,
            },
        );
        store.enqueue("a", None, b"aa".to_vec()).await.unwrap();
        store.enqueue("b", None, b"bb".to_vec()).await.unwrap();
        let err = store
            .enqueue("c", None, b"cc".to_vec())
            .await
            .expect_err("fifth byte exceeds the global budget");
        assert!(err.to_string().contains("bytes 6/4"), "{err}");
    }

    #[tokio::test]
    async fn sqlite_global_budget_is_enforced_across_users() {
        let store = SqliteOffline::open_with_limits(
            None,
            10,
            OfflineLimits {
                max_total_rows: 2,
                max_total_bytes: 4,
            },
        )
        .unwrap();
        store.enqueue("a", None, b"aa".to_vec()).await.unwrap();
        store.enqueue("b", None, b"bb".to_vec()).await.unwrap();
        let err = store
            .enqueue("c", None, b"cc".to_vec())
            .await
            .expect_err("global caps apply across users");
        assert!(err.to_string().contains("budget exceeded"), "{err}");
        assert_eq!(store.depth("c").await.unwrap(), 0);

        store.drain("a").await.unwrap();
        store.enqueue("c", None, b"cc".to_vec()).await.unwrap();
        assert_eq!(store.depth("c").await.unwrap(), 1);
    }

    /// H-35：设备专项行只能由该设备领取；any-device 行任一台可领。
    #[tokio::test]
    async fn memory_device_rows_are_scoped() {
        let store = MemoryOffline::new(10);
        store
            .enqueue("bob", Some("phone"), b"for-phone".to_vec())
            .await
            .unwrap();
        store
            .enqueue("bob", Some("tablet"), b"for-tablet".to_vec())
            .await
            .unwrap();
        store
            .enqueue("bob", None, b"for-any".to_vec())
            .await
            .unwrap();

        let any = store.claim("bob", None, 10).await.unwrap();
        assert_eq!(any.len(), 1);
        assert_eq!(any[0].frame, b"for-any");

        let phone = store.claim("bob", Some("phone"), 10).await.unwrap();
        assert_eq!(phone.len(), 1, "phone 只能领自己的专项行");
        assert_eq!(phone[0].frame, b"for-phone");

        let tablet = store.claim("bob", Some("tablet"), 10).await.unwrap();
        assert_eq!(tablet.len(), 1, "tablet 只能领自己的专项行");
        assert_eq!(tablet[0].frame, b"for-tablet");

        // ack 一台设备不影响另一台的补发
        store.ack(phone[0].id, &phone[0].claim_token).await.unwrap();
        assert_eq!(store.depth("bob").await.unwrap(), 2);
        store
            .ack(tablet[0].id, &tablet[0].claim_token)
            .await
            .unwrap();
        store.ack(any[0].id, &any[0].claim_token).await.unwrap();
        assert_eq!(store.depth("bob").await.unwrap(), 0);
    }

    /// SQLite 是生产路径：设备维度必须跨重启保留，旧库补列后历史行仍是
    /// any-device，不能被误绑到某台设备。
    #[tokio::test]
    async fn sqlite_device_rows_survive_reopen_and_legacy_rows_stay_any_device() {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-offline-device-{}-{}",
            std::process::id(),
            wxlike_core::types::now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.db");
        let p = path.to_str().unwrap().to_string();

        {
            let store = SqliteOffline::open(Some(&p), 10).unwrap();
            store
                .enqueue("bob", Some("phone"), b"for-phone".to_vec())
                .await
                .unwrap();
            store
                .enqueue("bob", None, b"for-any".to_vec())
                .await
                .unwrap();
        }
        let store = SqliteOffline::open(Some(&p), 10).unwrap();
        let any = store.claim("bob", None, 10).await.unwrap();
        assert_eq!(any.len(), 1, "None 只能领 any-device 行");
        assert_eq!(any[0].frame, b"for-any");
        let phone = store.claim("bob", Some("phone"), 10).await.unwrap();
        assert_eq!(phone.len(), 1, "设备专项行跨重启仍在");
        assert_eq!(phone[0].frame, b"for-phone");
        let tablet = store.claim("bob", Some("tablet"), 10).await.unwrap();
        assert!(tablet.is_empty(), "别的设备不能领 phone 的行");
        store.ack(any[0].id, &any[0].claim_token).await.unwrap();
        store.ack(phone[0].id, &phone[0].claim_token).await.unwrap();

        // 模拟 H-35 之前的库：只有四列，没有 device/claim 列。
        drop(store);
        let legacy_path = dir.join("legacy.db");
        {
            let conn = Connection::open(&legacy_path).unwrap();
            conn.execute_batch(
                r#"
                CREATE TABLE offline_inbox (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    user TEXT NOT NULL,
                    frame BLOB NOT NULL,
                    enqueued_at INTEGER NOT NULL
                );
                INSERT INTO offline_inbox(user, frame, enqueued_at)
                VALUES('legacy', X'6F6C64', 1);
                "#,
            )
            .unwrap();
        }
        let legacy = SqliteOffline::open(Some(legacy_path.to_str().unwrap()), 10).unwrap();
        let device_col: i64 = legacy
            .c()
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('offline_inbox') WHERE name = 'device'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(device_col, 1, "老库已补 device 列");
        let rows = legacy.claim("legacy", None, 10).await.unwrap();
        assert_eq!(rows.len(), 1, "历史行仍是 any-device");
        assert_eq!(rows[0].frame, b"old");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
