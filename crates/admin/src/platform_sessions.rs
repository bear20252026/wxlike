//! adminx 与平台会话域之间的**窄适配器**。
//!
//! 为什么单独一层：adminx 主进程历史上只通过只读连接 + HTTP 转发接触平台，
//! 不直接写平台库。第 4 轮起，登录签发 / 会话吊销属于"认证会话"这一例外，
//! 经平台公开门面 [`wxlike_platform::AccountSessions`] 完成，**不修改
//! `crates/platform` 与 `crates/features/identity` 源码**。
//!
//! 依赖边界（刻意不新增 `wxlike-identity` 直接依赖）：
//! * 登录签发走 [`AccountSessions::issue_admin_session_pair`]，平台会写
//!   `sessions.audience='admin'` 与 `identity_refresh.audience='admin'`。
//! * refresh 旋转走 [`AccountSessions::rotate_session_refresh_scoped`]（传 `"admin"`）：
//!   一次性条件消费、新 access/refresh 保持 admin audience 与同一 sid；重放由平台在
//!   事务内吊销整条 sid 链并回 `PlatformError::RefreshReplayed{sid}`。
//! * refresh 链的**只读判定**与**按 sid 吊销**，经 [`wxlike_platform::Platform::db`]
//!   公开句柄 + adminx 已有的 `rusqlite` 依赖执行最小 SQL（读等价身份域
//!   `refresh::find_with`；吊销等价 `refresh::revoke_sid_with` + 平台 repo
//!   `revoke_by_sid`），不改动平台/身份域源码。
//!
//! 边界：audience 不符由 handler 先用 `Self::refresh_chain` 只读预读拦截（平台
//! scoped 方法把 audience 不符与无效都归为 `Unauthorized`）；本适配器不自行拼
//! `sessions` 表 INSERT 去绕过平台领域逻辑。

use wxlike_platform::storage::{Param, Params};
use wxlike_platform::{token_digest, AccountSessions, Platform, SessionDevice, SessionPair};

use crate::error::AdminError;
use crate::read::now_ms;

/// 一枚 refresh 链的只读投影（用于 audience 隔离与失效判定）。
#[derive(Clone, Debug)]
pub struct RefreshChainInfo {
    /// `"user"` | `"admin"`。
    pub audience: String,
    pub sid: String,
    /// 链归属的平台用户 id（重放吊销 access 会话时用）。
    pub user_id: String,
    /// 已被消费（`used_at` 非空）。
    pub used: bool,
    /// 已被吊销（`revoked_at` 非空）。
    pub revoked: bool,
    /// 已过 `expires_at`。
    pub expired: bool,
}

/// adminx 会话签发/吊销端口。生产实现为 [`Platform`]（`Arc<Platform>` 经 unsized
/// coercion 注入），测试可替换为内存假实现。
#[async_trait::async_trait]
pub trait AdminSessionIssuer: Send + Sync {
    /// 签发 admin audience 平台会话对（access + refresh + sid）。
    async fn issue_admin_pair(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device: Option<&SessionDevice>,
    ) -> Result<SessionPair, AdminError>;

    /// 用 admin audience 的 refresh 旋转签发新 access+refresh（同 audience、同 sid，
    /// 旧 refresh 一次性消费）。平台错误已分类：重放 → [`AdminError::RefreshReplayed`]
    /// （带 sid）；无效/过期 → [`AdminError::RefreshInvalid`]；其余平台故障 →
    /// [`AdminError::RefreshUnavailable`]。audience 不符由 handler 先用
    /// [`Self::refresh_chain`] 只读预读拦截，不进入本方法。
    async fn rotate(&self, refresh_token: &str) -> Result<SessionPair, AdminError>;

    /// 非破坏性读取一枚 refresh 的链信息；未知/查不到/查询出错都返回 `Ok(None)`
    /// （认证面 fail closed，不向调用方泄漏平台库细节）。
    async fn refresh_chain(
        &self,
        refresh_token: &str,
    ) -> Result<Option<RefreshChainInfo>, AdminError>;

    /// 在**同一事务**内吊销一条 sid 的整条链：`identity_refresh.revoked_at` 置位
    /// 并删除 `sessions` 中同 sid 的 access 行。返回受影响行数合计。
    async fn revoke_sid_chain(&self, user_id: &str, sid: &str) -> Result<u64, AdminError>;
}

#[async_trait::async_trait]
impl AdminSessionIssuer for Platform {
    async fn issue_admin_pair(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device: Option<&SessionDevice>,
    ) -> Result<SessionPair, AdminError> {
        self.issue_admin_session_pair(user_id, ttl_ms, device)
            .await
            .map_err(|e| match e {
                wxlike_platform::PlatformError::NotFound => AdminError::PlatformUserMissing,
                other => AdminError::upstream(502, format!("平台签发 admin 会话失败: {other}")),
            })
    }

    async fn rotate(&self, refresh_token: &str) -> Result<SessionPair, AdminError> {
        // 平台 scoped 旋转：expected_audience="admin"，成功时新 access/refresh 保持
        // admin audience 与同一 sid；重放由平台在事务内吊销整条 sid 链并回 RefreshReplayed。
        self.rotate_session_refresh_scoped(refresh_token, "admin")
            .await
            .map_err(|e| match e {
                wxlike_platform::PlatformError::RefreshReplayed { sid } => {
                    AdminError::RefreshReplayed(sid)
                }
                wxlike_platform::PlatformError::Unauthorized => AdminError::RefreshInvalid,
                other => {
                    tracing::warn!(error = %other, "平台 admin refresh 旋转失败");
                    AdminError::RefreshUnavailable("平台会话服务暂时不可用，请稍后重试".into())
                }
            })
    }

    async fn refresh_chain(
        &self,
        refresh_token: &str,
    ) -> Result<Option<RefreshChainInfo>, AdminError> {
        // 只读 SELECT；表缺失/令牌未知/摘要不匹配都按"查无此链"处理（fail closed）。
        // 走平台存储端口：SQLite 测试与 PG 主进程共用同一 SQL，不另开连接。
        let digest = token_digest(refresh_token);
        let row = self
            .db()
            .with_tx(move |conn| async move {
                conn.query_row(
                    "SELECT audience, sid, user_id, used_at, revoked_at, expires_at \
                     FROM identity_refresh WHERE token_hash = ?1",
                    Params::new(vec![Param::Text(digest)]),
                    |r| {
                        Ok(RefreshChainInfo {
                            audience: r.get(0)?,
                            sid: r.get(1)?,
                            user_id: r.get(2)?,
                            used: r.get::<_, Option<i64>>(3)?.is_some(),
                            revoked: r.get::<_, Option<i64>>(4)?.is_some(),
                            expired: r.get::<_, i64>(5)? <= now_ms(),
                        })
                    },
                )
                .await
            })
            .await;
        match row {
            Ok(info) => Ok(Some(info)),
            // 无此摘要：未知 refresh，调用方回 401 REFRESH_INVALID。
            Err(wxlike_platform::PlatformError::NotFound) => Ok(None),
            // 表结构缺失/库未迁移等：认证面同样按未知处理，避免把平台内部错误暴露成 500。
            Err(e) => {
                tracing::warn!(error = %e, "读取 refresh 链失败，按未知链处理");
                Ok(None)
            }
        }
    }

    async fn revoke_sid_chain(&self, user_id: &str, sid: &str) -> Result<u64, AdminError> {
        if sid.is_empty() {
            return Ok(0);
        }
        let now = now_ms();
        let user_id = user_id.to_string();
        let sid = sid.to_string();
        let (n_refresh, n_access) = self
            .db()
            .with_tx(move |conn| async move {
                // 1) refresh 链：幂等置位 revoked_at（已吊销的行不再更新）。
                let n_refresh = conn
                    .execute(
                        "UPDATE identity_refresh SET revoked_at = ?1 \
                         WHERE sid = ?2 AND revoked_at IS NULL",
                        Params::new(vec![Param::Int(now), Param::Text(sid.clone())]),
                    )
                    .await?;
                // 2) access 会话：与平台 repo `revoke_by_sid` 同语句，删除同 sid 的 access 行，
                //    使后续同 sid 的 access token 立即失效。
                let n_access = conn
                    .execute(
                        "DELETE FROM sessions WHERE user_id = ?1 AND sid = ?2",
                        Params::new(vec![Param::Text(user_id.clone()), Param::Text(sid.clone())]),
                    )
                    .await?;
                Ok::<_, wxlike_platform::PlatformError>((n_refresh, n_access))
            })
            .await
            .map_err(|e| AdminError::upstream(502, format!("吊销平台会话失败: {e}")))?;
        Ok((n_refresh + n_access) as u64)
    }
}
