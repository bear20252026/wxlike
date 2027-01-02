//! #684 Stage 3B-3d：小程序控制面（apps / grants / installs）的原生 PostgreSQL 仓储。
//!
//! 与 [`crate::mini_mount::MiniService`]（进程内 Mutex + `mini-state.json`）
//! 逐语义对齐，表结构见 M035（根迁移 `migrations/0031_mini_control_plane.sql`）：
//!
//! * **apps 管理**：`mini_apps` 以 `app_id` 为主键，`upsert_app` 走
//!   `INSERT ... ON CONFLICT DO UPDATE` 原子上架/更新；`origins`/`releases`
//!   以 JSON 文本落库（与 M032 `security_device_key.otks` 同口径），仓储侧
//!   serde 序列化/反序列化。
//! * **grants 授予/查询/撤销/过期**：`(user_id, app_id)` 复合主键，重复授予
//!   原子覆盖（scopes/granted_at/expires_at）；查询只返回未过期授权
//!   （`expires_at IS NULL OR expires_at > now`），`expires_at` 为 NULL 表示
//!   永久授权；撤销按 `(user_id, app_id)` 幂等删除（0 行生效不报错）。
//!   另有 `MiniPgStore::sweep_expired_grants` 供运维/测试显式物理清理。
//! * **installs 安装/列表/卸载**：`(user_id, app_id)` 复合主键，安装走
//!   ON CONFLICT 原子 upsert；列表按用户返回 `app_id → version`；卸载在
//!   **同一事务**内删 install 与 grant（对齐 HTTP「卸载同时撤权」语义），
//!   事务提交前失败整体回滚，不会留下「装没了但权还在」的半态。
//! * **用户隔离**：所有 grants/installs 查询都带 `user_id = $1`，用户只能
//!   读写自己的授权与安装；`user_id` 外键指向 M011 `identity_user(user_id)`
//!   `ON DELETE CASCADE`，用户删除时级联清理。
//! * **并发安全**：复合主键 + ON CONFLICT 收敛重复写；卸载事务内两条 DELETE
//!   原子提交；多节点/多任务并发授予同一应用不会产生重复行。
//!
//! ## 异步约束（#684 3B-3d 硬要求）
//!
//! 本模块是**纯 async sqlx 仓储**：server async 路径直接 `.await`，不引入
//! `block_on`、不创建独立 Tokio Runtime、不使用 `spawn_blocking`。
//! SQLite/测试模式的 JSON 实现（[`crate::mini_mount::JsonMiniStore`]）保留，
//! 零回归。

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use sqlx::postgres::PgPool;
use sqlx::Row;

use crate::mini_mount::{MiniApp, MiniGrant, MiniStore};

/// 小程序控制面 PG 仓储（多节点共享、用户隔离、事务一致）。
///
/// `Clone` 廉价（内部是 [`PgPool`] 连接池句柄）；server 组合根以
/// `Arc<MiniPgStore>` 注入 `MiniStore` trait 对象。
#[derive(Clone)]
pub struct MiniPgStore {
    pool: PgPool,
    _shared: Option<wxlike_pg_runtime::SharedPg>,
}

impl MiniPgStore {
    /// 连接 PG 并做一次 `SELECT 1` 探活；迁移由 `scripts/pg_apply_root_migrations.sh`
    /// （M035）与 CI 负责，仓储本身不内嵌迁移 runner（与 `PgOfflineStore` 同风格）。
    pub async fn open(url: &str) -> anyhow::Result<Arc<Self>> {
        let shared = wxlike_pg_runtime::SharedPg::connect(url).await?;
        Ok(Self::from_shared(shared))
    }

    /// 从组合根显式注入的共享句柄构造（同时持有运行时生命周期）。
    pub fn from_shared(shared: wxlike_pg_runtime::SharedPg) -> Arc<Self> {
        let pool = shared.pool().clone();
        Arc::new(Self {
            pool,
            _shared: Some(shared),
        })
    }

    /// 从已有连接池构造（调用方负责持有池所属的共享句柄/运行时）。
    pub fn from_pool(pool: PgPool) -> Arc<Self> {
        Arc::new(Self {
            pool,
            _shared: None,
        })
    }

    /// 连接池句柄（集成测试做直连播种/断言时使用；生产路径不需要）。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// 物理删除已过期授权（`expires_at <= now_ms`），返回删除行数。
    ///
    /// 正常读路径已在 `MiniStore::list_grants` 惰性过滤过期行；本方法供
    /// 后台清扫/运维与集成测试验证过期语义，不参与 HTTP 请求热路径。
    pub async fn sweep_expired_grants(&self, now_ms: i64) -> anyhow::Result<u64> {
        let result = sqlx::query(
            "DELETE FROM mini_grants \
              WHERE expires_at IS NOT NULL AND expires_at <= $1",
        )
        .bind(now_ms)
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected())
    }
}

#[async_trait]
impl MiniStore for MiniPgStore {
    async fn upsert_app(&self, app: MiniApp) -> anyhow::Result<()> {
        let origins = serde_json::to_string(&app.origins)?;
        let releases = serde_json::to_string(&app.releases)?;
        sqlx::query(
            "INSERT INTO mini_apps (app_id, name, icon, description, origins, releases) \
             VALUES ($1, $2, $3, $4, $5, $6) \
             ON CONFLICT (app_id) DO UPDATE SET \
                name = EXCLUDED.name, \
                icon = EXCLUDED.icon, \
                description = EXCLUDED.description, \
                origins = EXCLUDED.origins, \
                releases = EXCLUDED.releases",
        )
        .bind(&app.app_id)
        .bind(&app.name)
        .bind(&app.icon)
        .bind(&app.description)
        .bind(origins)
        .bind(releases)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_apps(&self) -> anyhow::Result<Vec<MiniApp>> {
        let rows = sqlx::query(
            "SELECT app_id, name, icon, description, origins, releases \
               FROM mini_apps ORDER BY app_id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_app).collect()
    }

    async fn get_app(&self, app_id: &str) -> anyhow::Result<Option<MiniApp>> {
        let row = sqlx::query(
            "SELECT app_id, name, icon, description, origins, releases \
               FROM mini_apps WHERE app_id = $1",
        )
        .bind(app_id)
        .fetch_optional(&self.pool)
        .await?;
        match row {
            Some(row) => Ok(Some(row_to_app(&row)?)),
            None => Ok(None),
        }
    }

    async fn list_grants(
        &self,
        user: &str,
        app_id: Option<&str>,
    ) -> anyhow::Result<Vec<MiniGrant>> {
        let now = now_ms();
        let rows = sqlx::query(
            "SELECT app_id, scopes, granted_at, expires_at \
               FROM mini_grants \
              WHERE user_id = $1 \
                AND (expires_at IS NULL OR expires_at > $2) \
                AND ($3::text IS NULL OR app_id = $3) \
              ORDER BY granted_at DESC, app_id ASC",
        )
        .bind(user)
        .bind(now)
        .bind(app_id)
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(row_to_grant).collect()
    }

    async fn grant(&self, user: &str, grant: MiniGrant) -> anyhow::Result<()> {
        let scopes = serde_json::to_string(&grant.scopes)?;
        sqlx::query(
            "INSERT INTO mini_grants (user_id, app_id, scopes, granted_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5) \
             ON CONFLICT (user_id, app_id) DO UPDATE SET \
                scopes = EXCLUDED.scopes, \
                granted_at = EXCLUDED.granted_at, \
                expires_at = EXCLUDED.expires_at",
        )
        .bind(user)
        .bind(&grant.app_id)
        .bind(scopes)
        .bind(grant.granted_at)
        .bind(grant.expires_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn revoke_grant(&self, user: &str, app_id: &str) -> anyhow::Result<()> {
        // 幂等：授权不存在（含重复撤销）时删除 0 行，不报错。
        sqlx::query("DELETE FROM mini_grants WHERE user_id = $1 AND app_id = $2")
            .bind(user)
            .bind(app_id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn install(&self, user: &str, app_id: &str, version: &str) -> anyhow::Result<()> {
        let now = now_ms();
        sqlx::query(
            "INSERT INTO mini_installs (user_id, app_id, version, installed_at) \
             VALUES ($1, $2, $3, $4) \
             ON CONFLICT (user_id, app_id) DO UPDATE SET \
                version = EXCLUDED.version, \
                installed_at = EXCLUDED.installed_at",
        )
        .bind(user)
        .bind(app_id)
        .bind(version)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn list_installs(&self, user: &str) -> anyhow::Result<BTreeMap<String, String>> {
        let rows = sqlx::query(
            "SELECT app_id, version FROM mini_installs WHERE user_id = $1 ORDER BY app_id",
        )
        .bind(user)
        .fetch_all(&self.pool)
        .await?;
        let mut installs = BTreeMap::new();
        for row in &rows {
            let app_id: String = row.try_get("app_id")?;
            let version: String = row.try_get("version")?;
            installs.insert(app_id, version);
        }
        Ok(installs)
    }

    async fn uninstall(&self, user: &str, app_id: &str) -> anyhow::Result<()> {
        // 卸载同时撤权：两条 DELETE 在同一事务内原子提交，失败整体回滚。
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM mini_installs WHERE user_id = $1 AND app_id = $2")
            .bind(user)
            .bind(app_id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM mini_grants WHERE user_id = $1 AND app_id = $2")
            .bind(user)
            .bind(app_id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

/// 把一行 `mini_apps` 映射回契约类型；JSON 文本损坏按错误上抛（不静默吞成空数组）。
fn row_to_app(row: &sqlx::postgres::PgRow) -> anyhow::Result<MiniApp> {
    let origins_text: String = row.try_get("origins")?;
    let releases_text: String = row.try_get("releases")?;
    Ok(MiniApp {
        app_id: row.try_get("app_id")?,
        name: row.try_get("name")?,
        icon: row.try_get("icon")?,
        description: row.try_get("description")?,
        origins: serde_json::from_str(&origins_text)?,
        releases: serde_json::from_str(&releases_text)?,
    })
}

/// 把一行 `mini_grants` 映射回契约类型。
fn row_to_grant(row: &sqlx::postgres::PgRow) -> anyhow::Result<MiniGrant> {
    let scopes_text: String = row.try_get("scopes")?;
    Ok(MiniGrant {
        app_id: row.try_get("app_id")?,
        scopes: serde_json::from_str(&scopes_text)?,
        granted_at: row.try_get("granted_at")?,
        expires_at: row.try_get("expires_at")?,
    })
}

/// 当前毫秒时间戳（与 JSON 实现 `wxlike_core::types::now_ms` 同一时钟口径）。
fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

#[cfg(test)]
mod tests {
    // 生产模块不内嵌 PG 集成测试：env-gated 真实 PG 测试位于
    // `server/tests/postgres_mini_pg.rs`（由 pg_platform_tests.sh server 段自动发现），
    // 避免 wxlike-server 测试目标在无 PG 环境下误连。这里仅保留编译期类型检查。
    #[tokio::test]
    async fn store_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<super::MiniPgStore>();
    }
}
