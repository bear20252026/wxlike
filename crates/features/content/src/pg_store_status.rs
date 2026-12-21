//! PG 状态（status）仓储方法（#682 PR2.5 §9.3①②）：手动清除审计 + 到期批量 sweep。
//!
//! 从 `pg_store.rs` 拆出以满足单文件 ≤1200 行硬巨石红线；跨模块 `impl PgContentStore`
//! 经 [`PgContentStore::pool`] 访问连接池。

use sqlx::postgres::PgConnection;
use sqlx::Row;

use crate::favorites::PgFavoritesStore;
use crate::pg_store::{PgContentStore, PgResult};

impl PgContentStore {
    /// 手动清除状态（仅 owner，state=cleared + cleared_at）。
    ///
    /// §9.3②：与到期 sweep 不同，**手动清除不撤销对象收藏**（保留用户主动收藏的引用，
    /// 仅把状态置 cleared）；但必须在同一事务内补写 `status_audit(action='clear',
    /// reason='manual')` 留痕。无 active 行返回 `Ok(false)`（不写审计）。
    pub async fn clear_status(&self, owner_id: &str, status_id: &str) -> PgResult<bool> {
        let now = crate::now_ms_global();
        let mut tx = self.pool().begin().await?;
        let affected = sqlx::query(
            "UPDATE content.statuses SET state='cleared', cleared_at=$1 \
             WHERE id=$2 AND owner_id=$3 AND state='active'",
        )
        .bind(now)
        .bind(status_id)
        .bind(owner_id)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if affected == 0 {
            tx.rollback().await?;
            return Ok(false);
        }
        sqlx::query(
            "INSERT INTO content.status_audit (id,status_id,owner_id,action,reason,at_ms) \
             VALUES ($1,$2,$3,'clear','manual',$4)",
        )
        .bind(crate::new_id("aud"))
        .bind(status_id)
        .bind(owner_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// 到期状态批量 sweep（§9.3①）：自动提交事务版本，返回 swept 数量。
    pub async fn sweep_expired_statuses(&self, now_ms: i64) -> PgResult<u64> {
        let mut tx = self.pool().begin().await?;
        let swept = Self::sweep_expired_statuses_in_tx(&mut tx, now_ms).await?;
        tx.commit().await?;
        Ok(swept)
    }

    /// 到期 sweep 事务原语（调用方持有事务，便于测试回滚）。
    ///
    /// 在**同一 PG 事务**内对每条 `state='active' AND expires_at<=now` 的状态：
    /// 1. `SELECT ... FOR UPDATE` 锁定；2. 置 `state='expired'`；3. 写
    /// `status_audit(action='expire', reason='ttl_24h')`；4. 经
    /// [`PgFavoritesStore::revoke_object_favorites_in_tx`] 撤销 `kind='status'` 对象收藏。
    /// 任一步失败整体回滚（回滚后状态仍 active、审计与收藏均恢复）。
    pub async fn sweep_expired_statuses_in_tx(
        conn: &mut PgConnection,
        now_ms: i64,
    ) -> PgResult<u64> {
        let expired = sqlx::query(
            "SELECT id, owner_id FROM content.statuses \
             WHERE state='active' AND expires_at <= $1 FOR UPDATE",
        )
        .bind(now_ms)
        .fetch_all(&mut *conn)
        .await?;
        let mut swept = 0u64;
        for row in &expired {
            let status_id: String = row.try_get("id")?;
            let owner_id: String = row.try_get("owner_id")?;
            sqlx::query("UPDATE content.statuses SET state='expired' WHERE id=$1")
                .bind(&status_id)
                .execute(&mut *conn)
                .await?;
            sqlx::query(
                "INSERT INTO content.status_audit (id,status_id,owner_id,action,reason,at_ms) \
                 VALUES ($1,$2,$3,'expire','ttl_24h',$4)",
            )
            .bind(crate::new_id("aud"))
            .bind(&status_id)
            .bind(&owner_id)
            .bind(now_ms)
            .execute(&mut *conn)
            .await?;
            // 同事务撤 kind='status' 对象收藏（source_kind='object'）；失败 `?` 回滚整批。
            PgFavoritesStore::revoke_object_favorites_in_tx(
                &mut *conn, "", "object", "status", &status_id,
            )
            .await?;
            swept += 1;
        }
        Ok(swept)
    }
}
