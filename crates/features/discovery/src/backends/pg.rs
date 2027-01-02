//! discovery 持久事实的 PG 实现（#684 3B-3f，迁移 M038）。
//!
//! 同一份 [`PgDiscoveryFactStore`] 同时实现 [`DiscoveryFactStore`]（opt-in/
//! blocklist/reports）与 [`ContactCardStore`]（联系人名片），server 组合根可把
//! 一个 `Arc` 分别 coerce 成两个 trait 对象。临时态（presence/shake/nonce/location）
//! 不在此实现，走 Redis。

use async_trait::async_trait;
use sqlx::postgres::PgPool;
use sqlx::Row;

use crate::contact_qr::{ContactCardRecord, ContactCardStore};
use crate::error::{DiscoveryError, Result};
use crate::geo::{DiscoveryFactStore, ReportRecord};

/// discovery 持久事实 PG 仓储。
#[derive(Clone)]
pub struct PgDiscoveryFactStore {
    pool: PgPool,
    _shared: Option<wxlike_pg_runtime::SharedPg>,
}

impl PgDiscoveryFactStore {
    /// 连接 PG 并幂等建表（与 M038 迁移同构；CI 已由 pg_apply_root_migrations.sh 应用，
    /// 这里的 `CREATE TABLE IF NOT EXISTS` 让 env-gated 集成测试与本地 dev 可自举）。
    pub async fn open(url: &str) -> Result<Self> {
        let shared = wxlike_pg_runtime::SharedPg::connect(url)
            .await
            .map_err(|_| DiscoveryError::DependencyUnavailable)?;
        let pool = shared.pool().clone();
        let store = Self {
            pool,
            _shared: Some(shared),
        };
        store.ensure_schema().await?;
        Ok(store)
    }

    /// 复用既有连接池（server 组合根共享 `PgPool`，避免重复连接）。
    pub fn from_pool(pool: PgPool) -> Self {
        Self {
            pool,
            _shared: None,
        }
    }

    /// 组合根显式注入共享池，并幂等校验/补齐 discovery 表（与 [`Self::open`] 同语义）。
    pub async fn from_shared(shared: wxlike_pg_runtime::SharedPg) -> Result<Self> {
        let pool = shared.pool().clone();
        let store = Self {
            pool,
            _shared: Some(shared),
        };
        store.ensure_schema().await?;
        Ok(store)
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    async fn ensure_schema(&self) -> Result<()> {
        // sqlx 扩展协议不允许一条 query 字符串里放多条语句，逐条幂等执行。
        const STATEMENTS: &[&str] = &[
            r#"CREATE TABLE IF NOT EXISTS public.discovery_opt_in (
                user_id       TEXT    PRIMARY KEY REFERENCES public.identity_user(user_id) ON DELETE CASCADE,
                enabled       BOOLEAN NOT NULL DEFAULT TRUE,
                updated_at_ms BIGINT  NOT NULL
            )"#,
            r#"CREATE TABLE IF NOT EXISTS public.discovery_blocklist (
                actor         TEXT   NOT NULL REFERENCES public.identity_user(user_id) ON DELETE CASCADE,
                target        TEXT   NOT NULL REFERENCES public.identity_user(user_id) ON DELETE CASCADE,
                created_at_ms BIGINT NOT NULL,
                PRIMARY KEY (actor, target)
            )"#,
            "CREATE INDEX IF NOT EXISTS idx_discovery_blocklist_target \
             ON public.discovery_blocklist (target, actor)",
            r#"CREATE TABLE IF NOT EXISTS public.discovery_geo_reports (
                report_id      BIGSERIAL PRIMARY KEY,
                reporter       TEXT   NOT NULL,
                target         TEXT   NOT NULL,
                reason         TEXT   NOT NULL,
                reported_at_ms BIGINT NOT NULL
            )"#,
            "CREATE INDEX IF NOT EXISTS idx_discovery_geo_reports_target \
             ON public.discovery_geo_reports (target, reported_at_ms DESC)",
            "CREATE INDEX IF NOT EXISTS idx_discovery_geo_reports_reporter \
             ON public.discovery_geo_reports (reporter, reported_at_ms DESC)",
            r#"CREATE TABLE IF NOT EXISTS public.discovery_contact_cards (
                record_key     TEXT   PRIMARY KEY,
                card_id        TEXT   NOT NULL,
                user_id        TEXT   NOT NULL REFERENCES public.identity_user(user_id) ON DELETE CASCADE,
                expires_at_ms  BIGINT NOT NULL,
                revoked        BOOLEAN NOT NULL DEFAULT FALSE,
                created_at_ms  BIGINT NOT NULL
            )"#,
            "CREATE INDEX IF NOT EXISTS idx_discovery_contact_cards_user \
             ON public.discovery_contact_cards (user_id, revoked, expires_at_ms)",
        ];
        for statement in STATEMENTS {
            sqlx::query(*statement)
                .execute(&self.pool)
                .await
                .map_err(|_| DiscoveryError::DependencyUnavailable)?;
        }
        Ok(())
    }
}

fn db_err() -> DiscoveryError {
    DiscoveryError::DependencyUnavailable
}

#[async_trait]
impl DiscoveryFactStore for PgDiscoveryFactStore {
    async fn set_opt_in(&self, user: &str, enabled: bool, updated_at_ms: i64) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO public.discovery_opt_in (user_id, enabled, updated_at_ms)
            VALUES ($1, $2, $3)
            ON CONFLICT (user_id) DO UPDATE
              SET enabled = EXCLUDED.enabled, updated_at_ms = EXCLUDED.updated_at_ms
            "#,
        )
        .bind(user)
        .bind(enabled)
        .bind(updated_at_ms)
        .execute(&self.pool)
        .await
        .map_err(|_| db_err())?;
        Ok(())
    }

    async fn is_opted_in(&self, user: &str) -> Result<bool> {
        let row = sqlx::query("SELECT enabled FROM public.discovery_opt_in WHERE user_id = $1")
            .bind(user)
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| db_err())?;
        Ok(row
            .map(|r| r.try_get::<bool, _>(0).unwrap_or(false))
            .unwrap_or(false))
    }

    async fn block_add(&self, actor: &str, target: &str, created_at_ms: i64) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO public.discovery_blocklist (actor, target, created_at_ms)
            VALUES ($1, $2, $3)
            ON CONFLICT (actor, target) DO UPDATE
              SET created_at_ms = EXCLUDED.created_at_ms
            "#,
        )
        .bind(actor)
        .bind(target)
        .bind(created_at_ms)
        .execute(&self.pool)
        .await
        .map_err(|_| db_err())?;
        Ok(())
    }

    async fn block_remove(&self, actor: &str, target: &str) -> Result<()> {
        sqlx::query("DELETE FROM public.discovery_blocklist WHERE actor = $1 AND target = $2")
            .bind(actor)
            .bind(target)
            .execute(&self.pool)
            .await
            .map_err(|_| db_err())?;
        Ok(())
    }

    async fn block_list(&self) -> Result<Vec<(String, String)>> {
        let rows = sqlx::query("SELECT actor, target FROM public.discovery_blocklist")
            .fetch_all(&self.pool)
            .await
            .map_err(|_| db_err())?;
        Ok(rows
            .into_iter()
            .map(|r| {
                (
                    r.try_get::<String, _>(0).unwrap_or_default(),
                    r.try_get::<String, _>(1).unwrap_or_default(),
                )
            })
            .collect())
    }

    async fn report_add(&self, record: ReportRecord) -> Result<ReportRecord> {
        sqlx::query(
            r#"
            INSERT INTO public.discovery_geo_reports
                (reporter, target, reason, reported_at_ms)
            VALUES ($1, $2, $3, $4)
            "#,
        )
        .bind(&record.reporter)
        .bind(&record.target)
        .bind(&record.reason)
        .bind(record.reported_at_ms)
        .execute(&self.pool)
        .await
        .map_err(|_| db_err())?;
        Ok(record)
    }

    async fn reports_for(&self, target: &str) -> Result<Vec<ReportRecord>> {
        let rows = sqlx::query(
            r#"
            SELECT reporter, target, reason, reported_at_ms
              FROM public.discovery_geo_reports
             WHERE target = $1
             ORDER BY reported_at_ms DESC
            "#,
        )
        .bind(target)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| db_err())?;
        Ok(rows
            .into_iter()
            .map(|r| ReportRecord {
                reporter: r.try_get::<String, _>(0).unwrap_or_default(),
                target: r.try_get::<String, _>(1).unwrap_or_default(),
                reason: r.try_get::<String, _>(2).unwrap_or_default(),
                reported_at_ms: r.try_get::<i64, _>(3).unwrap_or(0),
            })
            .collect())
    }
}

#[async_trait]
impl ContactCardStore for PgDiscoveryFactStore {
    async fn card_put(&self, record_key: &str, card: ContactCardRecord) -> Result<()> {
        sqlx::query(
            r#"
            INSERT INTO public.discovery_contact_cards
                (record_key, card_id, user_id, expires_at_ms, revoked, created_at_ms)
            VALUES ($1, $2, $3, $4, $5, $6)
            ON CONFLICT (record_key) DO UPDATE SET
                card_id = EXCLUDED.card_id,
                user_id = EXCLUDED.user_id,
                expires_at_ms = EXCLUDED.expires_at_ms,
                revoked = EXCLUDED.revoked,
                created_at_ms = EXCLUDED.created_at_ms
            "#,
        )
        .bind(record_key)
        .bind(&card.card_id)
        .bind(&card.user_id)
        .bind(card.expires_at_ms)
        .bind(card.revoked)
        .bind(card.created_at_ms)
        .execute(&self.pool)
        .await
        .map_err(|_| db_err())?;
        Ok(())
    }

    async fn card_get(&self, record_key: &str) -> Result<Option<ContactCardRecord>> {
        let row = sqlx::query(
            r#"
            SELECT card_id, user_id, expires_at_ms, revoked, created_at_ms
              FROM public.discovery_contact_cards
             WHERE record_key = $1
            "#,
        )
        .bind(record_key)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| db_err())?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(ContactCardRecord {
            card_id: row.try_get::<String, _>(0).unwrap_or_default(),
            user_id: row.try_get::<String, _>(1).unwrap_or_default(),
            expires_at_ms: row.try_get::<i64, _>(2).unwrap_or(0),
            revoked: row.try_get::<bool, _>(3).unwrap_or(false),
            created_at_ms: row.try_get::<i64, _>(4).unwrap_or(0),
        }))
    }

    async fn cards_by_user(&self, user_id: &str) -> Result<Vec<(String, ContactCardRecord)>> {
        let rows = sqlx::query(
            r#"
            SELECT record_key, card_id, user_id, expires_at_ms, revoked, created_at_ms
              FROM public.discovery_contact_cards
             WHERE user_id = $1
            "#,
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| db_err())?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let key = r.try_get::<String, _>(0).unwrap_or_default();
                let card = ContactCardRecord {
                    card_id: r.try_get::<String, _>(1).unwrap_or_default(),
                    user_id: r.try_get::<String, _>(2).unwrap_or_default(),
                    expires_at_ms: r.try_get::<i64, _>(3).unwrap_or(0),
                    revoked: r.try_get::<bool, _>(4).unwrap_or(false),
                    created_at_ms: r.try_get::<i64, _>(5).unwrap_or(0),
                };
                (key, card)
            })
            .collect())
    }

    async fn card_revoke(&self, record_key: &str) -> Result<()> {
        sqlx::query(
            "UPDATE public.discovery_contact_cards SET revoked = TRUE WHERE record_key = $1",
        )
        .bind(record_key)
        .execute(&self.pool)
        .await
        .map_err(|_| db_err())?;
        Ok(())
    }
}
