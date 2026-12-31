//! 账号身份与会话：凭据换 token、会话吊销/签发、推送设备目录、密码找回。

use std::sync::Arc;

use crate::error::{PlatformError, Result};
use crate::storage::sql_port::StorageSqlExec;
use crate::Platform;
use sqlx::Row as _;

/// 平台会话凭据对：access（平台 `sessions` 表 bearer）+ refresh
/// （`identity_refresh` 刷新链，一次性轮换）。
///
/// 由 [`AccountSessions::issue_session_pair`] /
/// [`AccountSessions::rotate_session_refresh`] 签发；server 只把这对值回给客户端，
/// 不把 identity 域的 `SessionGrant` 直接当平台 token。
#[derive(Clone, Debug, serde::Serialize)]
pub struct SessionPair {
    /// 平台 access token（`sessions` 表摘要落库，明文只在本次响应出现）。
    pub access_token: String,
    /// 独立的 refresh token（与 access 不同值；`identity_refresh` 链首枚/轮换枚）。
    pub refresh_token: String,
    /// access token 到期时刻（epoch 毫秒）。
    pub expires_at: i64,
    /// `"user"` | `"admin"`；本轮门面只签发/旋转 user 面。
    pub audience: String,
    pub user_id: String,
    /// 平台会话 sid（刷新链按 sid 归组，撤销时一并失效）。
    pub sid: String,
}

/// 签发会话时附带的设备明细（可选）。字段缺失时门面如实落 `"unknown"`，
/// 不编造设备 id / 名称 / IP。
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct SessionDevice {
    pub device_id: Option<String>,
    /// 设备名 / UA / 平台展示名。
    pub device_name: Option<String>,
    pub ip: Option<String>,
}

impl SessionDevice {
    pub fn new(
        device_id: impl Into<String>,
        device_name: impl Into<String>,
        ip: impl Into<String>,
    ) -> Self {
        Self {
            device_id: Some(device_id.into()),
            device_name: Some(device_name.into()),
            ip: Some(ip.into()),
        }
    }

    fn normalized(&self) -> (String, String, String) {
        let pick = |v: &Option<String>| {
            v.as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| "unknown".to_string())
        };
        (
            pick(&self.device_id),
            pick(&self.device_name),
            pick(&self.ip),
        )
    }
}

/// 会话认证的 async 门面：PostgreSQL 后端直接 `await sqlx::PgPool`，不经过
/// `spawn_blocking`/`block_on`；SQLite 后端仍由平台投到 blocking pool（SQLite
/// 驱动本身同步）。提取器与 history/mini 等 async 入口使用这一份，不再各自
/// 手写 `spawn_blocking(lookup_token)`。
#[async_trait::async_trait]
pub trait AccountSessionsAsync {
    /// 凭据 → 用户 id；`None` 表示无效、过期、已吊销或治理状态不允许。
    async fn lookup_token_async(self: Arc<Self>, token: &str) -> Result<Option<String>>;

    /// 会话设备页一次取齐：刷新当前会话活跃时间、清过期行、列出会话与推送设备。
    async fn sessions_page_async(
        self: Arc<Self>,
        user_id: &str,
        current_token: &str,
    ) -> Result<(Vec<crate::SessionRow>, Vec<crate::DeviceRow>)>;

    /// 按 sid 吊销会话并作废刷新链（命中后才写审计）；`false` = 未命中。
    async fn revoke_session_with_audit_async(
        self: Arc<Self>,
        user_id: &str,
        sid: &str,
    ) -> Result<bool>;

    /// 吊销除当前会话外全部会话并写审计，返回吊销条数。
    async fn revoke_other_sessions_with_audit_async(
        self: Arc<Self>,
        user_id: &str,
        keep_token: &str,
    ) -> Result<usize>;

    /// 脱敏设备视图（登录会话 + 推送注册聚合）。
    async fn device_views_async(
        self: Arc<Self>,
        user_id: &str,
        current_token: &str,
    ) -> Result<Vec<crate::DeviceView>>;
}

/// Account 门面的会话切片：凭据换身份、退出登录。
#[async_trait::async_trait]
pub trait AccountSessions {
    /// 凭据 → 用户 id。`None` 表示凭据无效、过期或已吊销。
    async fn lookup_token(&self, token: &str) -> Result<Option<String>>;

    /// 按归一化手机号解析活跃用户 id（短信登录校验通过后、签发会话前的账号解析）。
    /// `None` 表示手机号未注册或已注销；调用方据此 fail-closed 回 401，不自动建号。
    async fn find_user_id_by_phone(&self, phone: &str) -> Result<Option<String>>;

    /// 吊销一条会话（按原始 token）。
    async fn revoke_session(&self, token: &str) -> Result<()>;

    /// 列出该用户的会话；`current_token` 标出“当前会话”。
    async fn sessions_of(
        &self,
        user_id: &str,
        current_token: &str,
    ) -> Result<Vec<crate::SessionRow>>;

    /// 按 `sid` 吊销一条会话；`false` = 本来就不存在/已吊销。
    async fn revoke_session_by_sid(&self, user_id: &str, sid: &str) -> Result<bool>;

    /// 吊销除当前 token 外的全部会话，返回吊销条数。
    async fn revoke_other_sessions(&self, user_id: &str, keep_token: &str) -> Result<usize>;

    /// 签发一条会话（登录/内部签发共用），返回原始 token。
    async fn create_session(&self, user_id: &str, ttl_ms: u64) -> Result<String>;

    /// 带设备信息的会话签发：设备目录与「当前设备」标记由这一层落。
    async fn create_session_for_device(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device_id: &str,
        device_name: &str,
        ip: &str,
    ) -> Result<String>;

    /// 签发一对平台会话凭据（access + 独立 refresh），内部复用既有
    /// `create_session_for_device` + `issue_refresh` 链（同一 sid 归组）。
    /// 不带设备明细（等价于 [`Self::issue_session_pair_with_device`] 传 `None`）。
    async fn issue_session_pair(
        &self,
        user_id: &str,
        audience: &str,
        ttl_ms: u64,
    ) -> Result<SessionPair> {
        self.issue_session_pair_with_device(user_id, audience, ttl_ms, None)
            .await
    }

    /// 同 [`Self::issue_session_pair`]，额外落设备明细到平台 `sessions` 行；
    /// `device` 为 `None` 或字段为空时如实写 `"unknown"`，不编造。
    async fn issue_session_pair_with_device(
        &self,
        user_id: &str,
        audience: &str,
        ttl_ms: u64,
        device: Option<&SessionDevice>,
    ) -> Result<SessionPair>;

    /// 显式签发 **admin audience** 的平台 session pair（access + admin refresh）。
    /// 供 adminx 管理面下一轮接线使用；`/api/auth/refresh` 仍只接受 user 链，
    /// admin refresh 不能经该端点旋转。
    async fn issue_admin_session_pair(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device: Option<&SessionDevice>,
    ) -> Result<SessionPair> {
        self.issue_session_pair_with_device(user_id, "admin", ttl_ms, device)
            .await
    }

    /// 用 refresh token 旋转签发新的 access + refresh：旧 refresh 立即失效
    /// （`identity_refresh.used_at` 条件更新，并发重复使用只有一个成功，
    /// 输家按重放处理并作废整条链）。仅服务 user audience 链；admin 链在本
    /// 门面拒绝，user/admin 不互通。无效/过期/已消费/已撤销统一返回
    /// [`PlatformError::Unauthorized`]，由 server 映射为 401 `REFRESH_INVALID`。
    async fn rotate_session_refresh(&self, refresh_token: &str) -> Result<SessionPair>;

    /// 作用域刷新旋转（adminx 管理面用）：按 refresh 行的**真实 audience** 与
    /// `expected_audience`（`"user"` / `"admin"`）校验，一致才原子一次性消费；
    /// 签发的新 access + refresh **保持同一 audience、同一 sid**（admin 链出新
    /// admin access，不降级成 user），旧 refresh 立即失效。
    ///
    /// * audience 不一致：[`PlatformError::Unauthorized`]，**不消费**该 refresh；
    /// * 未知/已撤销/过期/会话消失：[`PlatformError::Unauthorized`]（或过期映射）；
    /// * 同一 refresh 第二次使用（重放）/ 并发抢用失败：
    ///   [`PlatformError::RefreshReplayed`]，并在事务内吊销整条 sid 链
    ///   （`identity_refresh.revoked_at` + 平台 `sessions` 按 `user_id+sid` 删除）；
    /// * admin 与 user 链按 sid 各自吊销，互不牵连；并发两次旋转只有一个成功。
    ///
    /// 旧 [`Self::rotate_session_refresh`]（user-only）行为不变；`/api/auth/refresh`
    /// 仍只接受 user。adminx 的 `/api/admin/auth/refresh` 应改用本方法并传 `"admin"`。
    async fn rotate_session_refresh_scoped(
        &self,
        refresh_token: &str,
        expected_audience: &str,
    ) -> Result<SessionPair>;
}

#[async_trait::async_trait]
impl AccountSessionsAsync for Platform {
    async fn lookup_token_async(self: Arc<Self>, token: &str) -> Result<Option<String>> {
        let Some(pool) = self.db().postgres_pool() else {
            let token = token.to_string();
            return self.lookup_token(&token).await;
        };
        let digest = crate::auth::token_digest(token);
        let now = wxlike_core::types::now_ms() as i64;
        let row: Option<(String, i64)> = sqlx::query_as(
            "SELECT s.user_id, s.expires_at FROM sessions s \
             JOIN users u ON u.id = s.user_id \
             WHERE s.token = $1 AND u.deleted_at IS NULL AND s.audience = 'user'",
        )
        .bind(&digest)
        .fetch_optional(pool.pool())
        .await
        .map_err(|e| PlatformError::Storage(format!("postgres session lookup: {e}")))?;
        match row {
            Some((user_id, expires)) if expires > now => {
                let gov: Option<(i32, i32, Option<i64>)> = sqlx::query_as(
                    "SELECT suspended, disabled, suspended_until_ms \
                     FROM identity_user_governance WHERE user_id = $1",
                )
                .bind(&user_id)
                .fetch_optional(pool.pool())
                .await
                .map_err(|e| PlatformError::Storage(format!("postgres governance lookup: {e}")))?;
                let allows = match gov {
                    None => true,
                    Some((suspended, disabled, until)) => {
                        disabled == 0
                            && (suspended == 0 || until.is_some_and(|until_ms| now >= until_ms))
                    }
                };
                Ok(if allows { Some(user_id) } else { None })
            }
            Some(_) => {
                sqlx::query("DELETE FROM identity_session_token WHERE token = $1")
                    .bind(&digest)
                    .execute(pool.pool())
                    .await
                    .map_err(|e| {
                        PlatformError::Storage(format!("postgres session expiry delete: {e}"))
                    })?;
                Ok(None)
            }
            None => Ok(None),
        }
    }

    async fn sessions_page_async(
        self: Arc<Self>,
        user_id: &str,
        current_token: &str,
    ) -> Result<(Vec<crate::SessionRow>, Vec<crate::DeviceRow>)> {
        let Some(pool) = self.db().postgres_pool() else {
            let user = user_id.to_string();
            let token = current_token.to_string();
            return async {
                let p = &self;
                p.touch_session(&token).await?;
                let sessions = p.sessions_of(&user, &token).await?;
                let devices = p.devices_of(&user).await?;
                Ok((sessions, devices))
            }
            .await;
        };
        let now = wxlike_core::types::now_ms() as i64;
        let digest = crate::auth::token_digest(current_token);
        let mut tx = pool
            .pool()
            .begin()
            .await
            .map_err(|e| PlatformError::Storage(format!("postgres sessions tx: {e}")))?;
        sqlx::query("UPDATE identity_session_token SET last_seen = $2 WHERE token = $1")
            .bind(&digest)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|e| PlatformError::Storage(format!("postgres session touch: {e}")))?;
        sqlx::query("DELETE FROM identity_session_token WHERE user_id = $1 AND expires_at <= $2")
            .bind(user_id)
            .bind(now)
            .execute(&mut *tx)
            .await
            .map_err(|e| PlatformError::Storage(format!("postgres session expiry: {e}")))?;
        let rows = sqlx::query(
            "SELECT token, sid, device_id, device_name, ip, created_at, last_seen \
             FROM identity_session_token WHERE user_id = $1 \
             ORDER BY last_seen DESC, created_at DESC",
        )
        .bind(user_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(|e| PlatformError::Storage(format!("postgres session list: {e}")))?;
        tx.commit()
            .await
            .map_err(|e| PlatformError::Storage(format!("postgres session commit: {e}")))?;
        let mut sessions = Vec::with_capacity(rows.len());
        for row in rows {
            let sid: Option<String> = row
                .try_get("sid")
                .map_err(|e| PlatformError::Storage(format!("postgres session row: {e}")))?;
            sessions.push(crate::SessionRow {
                sid: sid.unwrap_or_default(),
                device_id: row
                    .try_get("device_id")
                    .map_err(|e| PlatformError::Storage(format!("postgres session row: {e}")))?,
                device_name: row
                    .try_get("device_name")
                    .map_err(|e| PlatformError::Storage(format!("postgres session row: {e}")))?,
                ip: row
                    .try_get("ip")
                    .map_err(|e| PlatformError::Storage(format!("postgres session row: {e}")))?,
                created_at: row
                    .try_get("created_at")
                    .map_err(|e| PlatformError::Storage(format!("postgres session row: {e}")))?,
                last_seen: row
                    .try_get("last_seen")
                    .map_err(|e| PlatformError::Storage(format!("postgres session row: {e}")))?,
                current: row
                    .try_get::<String, _>("token")
                    .map_err(|e| PlatformError::Storage(format!("postgres session row: {e}")))?
                    == digest,
            });
        }
        let devices = sqlx::query(
            "SELECT platform, device_token, last_seen FROM devices \
             WHERE user_id = $1 ORDER BY last_seen DESC",
        )
        .bind(user_id)
        .fetch_all(pool.pool())
        .await
        .map_err(|e| PlatformError::Storage(format!("postgres devices list: {e}")))?;
        let mut push = Vec::with_capacity(devices.len());
        for row in devices {
            push.push(crate::DeviceRow {
                platform: row
                    .try_get("platform")
                    .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?,
                device_token: row
                    .try_get("device_token")
                    .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?,
                last_seen: row
                    .try_get("last_seen")
                    .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?,
            });
        }
        Ok((sessions, push))
    }

    async fn revoke_session_with_audit_async(
        self: Arc<Self>,
        user_id: &str,
        sid: &str,
    ) -> Result<bool> {
        if sid.is_empty() || sid.len() > 32 {
            return Err(PlatformError::BadInput("sid malformed"));
        }
        let Some(pool) = self.db().postgres_pool() else {
            let user = user_id.to_string();
            let sid = sid.to_string();
            let hit = self.revoke_session_by_sid(&user, &sid).await?;
            if !hit {
                return Ok(false);
            }
            self.revoke_refresh_of_sid(&sid).await?;
            self.audit(&user, "session.revoke", &sid, "").await;
            return Ok(true);
        };
        let now = wxlike_core::types::now_ms() as i64;
        let mut tx = pool
            .pool()
            .begin()
            .await
            .map_err(|e| PlatformError::Storage(format!("postgres revoke tx: {e}")))?;
        let done =
            sqlx::query("DELETE FROM identity_session_token WHERE user_id = $1 AND sid = $2")
                .bind(user_id)
                .bind(sid)
                .execute(&mut *tx)
                .await
                .map_err(|e| PlatformError::Storage(format!("postgres session revoke: {e}")))?;
        let hit = done.rows_affected() > 0;
        if !hit {
            tx.commit()
                .await
                .map_err(|e| PlatformError::Storage(format!("postgres revoke commit: {e}")))?;
            return Ok(false);
        }
        sqlx::query(
            "UPDATE identity_refresh SET revoked_at = $2 WHERE sid = $1 AND revoked_at IS NULL",
        )
        .bind(sid)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(|e| PlatformError::Storage(format!("postgres refresh revoke: {e}")))?;
        tx.commit()
            .await
            .map_err(|e| PlatformError::Storage(format!("postgres revoke commit: {e}")))?;
        if let Err(err) = sqlx::query(
            "INSERT INTO audit_log(at_ms, actor, action, target, detail) VALUES($1, $2, 'session.revoke', $3, '')",
        )
        .bind(now)
        .bind(user_id)
        .bind(sid)
        .execute(pool.pool())
        .await
        {
            eprintln!("[platform] audit write failed: {err}");
        }
        Ok(true)
    }

    async fn revoke_other_sessions_with_audit_async(
        self: Arc<Self>,
        user_id: &str,
        keep_token: &str,
    ) -> Result<usize> {
        let Some(pool) = self.db().postgres_pool() else {
            let user = user_id.to_string();
            let token = keep_token.to_string();
            return async {
                let p = &self;
                let n = p.revoke_other_sessions(&user, &token).await?;
                p.audit(&user, "session.revoke_others", "", &n.to_string())
                    .await;
                Ok(n)
            }
            .await;
        };
        let keep = crate::auth::token_digest(keep_token);
        let done =
            sqlx::query("DELETE FROM identity_session_token WHERE user_id = $1 AND token <> $2")
                .bind(user_id)
                .bind(&keep)
                .execute(pool.pool())
                .await
                .map_err(|e| PlatformError::Storage(format!("postgres revoke others: {e}")))?;
        let n = done.rows_affected() as usize;
        let now = wxlike_core::types::now_ms() as i64;
        if let Err(err) = sqlx::query(
            "INSERT INTO audit_log(at_ms, actor, action, target, detail) VALUES($1, $2, 'session.revoke_others', '', $3)",
        )
        .bind(now)
        .bind(user_id)
        .bind(n.to_string())
        .execute(pool.pool())
        .await
        {
            eprintln!("[platform] audit write failed: {err}");
        }
        Ok(n)
    }

    async fn device_views_async(
        self: Arc<Self>,
        user_id: &str,
        current_token: &str,
    ) -> Result<Vec<crate::DeviceView>> {
        let Some(pool) = self.db().postgres_pool() else {
            let user = user_id.to_string();
            let token = current_token.to_string();
            return async {
                let p = &self;
                p.device_views(&user, &token)
            }
            .await
            .await;
        };
        let now = wxlike_core::types::now_ms() as i64;
        let digest = crate::auth::token_digest(current_token);
        sqlx::query("DELETE FROM identity_session_token WHERE user_id = $1 AND expires_at <= $2")
            .bind(user_id)
            .bind(now)
            .execute(pool.pool())
            .await
            .map_err(|e| PlatformError::Storage(format!("postgres device expiry: {e}")))?;
        let rows = sqlx::query(
            "SELECT token, sid, device_id, device_name, ip, created_at, last_seen \
             FROM identity_session_token WHERE user_id = $1 \
             ORDER BY last_seen DESC, created_at DESC",
        )
        .bind(user_id)
        .fetch_all(pool.pool())
        .await
        .map_err(|e| PlatformError::Storage(format!("postgres device sessions: {e}")))?;
        let mut sessions = Vec::with_capacity(rows.len());
        for row in rows {
            let sid: Option<String> = row
                .try_get("sid")
                .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?;
            sessions.push(crate::SessionRow {
                sid: sid.unwrap_or_default(),
                device_id: row
                    .try_get("device_id")
                    .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?,
                device_name: row
                    .try_get("device_name")
                    .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?,
                ip: row
                    .try_get("ip")
                    .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?,
                created_at: row
                    .try_get("created_at")
                    .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?,
                last_seen: row
                    .try_get("last_seen")
                    .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?,
                current: row
                    .try_get::<String, _>("token")
                    .map_err(|e| PlatformError::Storage(format!("postgres device row: {e}")))?
                    == digest,
            });
        }
        let devices = sqlx::query(
            "SELECT platform, device_token, last_seen FROM devices \
             WHERE user_id = $1 ORDER BY last_seen DESC",
        )
        .bind(user_id)
        .fetch_all(pool.pool())
        .await
        .map_err(|e| PlatformError::Storage(format!("postgres device push: {e}")))?;
        let mut push = Vec::with_capacity(devices.len());
        for row in devices {
            push.push(crate::DeviceRow {
                platform: row
                    .try_get("platform")
                    .map_err(|e| PlatformError::Storage(format!("postgres device push: {e}")))?,
                device_token: row
                    .try_get("device_token")
                    .map_err(|e| PlatformError::Storage(format!("postgres device push: {e}")))?,
                last_seen: row
                    .try_get("last_seen")
                    .map_err(|e| PlatformError::Storage(format!("postgres device push: {e}")))?,
            });
        }
        Ok(crate::domain::identity::devices::device_views_from(
            &sessions, &push,
        ))
    }
}

#[async_trait::async_trait]
impl AccountSessions for Platform {
    async fn lookup_token(&self, token: &str) -> Result<Option<String>> {
        Platform::lookup_token(self, token).await
    }

    async fn find_user_id_by_phone(&self, phone: &str) -> Result<Option<String>> {
        Platform::find_user_id_by_phone(self, phone).await
    }

    async fn revoke_session(&self, token: &str) -> Result<()> {
        Platform::revoke_session(self, token).await
    }

    async fn sessions_of(
        &self,
        user_id: &str,
        current_token: &str,
    ) -> Result<Vec<crate::SessionRow>> {
        Platform::sessions_of(self, user_id, current_token).await
    }

    async fn revoke_session_by_sid(&self, user_id: &str, sid: &str) -> Result<bool> {
        Platform::revoke_session_by_sid(self, user_id, sid).await
    }

    async fn revoke_other_sessions(&self, user_id: &str, keep_token: &str) -> Result<usize> {
        Platform::revoke_other_sessions(self, user_id, keep_token).await
    }

    async fn create_session(&self, user_id: &str, ttl_ms: u64) -> Result<String> {
        Platform::create_session(self, user_id, ttl_ms).await
    }

    async fn create_session_for_device(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device_id: &str,
        device_name: &str,
        ip: &str,
    ) -> Result<String> {
        Platform::create_session_for_device(self, user_id, ttl_ms, device_id, device_name, ip).await
    }

    async fn issue_session_pair_with_device(
        &self,
        user_id: &str,
        audience: &str,
        ttl_ms: u64,
        device: Option<&SessionDevice>,
    ) -> Result<SessionPair> {
        let aud = wxlike_identity::Audience::parse(audience)
            .ok_or_else(|| PlatformError::BadInput("audience must be \"user\" or \"admin\""))?;
        let (device_id, device_name, ip) = device.cloned().unwrap_or_default().normalized();
        let audience_str = aud.as_str().to_string();
        // access 会话与首枚 refresh 令牌在同一事务内成对签发（#635 P1-5）：
        // 复用既有平台会话签发（含注销/封禁闸门）与刷新链首枚签发；audience 透传，
        // user/admin 写各自的 sessions.audience 与 identity_refresh.audience。
        let (access, sid, refresh) = Platform::issue_session_pair_for_device(
            self,
            user_id,
            ttl_ms,
            &device_id,
            &device_name,
            &ip,
            aud,
        )
        .await?;
        let expires_at = wxlike_core::types::now_ms() as i64 + ttl_ms as i64;
        Ok(SessionPair {
            access_token: access,
            refresh_token: refresh,
            expires_at,
            audience: audience_str,
            user_id: user_id.to_string(),
            sid,
        })
    }

    async fn rotate_session_refresh(&self, refresh_token: &str) -> Result<SessionPair> {
        // audience 隔离（SQL 读链行，不靠内存）：本门面只服务 user 刷新链。
        // admin 链不得在这里被旋转成 user 平台会话；未知令牌直接按无效处理。
        let audience = {
            // 走 storage 端口：SQLite 与 PG 共用同一份 identity 域 SQL（P1-2）。
            let c = self.db().acquire();
            let exec = StorageSqlExec(&c);
            wxlike_identity::refresh::find_with(&exec, refresh_token)
                .await?
                .map(|row| row.audience)
        };
        let Some(audience) = audience else {
            return Err(PlatformError::Unauthorized);
        };
        if audience != wxlike_identity::Audience::User {
            return Err(PlatformError::Unauthorized);
        }
        // 复用既有旋转链：条件 UPDATE 消费旧 refresh（一次性）、重放吊销整条链、
        // 过期/会话消失/临时认证拒绝，随后签发新平台 access 会话与新 refresh。
        let (rotated, access) = Platform::rotate_refresh(self, refresh_token, "").await?;
        let expires_at = wxlike_core::types::now_ms() as i64 + self.options().session_ttl_ms as i64;
        Ok(SessionPair {
            access_token: access,
            refresh_token: rotated.refresh_token,
            expires_at,
            audience: rotated.audience.as_str().to_string(),
            user_id: rotated.user_id,
            sid: rotated.sid,
        })
    }

    async fn rotate_session_refresh_scoped(
        &self,
        refresh_token: &str,
        expected_audience: &str,
    ) -> Result<SessionPair> {
        let expected = wxlike_identity::Audience::parse(expected_audience)
            .ok_or_else(|| PlatformError::BadInput("audience must be \"user\" or \"admin\""))?;
        // 预检链上真实 audience（只读，不消费）：不一致直接拒绝，避免误消费对方链。
        // audience 列在链生命周期内不可变，预检与旋转之间不存在被改写的窗口。
        let row_audience = {
            // 走 storage 端口：SQLite 与 PG 共用同一份 identity 域 SQL（P1-2）。
            let c = self.db().acquire();
            let exec = StorageSqlExec(&c);
            wxlike_identity::refresh::find_with(&exec, refresh_token)
                .await?
                .map(|row| row.audience)
        };
        let Some(row_audience) = row_audience else {
            return Err(PlatformError::Unauthorized);
        };
        if row_audience != expected {
            return Err(PlatformError::Unauthorized);
        }
        // 复用同一套旋转链：条件 UPDATE 一次性消费、重放吊销整链、同 sid 续链；
        // domain 层按 rotated.audience 签新 access（admin 链 → admin access）。
        let (rotated, access) = Platform::rotate_refresh_audience(self, refresh_token, "").await?;
        let expires_at = wxlike_core::types::now_ms() as i64 + self.options().session_ttl_ms as i64;
        Ok(SessionPair {
            access_token: access,
            refresh_token: rotated.refresh_token,
            expires_at,
            audience: rotated.audience.as_str().to_string(),
            user_id: rotated.user_id,
            sid: rotated.sid,
        })
    }
}

/// Account 门面的设备目录切片：推送面要知道"这个人有哪些设备"。
#[async_trait::async_trait]
pub trait AccountDevices {
    async fn devices_of(&self, user_id: &str) -> Result<Vec<crate::DeviceRow>>;

    /// 注册/刷新一台推送设备；`true` 表示替换了同 id 的旧记录。
    async fn register_device(&self, user_id: &str, reg: &crate::DeviceReg) -> Result<bool>;

    /// 下线该用户的一台设备，返回撤销的会话数。
    async fn revoke_device(&self, user_id: &str, device_id: &str) -> Result<usize>;

    /// 该用户的脱敏设备列表（`current_token` 用于标记当前设备）。
    async fn device_views(
        &self,
        user_id: &str,
        current_token: &str,
    ) -> Result<Vec<crate::DeviceView>>;
}

#[async_trait::async_trait]
impl AccountDevices for Platform {
    async fn devices_of(&self, user_id: &str) -> Result<Vec<crate::DeviceRow>> {
        Platform::devices_of(self, user_id).await
    }

    async fn register_device(&self, user_id: &str, reg: &crate::DeviceReg) -> Result<bool> {
        Platform::register_device(self, user_id, reg).await
    }

    async fn revoke_device(&self, user_id: &str, device_id: &str) -> Result<usize> {
        Platform::revoke_device(self, user_id, device_id).await
    }

    async fn device_views(
        &self,
        user_id: &str,
        current_token: &str,
    ) -> Result<Vec<crate::DeviceView>> {
        Platform::device_views(self, user_id, current_token).await
    }
}

/// Account 门面的找回切片：图形验证码、恢复码、凭恢复码重置密码。
///
/// 这五条都是"账号丢了怎么回来"的路径，和登录后的 TOTP 管理分开：
/// 找回面必须能在未登录状态调用，TOTP 面必须在已登录状态调用。
#[async_trait::async_trait]
pub trait AccountRecovery {
    /// 发一道算术验证码，返回 `(id, question)`；答案只存服务端。
    async fn issue_captcha(&self) -> Result<(String, String)>;

    /// 核销验证码；一次性，过期或已用都报 `BadInput`。
    async fn solve_captcha(&self, id: &str, answer: &str) -> Result<()>;

    /// 生成一组一次性恢复码，返回本次新增的那一条（旧码继续有效）。
    async fn issue_recovery_code(&self, user_id: &str) -> Result<String>;

    /// 该用户是否还有未使用的恢复码。
    async fn has_recovery_code(&self, user_id: &str) -> Result<bool>;

    /// 用恢复码重置密码，返回新会话 token（旧会话全部吊销）。
    async fn reset_password_with_code(
        &self,
        name: &str,
        code: &str,
        new_password: &str,
    ) -> Result<String>;

    /// 风控闸门（供 server identity/relations 挂载复用）。
    async fn risk_gate(
        &self,
        action: wxlike_risk::Action,
        key: &str,
        captcha: Option<(&str, &str)>,
    ) -> Result<()>;

    /// 记一次风控命中。
    async fn risk_record(&self, action: wxlike_risk::Action, key: &str) -> Result<()>;

    /// 清除某风控键的计数（成功路径）。
    async fn risk_clear(&self, action: wxlike_risk::Action, key: &str) -> Result<()>;
}

#[async_trait::async_trait]
impl AccountRecovery for Platform {
    async fn issue_captcha(&self) -> Result<(String, String)> {
        Platform::issue_captcha(self).await
    }

    async fn solve_captcha(&self, id: &str, answer: &str) -> Result<()> {
        Platform::solve_captcha(self, id, answer).await
    }

    async fn issue_recovery_code(&self, user_id: &str) -> Result<String> {
        Platform::issue_recovery_code(self, user_id).await
    }

    async fn has_recovery_code(&self, user_id: &str) -> Result<bool> {
        Platform::has_recovery_code(self, user_id).await
    }

    async fn reset_password_with_code(
        &self,
        name: &str,
        code: &str,
        new_password: &str,
    ) -> Result<String> {
        Platform::reset_password_with_code(self, name, code, new_password).await
    }

    async fn risk_gate(
        &self,
        action: wxlike_risk::Action,
        key: &str,
        captcha: Option<(&str, &str)>,
    ) -> Result<()> {
        Platform::risk_gate(self, action, key, captcha).await
    }

    async fn risk_record(&self, action: wxlike_risk::Action, key: &str) -> Result<()> {
        Platform::risk_record(self, action, key)
    }

    async fn risk_clear(&self, action: wxlike_risk::Action, key: &str) -> Result<()> {
        Platform::risk_clear(self, action, key)
    }
}
