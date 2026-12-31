//! #545 阶段 1：刷新轮换 / 登出的同事务辅助（P1-1、P2-1、P2-5）。
//!
//! 本模块承载会话域内“在同一事务连接上签发 / 吊销会话”的共享步骤：
//! `impl Platform` 的原子登出方法，以及两个只吃 `&StorageConnection` 的自由
//! helper。`insert_session_on` 供登录/设备签发与用户面、admin 面刷新轮换复用，
//! `revoke_access_on_replay` 供用户面与 admin 面重放吊销复用；轮换事务闭包内
//! 只能使用传入的 `c`，不能再 `acquire()` 开第二条连接（SQLite 同线程重入
//! Mutex 会死锁）。

use crate::domain::repo::sessions::BackendSessionsRepo;
use crate::domain::repo::users::BackendUsersRepo;
use crate::error::{PlatformError, Result};
use crate::storage::sql_port::StorageSqlExec;
use crate::storage::StorageConnection;
use crate::Platform;
use wxlike_identity::refresh;
use wxlike_persistence::NewSession;

impl Platform {
    /// `/api/logout` 的原子登出（P2-1）：按当前 access 摘要定位 sid，在同一事务内
    /// 完成 `sessions` 删除 + `identity_session_meta` 清理 + refresh 链吊销 +
    /// step-up 清理（语义以 identity [`wxlike_identity::session::logout_with`] 为准）。
    /// 无 sid 的旧会话退化为仅删 access 行；摘要行已不存在时也按删除处理，
    /// 保持登出幂等（未知令牌同样返回成功，不把登出变成存在性探测面）。
    pub(crate) async fn logout_current_session(&self, user_id: &str, token: &str) -> Result<()> {
        let digest = crate::auth::token_digest(token);
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        let sid = BackendSessionsRepo::new(&c).sid_by_token(&digest).await?;
        let Some(sid) = sid.filter(|s| !s.is_empty()) else {
            BackendSessionsRepo::new(&c)
                .delete_by_token(&digest)
                .await?;
            return Ok(());
        };
        match wxlike_identity::session::logout_with(&StorageSqlExec(&c), user_id, &sid, now).await {
            Ok(_) => Ok(()),
            // 摘要行在同事务内已不存在/归属不符：退化为按摘要删除，保持幂等 204。
            Err(wxlike_identity::IdError::NotFound(_)) => {
                BackendSessionsRepo::new(&c)
                    .delete_by_token(&digest)
                    .await?;
                Ok(())
            }
            Err(err) => Err(PlatformError::from(err)),
        }
    }
}

/// 在给定连接（`acquire` 连接或 `with_tx` 事务连接）上签发一条 access 会话。
///
/// 抽成自由函数是为了让刷新轮换在**同一个事务**里完成"轮换 + 签发新 access +
/// sid 挂接 + 清理旧 access"（P2-5）：事务闭包内只能用传入的 `c`，不能再
/// `self.db().acquire()` 开第二条连接（SQLite 同线程重入 Mutex 会死锁）。
/// audience 校验、注销/封禁闸门、摘要落库都在同一连接上完成。
pub(crate) async fn insert_session_on(
    c: &StorageConnection,
    user_id: &str,
    ttl_ms: u64,
    device_id: &str,
    device_name: &str,
    ip: &str,
    audience: &str,
) -> Result<String> {
    let audience = match audience {
        "user" | "admin" => audience,
        _ => {
            return Err(PlatformError::BadInput(
                "audience must be \"user\" or \"admin\"",
            ))
        }
    };
    let token = crate::auth::random_hex(crate::auth::TOKEN_BYTES);
    let token_digest = crate::auth::token_digest(&token);
    let sid = crate::auth::random_hex(6);
    let now = wxlike_core::types::now_ms() as i64;
    // 注销后的账号不得再拿到任何会话（#114）。刷新链也在 `logout_all`
    // 里一并作废，这里是第二道：即便有人手工插了一行会话、或哪条路径
    // 漏判，签发环节也拒绝。
    if !BackendUsersRepo::new(c).active_exists(user_id).await? {
        return Err(PlatformError::NotFound);
    }
    // G02-09 治理闸门（集成请求 REQ-G00-governance-session-linkage）：
    // 被封禁/停用的账号不再签发任何会话——登录、设备重登、内部签发全部
    // 经过这一个咽喉。临时封禁到期自动放行（域内惰性判定）。
    crate::domain::repo::sessions::ensure_active_port(c, user_id, now).await?;
    BackendSessionsRepo::new(c)
        .insert(&NewSession {
            token: &token_digest,
            user_id,
            created_at: now,
            expires_at: now.saturating_add(ttl_ms as i64),
            sid: Some(&sid),
            device_id,
            device_name,
            ip,
            last_seen: now,
            audience,
        })
        .await?;
    Ok(token)
}

/// 重放命中时在同一事务内按 refresh 行的 `user_id + 链 sid` 删除平台 access
/// 会话（P1-1）。user 面与 admin 面旋转共用，避免两处清理逻辑漂移。
pub(crate) async fn revoke_access_on_replay(
    c: &StorageConnection,
    raw: &str,
    sid: &str,
) -> Result<()> {
    if let Some(row) = refresh::find_with(&StorageSqlExec(c), raw).await? {
        BackendSessionsRepo::new(c)
            .revoke_by_sid(&row.user_id, sid)
            .await?;
    }
    Ok(())
}
