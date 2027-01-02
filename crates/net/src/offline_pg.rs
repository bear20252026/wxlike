//! #684 3B-3b：离线消息队列（[`OfflineStore`]）的原生 PostgreSQL 实现。
//!
//! 与 [`super::offline::SqliteOffline`] 逐语义对齐（表结构见 M033
//! `schema/proposals/G03/0004_offline_message.sql`）：
//!
//! * **按用户/设备隔离**：`user_id` 精确匹配；`device_id IS NULL` 表示
//!   any-device 行，claim 时 `(device_id IS NULL OR device_id = $device)`，
//!   与 SQLite 的 `(device IS NULL OR device = ?)` 同口径（空串归一化为 NULL）。
//! * **claim/ack/release 队列语义**：claim 用 `FOR UPDATE SKIP LOCKED`
//!   原子认领最老的未租约行并写 30s lease + 随机 token；ack 必须带匹配
//!   token 才删除；release 带匹配 token 才归还租约；token 不匹配一律 0 行
//!   生效（幂等边界，与 SQLite 一致）。
//! * **lease 过期懒回收**：`claimed_until <= now` 的行可被新 claimant 领取，
//!   旧 token 的 ack/release 随后影响 0 行；不做物理 TTL 删除（SQLite 后端
//!   同样没有入队时间 TTL 清扫，过期只体现在租约可重领）。
//! * **全局容量预算 + 每用户容量裁剪**：预算是跨用户的全局口径（SQLite 用
//!   进程内计数器，PG 多节点共享，改为事务内 `COUNT/SUM` 权威计数，并用
//!   `pg_advisory_xact_lock` 串行化预算检查+插入，消除多节点 check-then-act
//!   竞态）；插入后按用户保留最新 `cap_per_user` 行，删除最老行（含已租约行，
//!   与 SQLite 无差别裁剪一致），insert+trim 在同一事务内原子提交。
//! * **序号与分页**：`BIGSERIAL id` 单调递增，claim 子查询 `ORDER BY id LIMIT n`
//!   保证最老优先；返回前在 Rust 侧再按 id 排序（`UPDATE ... RETURNING` 不保证
//!   返回顺序）。
//! * **崩溃恢复**：claim 只改 `claimed_until/claim_token`，进程崩溃后租约到期
//!   自动可重领；已 ack 的行已物理删除，未 ack 的行不丢。
//!
//! ## 异步约束（#684 3B-3b 硬要求）
//!
//! 本模块是**纯 async sqlx 仓储**：server async 路径直接 `.await`，不引入
//! `block_on`、不创建独立 Tokio Runtime、不使用 `spawn_blocking`。
//! [`OfflineStore`] trait 本身已是 `#[async_trait]`，无需新增同步桥。
//! SQLite 后端（[`super::offline::SqliteOffline`]）保留给客户端/测试，零回归。

use std::sync::Arc;

use async_trait::async_trait;
use sqlx::postgres::PgPool;
use sqlx::Row;

use crate::offline::{
    budget_error, claim_token, ClaimedFrame, OfflineLimits, OfflineStore, LEASE_MS,
};

/// 全局离线队列预算检查的事务级 advisory lock key（任意固定 bigint 常量，
/// 仅用于把多节点的「预算计数 → 插入」串行化；与具体业务行无关）。
const OFFLINE_BUDGET_LOCK_KEY: i64 = 0x4f46_4c49_4e45_5442; // "OFLINETB"

/// PG 离线消息队列仓储（多节点共享、崩溃恢复、设备隔离）。
///
/// `Clone` 廉价（内部是 [`PgPool`] 连接池句柄）；server 组合根以
/// `Arc<PgOfflineStore>` 注入 [`crate::offline::OfflineStore`] trait 对象。
#[derive(Clone)]
pub struct PgOfflineStore {
    pool: PgPool,
    _shared: Option<wxlike_pg_runtime::SharedPg>,
    cap_per_user: usize,
    limits: OfflineLimits,
}

impl PgOfflineStore {
    /// 连接 PG 并做一次 `SELECT 1` 探活；迁移由 `scripts/pg_apply_root_migrations.sh`
    /// （M033）与 CI 负责，仓储本身不内嵌迁移 runner（与 `PgMessageStore` 同风格）。
    ///
    /// `cap_per_user` 为每用户保留的最新行数（server 组合根传 5_000，与 SQLite
    /// 装配一致）；预算用默认 [`OfflineLimits`]。
    pub async fn open(url: &str, cap_per_user: usize) -> anyhow::Result<Arc<Self>> {
        Self::open_with_limits(url, cap_per_user, OfflineLimits::default()).await
    }

    /// 同 [`Self::open`]，但显式指定全局容量预算（测试用小预算验证拒绝路径）。
    pub async fn open_with_limits(
        url: &str,
        cap_per_user: usize,
        limits: OfflineLimits,
    ) -> anyhow::Result<Arc<Self>> {
        let shared = wxlike_pg_runtime::SharedPg::connect(url).await?;
        let pool = shared.pool().clone();
        Ok(Arc::new(Self {
            pool,
            _shared: Some(shared),
            cap_per_user: cap_per_user.max(1),
            limits,
        }))
    }

    /// 从组合根显式注入的共享池构造（不新建池/runtime）。
    pub fn from_pool(pool: PgPool, cap_per_user: usize, limits: OfflineLimits) -> Arc<Self> {
        Arc::new(Self {
            pool,
            _shared: None,
            cap_per_user: cap_per_user.max(1),
            limits,
        })
    }

    /// 连接池句柄（集成测试做直连播种/断言时使用；生产路径不需要）。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

#[async_trait]
impl OfflineStore for PgOfflineStore {
    async fn enqueue(
        &self,
        user: &str,
        device: Option<&str>,
        frame: Vec<u8>,
    ) -> anyhow::Result<()> {
        // 空串设备归一化为 NULL（与 SQLite `device.filter(non-empty)` 一致）。
        let device = device.filter(|d| !d.is_empty());
        let now = now_ms();

        // 预算检查 + 插入 + 每用户裁剪在同一事务内原子提交。advisory xact lock
        // 把多节点的全局预算 check-then-insert 串行化（SQLite 进程内 Mutex 的
        // 多节点等价物）；锁随事务提交/回滚自动释放。
        let mut tx = self.pool.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock($1)")
            .bind(OFFLINE_BUDGET_LOCK_KEY)
            .execute(&mut *tx)
            .await?;

        let (rows, bytes): (i64, i64) = sqlx::query_as(
            "SELECT COUNT(*), COALESCE(SUM(octet_length(frame)), 0)::BIGINT \
               FROM offline_message",
        )
        .fetch_one(&mut *tx)
        .await?;
        let rows = usize::try_from(rows).unwrap_or(usize::MAX);
        let bytes = usize::try_from(bytes).unwrap_or(usize::MAX);
        let next_bytes = bytes.saturating_add(frame.len());
        if rows + 1 > self.limits.max_total_rows || next_bytes > self.limits.max_total_bytes {
            // 提前 return 会 drop tx 并回滚（含 advisory lock），不会留下半行。
            return Err(budget_error(rows + 1, next_bytes, self.limits));
        }

        sqlx::query(
            "INSERT INTO offline_message (user_id, device_id, frame, enqueued_at) \
             VALUES ($1, $2, $3, $4)",
        )
        .bind(user)
        .bind(device)
        .bind(&frame)
        .bind(now)
        .execute(&mut *tx)
        .await?;

        // 每用户容量裁剪：保留最新 cap_per_user 行，删除更老的行。与 SQLite 一致，
        // 裁剪不区分租约状态（已 claim 未 ack 的老行同样可能被裁掉）。
        sqlx::query(
            "DELETE FROM offline_message \
              WHERE user_id = $1 \
                AND id NOT IN (SELECT id FROM offline_message \
                                WHERE user_id = $1 ORDER BY id DESC LIMIT $2)",
        )
        .bind(user)
        .bind(self.cap_per_user as i64)
        .execute(&mut *tx)
        .await?;

        tx.commit().await?;
        Ok(())
    }

    async fn claim(
        &self,
        user: &str,
        device: Option<&str>,
        limit: usize,
    ) -> anyhow::Result<Vec<ClaimedFrame>> {
        let device = device.filter(|d| !d.is_empty()).unwrap_or_default();
        let now = now_ms();
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let token = claim_token();

        // 原子认领：子查询先 `FOR UPDATE SKIP LOCKED` 选出最老的可领行，
        // 外层 UPDATE 写 lease/token。并发 claim（多节点/多任务）时，被其他
        // 事务锁住的行会被跳过，因此同一行不会被两个 claimant 重复拿到。
        // 条件 `claimed_until <= now` 同时覆盖「从未领取(0)」与「租约过期」。
        let rows = sqlx::query(
            "UPDATE offline_message \
                SET claimed_until = $5, claim_token = $6 \
              WHERE id IN ( \
                    SELECT id FROM offline_message \
                     WHERE user_id = $1 \
                       AND (device_id IS NULL OR device_id = $2) \
                       AND claimed_until <= $3 \
                     ORDER BY id \
                     LIMIT $4 \
                     FOR UPDATE SKIP LOCKED \
              ) \
              RETURNING id, frame",
        )
        .bind(user)
        .bind(device)
        .bind(now)
        .bind(limit)
        .bind(now + LEASE_MS)
        .bind(&token)
        .fetch_all(&self.pool)
        .await?;

        // RETURNING 不保证顺序；按 id 升序还原 FIFO（与 SQLite ORDER BY id 一致）。
        let mut claimed: Vec<ClaimedFrame> = rows
            .iter()
            .map(|row| ClaimedFrame {
                id: row.get::<i64, _>("id"),
                claim_token: token.clone(),
                frame: row.get::<Vec<u8>, _>("frame"),
            })
            .collect();
        claimed.sort_by_key(|f| f.id);
        Ok(claimed)
    }

    async fn ack(&self, id: i64, claim_token: &str) -> anyhow::Result<()> {
        // token 不匹配（含重复 ack / 旧 claimant）时删除 0 行，幂等无错误。
        sqlx::query(
            "DELETE FROM offline_message \
              WHERE id = $1 AND claim_token = $2",
        )
        .bind(id)
        .bind(claim_token)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn release(&self, id: i64, claim_token: &str) -> anyhow::Result<()> {
        // 仅持有当前 token 的 claimant 可归还；错误/过期 token 影响 0 行。
        sqlx::query(
            "UPDATE offline_message \
                SET claimed_until = 0, claim_token = '' \
              WHERE id = $1 AND claim_token = $2",
        )
        .bind(id)
        .bind(claim_token)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn depth(&self, user: &str) -> anyhow::Result<usize> {
        // 与 SQLite 一致：depth 统计该用户全部行（含已 claim 未 ack 的租约行）。
        let (count,): (i64,) =
            sqlx::query_as("SELECT COUNT(*) FROM offline_message WHERE user_id = $1")
                .bind(user)
                .fetch_one(&self.pool)
                .await?;
        Ok(count.max(0) as usize)
    }
}

/// 当前毫秒时间戳（与 [`super::offline::SqliteOffline`] 同一时钟口径）。
fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

#[cfg(test)]
mod tests {
    // 生产模块不内嵌 PG 集成测试：env-gated 真实 PG 测试位于
    // `server/tests/postgres_offline_pg.rs`（由 pg_platform_tests.sh 自动发现），
    // 避免 wxlike-net 测试目标在无 PG 环境下误连。这里仅保留编译期类型检查。
    #[test]
    fn store_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<super::PgOfflineStore>();
    }
}
