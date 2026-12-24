//! 身份域原生 PostgreSQL 持久化端口与仓储（#684 3B-5）。
//!
//! 本模块把 devices 推送注册、prekey_bundles 预密钥包、captcha 挑战码、
//! recovery_codes 恢复码四张表的读写从 platform 的同步 `StorageConnection`/
//! `StorageDialect` 双后端 SQL 迁出，改为原生 async sqlx：
//!
//! * [`IdentityStorePort`]：`#[async_trait]` 表达的持久化端口，server 组合根把
//!   `Arc<dyn IdentityStorePort>` 注入身份挂载；业务编排只依赖该 trait，不碰驱动。
//! * [`PgIdentityStore`]：共享 `sqlx::PgPool` 的原生 async 实现。内部不建 tokio
//!   runtime、不 `block_on`、不 `spawn_blocking`，事务在 sqlx `Transaction` 上完成。
//!
//! 旧的 SQLite 同步仓储不再作为生产第二实现；SQLite 相关 fixture 只保留在
//! `#[cfg(test)]` 边界。PG 测试经 `WXLIKE_TEST_PG_URL` env-gated 连真实库。

use async_trait::async_trait;
use sqlx::postgres::{PgPool, PgRow};
use sqlx::Row as _;

/// 身份域 PG 仓储错误。只携带类别，不泄露凭据/令牌/验证码明文。
#[derive(Debug, thiserror::Error)]
pub enum IdentityPgError {
    /// 连接、约束、SQL 等访问失败。
    #[error("postgres identity store failure: {0}")]
    Sql(#[from] sqlx::Error),
    /// OTK JSON 编解码失败（存储损坏或不兼容格式）。
    #[error("identity store json failure: {0}")]
    Json(#[from] serde_json::Error),
}

/// 身份域 PG 仓储结果别名。
pub type IdentityPgResult<T> = Result<T, IdentityPgError>;

/// 推送注册行（含明文 token，不得直接进 HTTP 响应）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRow {
    pub platform: String,
    pub device_token: String,
    pub last_seen: i64,
}

/// 预密钥包行（OTK 为序列化后的 JSON 串，由编排层解析）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRow {
    pub identity: String,
    pub identity_signing: String,
    pub signature: String,
    pub otks: String,
}

/// 一次性挑战码行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptchaRow {
    pub answer_hash: String,
    pub expires_at: i64,
    pub used: i64,
}

/// 恢复码行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryRow {
    pub code_hash: String,
    pub created_at: i64,
    pub used_at: Option<i64>,
}

/// 一次成功认领弹出的单把一次性密钥（空 = 键包已耗尽）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyClaim {
    pub identity: String,
    pub identity_signing: String,
    pub signature: String,
    pub one_time_key: Option<(String, String)>,
}

/// 身份域持久化端口：编排层只依赖本 trait，不直接持有 `PgPool`/连接。
///
/// 所有方法都是原生 async；实现侧负责事务边界与行锁，调用方在 `.await` 之间
/// 不持有任何同步连接锁。
#[async_trait]
pub trait IdentityStorePort: Send + Sync {
    /// 读取某用户在某平台的推送 token；`None` = 未注册。
    async fn device_token(&self, user_id: &str, platform: &str)
        -> IdentityPgResult<Option<String>>;

    /// UPSERT 推送注册行，返回被替换的旧 token（`None` = 新注册）。
    async fn upsert_device(
        &self,
        user_id: &str,
        platform: &str,
        device_token: &str,
        now: i64,
    ) -> IdentityPgResult<Option<String>>;

    /// 列出某用户全部推送注册行（按 `last_seen` 倒序）。
    async fn list_devices(&self, user_id: &str) -> IdentityPgResult<Vec<DeviceRow>>;

    /// 删除某用户在某平台的推送注册行，返回删除行数。
    async fn delete_device(&self, user_id: &str, platform: &str) -> IdentityPgResult<usize>;

    /// 写入/覆盖一份预密钥包。
    async fn upsert_bundle(
        &self,
        user: &str,
        identity: &str,
        identity_signing: &str,
        signature: &str,
        otks: &str,
        now: i64,
    ) -> IdentityPgResult<()>;

    /// 读取某用户身份公钥（秘密聊天安全码用，不消费一次性密钥）。
    async fn identity_for(&self, user: &str) -> IdentityPgResult<Option<String>>;

    /// 读取某用户整份预密钥包（不消费一次性密钥）。
    async fn bundle_row(&self, user: &str) -> IdentityPgResult<Option<BundleRow>>;

    /// 事务内认领一把一次性密钥：`SELECT ... FOR UPDATE` 锁行 → 弹出最后一把
    /// OTK → 回写剩余 OTK → 提交。并发认领串行化，同一把 OTK 不会发给两个调用方。
    ///
    /// `None` = 该用户没有键包；`Some` 内 `one_time_key = None` = 键包已耗尽。
    async fn claim_pop(&self, user: &str) -> IdentityPgResult<Option<KeyClaim>>;

    /// 回写剩余 OTK 串与更新时间（认领路径的补写，通常由 [`Self::claim_pop`] 内部完成）。
    async fn update_otks(&self, user: &str, otks: &str, now: i64) -> IdentityPgResult<()>;

    /// 插入一条一次性挑战码。
    async fn insert_captcha(
        &self,
        id: &str,
        answer_hash: &str,
        now: i64,
        expires_at: i64,
    ) -> IdentityPgResult<()>;

    /// 读取挑战码行；`None` = 不存在。
    async fn captcha_row(&self, id: &str) -> IdentityPgResult<Option<CaptchaRow>>;

    /// 原子消费挑战码：仅当 `used = 0` 时置 1，返回是否真正消费成功。
    async fn consume_captcha(&self, id: &str) -> IdentityPgResult<bool>;

    /// UPSERT 恢复码（重签清空 `used_at`）。
    async fn upsert_recovery_code(
        &self,
        user: &str,
        code_hash: &str,
        now: i64,
    ) -> IdentityPgResult<()>;

    /// 读取恢复码行；`None` = 未签发。
    async fn recovery_row(&self, user: &str) -> IdentityPgResult<Option<RecoveryRow>>;

    /// 更新用户密码哈希（PG `users` 视图，经 INSTEAD OF 触发器落 `identity_user`）。
    async fn update_password(&self, user: &str, phc: &str) -> IdentityPgResult<()>;

    /// 删除某用户全部会话行（PG `sessions` 视图，触发器级联清理侧车）。
    async fn delete_sessions(&self, user: &str) -> IdentityPgResult<()>;

    /// 原子占用恢复码：仅当 `used_at IS NULL` 时置位，返回是否占用成功。
    async fn mark_recovery_used(&self, user: &str, now: i64) -> IdentityPgResult<bool>;

    /// 读取恢复码占用时间；`Some(None)` = 已签发未占用，`None` = 未签发。
    async fn recovery_used_at(&self, user: &str) -> IdentityPgResult<Option<Option<i64>>>;
}

/// 共享 `sqlx::PgPool` 的原生 async PG 仓储。`Clone` 廉价（内部 `PgPool` 为引用计数）。
#[derive(Clone)]
pub struct PgIdentityStore {
    pool: PgPool,
}

impl PgIdentityStore {
    /// 从已有连接池构造（server 组合根注入，避免重复建池）。
    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    /// 自建连接池并 `SELECT 1` 探活。`url` 为 sqlx 风格 DSN。
    pub async fn open(url: &str) -> IdentityPgResult<Self> {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(8)
            .connect(url)
            .await?;
        sqlx::query("SELECT 1").execute(&pool).await?;
        Ok(Self { pool })
    }

    /// 暴露底层池，供测试做断言与清理。
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

fn device_row(r: &PgRow) -> sqlx::Result<DeviceRow> {
    Ok(DeviceRow {
        platform: r.try_get(0)?,
        device_token: r.try_get(1)?,
        last_seen: r.try_get(2)?,
    })
}

fn bundle_row(r: &PgRow) -> sqlx::Result<BundleRow> {
    Ok(BundleRow {
        identity: r.try_get(0)?,
        identity_signing: r.try_get(1)?,
        signature: r.try_get(2)?,
        otks: r.try_get(3)?,
    })
}

/// 解析 OTK JSON 串为 `(key, signature)` 对；坏 JSON 按存储损坏返回。
fn parse_pairs(otks: &str) -> IdentityPgResult<Vec<(String, String)>> {
    let raw: Vec<serde_json::Value> = serde_json::from_str(otks)?;
    let pairs = raw
        .into_iter()
        .map(|v| match v {
            serde_json::Value::Array(pair) => (
                pair.first()
                    .and_then(|x| x.as_str())
                    .unwrap_or_default()
                    .to_string(),
                pair.get(1)
                    .and_then(|x| x.as_str())
                    .unwrap_or_default()
                    .to_string(),
            ),
            serde_json::Value::String(key) => (key, String::new()),
            _ => (String::new(), String::new()),
        })
        .collect();
    Ok(pairs)
}

#[async_trait]
impl IdentityStorePort for PgIdentityStore {
    async fn device_token(
        &self,
        user_id: &str,
        platform: &str,
    ) -> IdentityPgResult<Option<String>> {
        let row =
            sqlx::query("SELECT device_token FROM devices WHERE user_id = $1 AND platform = $2")
                .bind(user_id)
                .bind(platform)
                .fetch_optional(&self.pool)
                .await?;
        Ok(match row {
            Some(r) => Some(r.try_get(0)?),
            None => None,
        })
    }

    async fn upsert_device(
        &self,
        user_id: &str,
        platform: &str,
        device_token: &str,
        now: i64,
    ) -> IdentityPgResult<Option<String>> {
        let existing = self.device_token(user_id, platform).await?;
        sqlx::query(
            "INSERT INTO devices(user_id, platform, device_token, last_seen)
             VALUES ($1, $2, $3, $4)
             ON CONFLICT(user_id, platform) DO UPDATE
             SET device_token = EXCLUDED.device_token, last_seen = EXCLUDED.last_seen",
        )
        .bind(user_id)
        .bind(platform)
        .bind(device_token)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(existing)
    }

    async fn list_devices(&self, user_id: &str) -> IdentityPgResult<Vec<DeviceRow>> {
        let rows = sqlx::query(
            "SELECT platform, device_token, last_seen FROM devices WHERE user_id = $1
             ORDER BY last_seen DESC",
        )
        .bind(user_id)
        .fetch_all(&self.pool)
        .await?;
        let rows = rows
            .iter()
            .map(device_row)
            .collect::<sqlx::Result<Vec<_>>>()?;
        Ok(rows)
    }

    async fn delete_device(&self, user_id: &str, platform: &str) -> IdentityPgResult<usize> {
        let affected = sqlx::query("DELETE FROM devices WHERE user_id = $1 AND platform = $2")
            .bind(user_id)
            .bind(platform)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(affected as usize)
    }

    async fn upsert_bundle(
        &self,
        user: &str,
        identity: &str,
        identity_signing: &str,
        signature: &str,
        otks: &str,
        now: i64,
    ) -> IdentityPgResult<()> {
        sqlx::query(
            "INSERT INTO prekey_bundles(user_id, identity, identity_signing, signature, otks, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT(user_id) DO UPDATE SET
               identity = EXCLUDED.identity,
               identity_signing = EXCLUDED.identity_signing,
               signature = EXCLUDED.signature,
               otks = EXCLUDED.otks,
               updated_at = EXCLUDED.updated_at",
        )
        .bind(user)
        .bind(identity)
        .bind(identity_signing)
        .bind(signature)
        .bind(otks)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn identity_for(&self, user: &str) -> IdentityPgResult<Option<String>> {
        let row = sqlx::query("SELECT identity FROM prekey_bundles WHERE user_id = $1")
            .bind(user)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match row {
            Some(r) => Some(r.try_get(0)?),
            None => None,
        })
    }

    async fn bundle_row(&self, user: &str) -> IdentityPgResult<Option<BundleRow>> {
        let row = sqlx::query(
            "SELECT identity, identity_signing, signature, otks FROM prekey_bundles WHERE user_id = $1",
        )
        .bind(user)
        .fetch_optional(&self.pool)
        .await?;
        Ok(match row {
            Some(r) => Some(bundle_row(&r)?),
            None => None,
        })
    }

    async fn claim_pop(&self, user: &str) -> IdentityPgResult<Option<KeyClaim>> {
        let mut tx = self.pool.begin().await?;
        let row = sqlx::query(
            "SELECT identity, identity_signing, signature, otks FROM prekey_bundles
             WHERE user_id = $1 FOR UPDATE",
        )
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            tx.rollback().await?;
            return Ok(None);
        };
        let row = bundle_row(&row)?;
        let mut pairs = parse_pairs(&row.otks)?;
        let claimed = pairs.pop();
        let remaining = serde_json::to_string(
            &pairs
                .iter()
                .map(|(k, s)| [k.clone(), s.clone()])
                .collect::<Vec<_>>(),
        )?;
        sqlx::query("UPDATE prekey_bundles SET otks = $1 WHERE user_id = $2")
            .bind(remaining)
            .bind(user)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(KeyClaim {
            identity: row.identity,
            identity_signing: row.identity_signing,
            signature: row.signature,
            one_time_key: claimed,
        }))
    }

    async fn update_otks(&self, user: &str, otks: &str, now: i64) -> IdentityPgResult<()> {
        sqlx::query("UPDATE prekey_bundles SET otks = $1, updated_at = $2 WHERE user_id = $3")
            .bind(otks)
            .bind(now)
            .bind(user)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn insert_captcha(
        &self,
        id: &str,
        answer_hash: &str,
        now: i64,
        expires_at: i64,
    ) -> IdentityPgResult<()> {
        sqlx::query(
            "INSERT INTO captcha(id, answer_hash, created_at, expires_at, used)
             VALUES ($1, $2, $3, $4, 0)",
        )
        .bind(id)
        .bind(answer_hash)
        .bind(now)
        .bind(expires_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn captcha_row(&self, id: &str) -> IdentityPgResult<Option<CaptchaRow>> {
        let row = sqlx::query("SELECT answer_hash, expires_at, used FROM captcha WHERE id = $1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match row {
            Some(r) => Some(CaptchaRow {
                answer_hash: r.try_get(0)?,
                expires_at: r.try_get(1)?,
                used: r.try_get(2)?,
            }),
            None => None,
        })
    }

    async fn consume_captcha(&self, id: &str) -> IdentityPgResult<bool> {
        let affected = sqlx::query("UPDATE captcha SET used = 1 WHERE id = $1 AND used = 0")
            .bind(id)
            .execute(&self.pool)
            .await?
            .rows_affected();
        Ok(affected > 0)
    }

    async fn upsert_recovery_code(
        &self,
        user: &str,
        code_hash: &str,
        now: i64,
    ) -> IdentityPgResult<()> {
        sqlx::query(
            "INSERT INTO recovery_codes(user_id, code_hash, created_at, used_at)
             VALUES ($1, $2, $3, NULL)
             ON CONFLICT(user_id) DO UPDATE SET
               code_hash = EXCLUDED.code_hash,
               created_at = EXCLUDED.created_at,
               used_at = NULL",
        )
        .bind(user)
        .bind(code_hash)
        .bind(now)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn recovery_row(&self, user: &str) -> IdentityPgResult<Option<RecoveryRow>> {
        let row = sqlx::query(
            "SELECT code_hash, created_at, used_at FROM recovery_codes WHERE user_id = $1",
        )
        .bind(user)
        .fetch_optional(&self.pool)
        .await?;
        Ok(match row {
            Some(r) => Some(RecoveryRow {
                code_hash: r.try_get(0)?,
                created_at: r.try_get(1)?,
                used_at: r.try_get(2)?,
            }),
            None => None,
        })
    }

    async fn update_password(&self, user: &str, phc: &str) -> IdentityPgResult<()> {
        sqlx::query(
            "UPDATE users SET pw_algo = 'argon2id', pw_salt = '', pw_hash = $2, pw_rounds = 0
             WHERE id = $1",
        )
        .bind(user)
        .bind(phc)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    async fn delete_sessions(&self, user: &str) -> IdentityPgResult<()> {
        sqlx::query("DELETE FROM sessions WHERE user_id = $1")
            .bind(user)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    async fn mark_recovery_used(&self, user: &str, now: i64) -> IdentityPgResult<bool> {
        let affected = sqlx::query(
            "UPDATE recovery_codes SET used_at = $2 WHERE user_id = $1 AND used_at IS NULL",
        )
        .bind(user)
        .bind(now)
        .execute(&self.pool)
        .await?
        .rows_affected();
        Ok(affected > 0)
    }

    async fn recovery_used_at(&self, user: &str) -> IdentityPgResult<Option<Option<i64>>> {
        let row = sqlx::query("SELECT used_at FROM recovery_codes WHERE user_id = $1")
            .bind(user)
            .fetch_optional(&self.pool)
            .await?;
        Ok(match row {
            Some(r) => Some(r.try_get::<Option<i64>, _>(0)?),
            None => None,
        })
    }
}
