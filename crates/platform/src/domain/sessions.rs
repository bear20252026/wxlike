//! P4 设备管理（合同 §3.1「设备列表、远程下线」）。
//!
//! 与 `devices` 模块的区别：那边是**推送令牌**（哪个 token 该收通知），
//! 这边是**登录会话**（哪台设备还持有有效凭证）。产品上两者合成一页"设备
//! 管理"，数据面必须分开——换手机时推送令牌立刻失效，但旧会话要用户主动踢。
//!
//! 会话对外只暴露 `sid`（12 hex），**永不返回 token**：页面能下线设备，
//! 但拿不到能冒用的凭证。`current` 标记当前设备，前端据此禁止"踢自己"
//! 的误操作（虽然服务端也允许，等于登出）。
//!
//! 远程下线的语义是**立即失效**：删行即失效（token 查询直接落空），不依赖
//! 过期时间——这是 ADR-10 选 DB session 而非无状态 JWT 的核心理由。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::sessions`]。

use crate::domain::repo::sessions::{lookup_live, BackendSessionsRepo};
use crate::domain::sessions_tx::{insert_session_on, revoke_access_on_replay};
use crate::error::{PlatformError, Result};
use crate::storage::sql_port::StorageSqlExec;
use crate::Platform;
use serde::Serialize;
use wxlike_identity::refresh::{self, Rotated};
use wxlike_identity::IdError;

/// device_id 的长度上限（客户端生成串，超长按畸形拒绝）。
const DEVICE_ID_MAX_LEN: usize = 64;

/// 下线设备要求的 step-up 用途（封闭集合里的一个）。
pub const STEP_UP_DEVICE_REVOKE: &str = "device.revoke";

/// 身份域错误 → 平台错误。规则在 features crate 里，这里只做类型搬运；
/// HTTP 状态由既有的 `From<PlatformError> for ApiError` 统一决定。
impl From<IdError> for PlatformError {
    fn from(err: IdError) -> Self {
        match err {
            IdError::BadInput(msg) => Self::BadInput(msg),
            IdError::Unauthorized(_) | IdError::Expired => Self::Unauthorized,
            IdError::Forbidden(_) => Self::Forbidden,
            IdError::NotFound(_) => Self::NotFound,
            IdError::Conflict(msg) => Self::Conflict(msg.to_string()),
            IdError::RateLimited { retry_after_ms } => Self::RateLimited {
                retry_after_ms: retry_after_ms.max(0) as u64,
            },
            // 库里的一行读不出合法状态：这是服务端的数据完整性问题，
            // 绝不能折成任何一种"看起来还行"的作业状态糊过去（#114）。
            IdError::Corrupt(what) => Self::Internal(format!("corrupt stored row: {what}")),
            IdError::Db(e) => Self::Sqlite(e),
            IdError::Storage(msg) => Self::Storage(msg),
            IdError::Json(e) => Self::Codec(e),
        }
    }
}

/// 刷新链里与设备相关的那部分（对外形状）。
#[derive(Serialize, Debug)]
pub struct RefreshReply {
    pub user_id: String,
    pub sid: String,
    pub device_id: String,
    pub token: String,
    pub refresh_token: String,
    pub expires_at: i64,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct SessionRow {
    pub sid: String,
    pub device_id: String,
    pub device_name: String,
    pub ip: String,
    pub created_at: i64,
    pub last_seen: i64,
    pub current: bool,
}

impl Platform {
    /// Issues a session token valid for `ttl_ms` (0 = already expired, used by
    /// tests to cover the expiry path without sleeping).
    pub(crate) async fn create_session(&self, user_id: &str, ttl_ms: u64) -> Result<String> {
        self.create_session_for_device(user_id, ttl_ms, "", "", "")
            .await
    }

    /// 带设备信息的会话（P4 设备管理页：按设备下线、看最近活跃）。
    /// 设备字段为空时与老会话等价，只多一个 `sid` 供设备页寻址。
    /// 默认签发 `audience="user"`；admin 面走 [`Self::create_session_for_device_audience`]。
    pub(crate) async fn create_session_for_device(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device_id: &str,
        device_name: &str,
        ip: &str,
    ) -> Result<String> {
        self.create_session_for_device_audience(user_id, ttl_ms, device_id, device_name, ip, "user")
            .await
    }

    /// 与 [`Self::create_session_for_device`] 同一条签发链，仅 audience 可参数化
    /// （`"user"` / `"admin"`）。不重写会话逻辑：注销/封禁闸门、sid、摘要落库都复用。
    pub(crate) async fn create_session_for_device_audience(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device_id: &str,
        device_name: &str,
        ip: &str,
        audience: &str,
    ) -> Result<String> {
        let c = self.db().acquire();
        insert_session_on(&c, user_id, ttl_ms, device_id, device_name, ip, audience).await
    }

    /// Resolves a token to its user, dropping the row when it has expired.
    /// The column holds [`crate::auth::token_digest`] output; the raw token never
    /// touches the database (AR-3/H-2).
    ///
    /// 注销（#114）：连 `users` 表并要求 `deleted_at IS NULL`。删会话行是
    /// `request_delete` 干的，这里是**第二道**——别的实例或别的写入方留下的会话行、
    /// 以及"清账与建行之间"的任何窗口，都不该让一个已注销账号再认证成功。
    pub(crate) async fn lookup_token(&self, token: &str) -> Result<Option<String>> {
        let token = crate::auth::token_digest(token);
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        lookup_live(&c, &token, now).await
    }

    /// 按归一化手机号解析活跃用户 id（短信登录校验通过后、签发会话前的账号解析，
    /// #636 P1：不能把 E.164 手机号本身直接当 `user_id` 落会话）。
    /// 注销/不存在返回 `Ok(None)`；调用方据此 fail-closed 回 401，不自动建号。
    ///
    /// 公开面走 [`crate::facade::AccountSessions::find_user_id_by_phone`] trait 门面，
    /// 本 inherent 方法保持 `pub(crate)`，不增长 `impl Platform` 的 pub 方法面
    /// （`scripts/platform_surface_audit.py --max-pub 0`）。
    pub(crate) async fn find_user_id_by_phone(&self, phone: &str) -> Result<Option<String>> {
        let c = self.db().acquire();
        crate::domain::repo::users::find_id_by_phone(&c, phone).await
    }

    pub(crate) async fn revoke_session(&self, token: &str) -> Result<()> {
        let token = crate::auth::token_digest(token);
        let c = self.db().acquire();
        BackendSessionsRepo::new(&c).delete_by_token(&token).await?;
        Ok(())
    }

    /// 该用户全部有效会话，最近活跃在前。过期行顺手清掉。
    pub(crate) async fn sessions_of(
        &self,
        user_id: &str,
        current_token: &str,
    ) -> Result<Vec<SessionRow>> {
        let now = wxlike_core::types::now_ms() as i64;
        let digest = crate::auth::token_digest(current_token);
        let records = {
            let c = self.db().acquire();
            BackendSessionsRepo::new(&c)
                .list_for_user(user_id, now)
                .await?
        };
        Ok(records
            .into_iter()
            .map(|r| SessionRow {
                sid: r.sid.unwrap_or_default(),
                device_id: r.device_id,
                device_name: r.device_name,
                ip: r.ip,
                created_at: r.created_at,
                last_seen: r.last_seen,
                // 列里是摘要（AR-3/H-2），比对也要用摘要
                current: r.token == digest,
            })
            .collect())
    }

    /// 按 sid 下线一台设备。返回是否命中（不存在/已过期 → false，不报错，
    /// 避免把 sid 变成存在性探测面）。
    pub(crate) async fn revoke_session_by_sid(&self, user_id: &str, sid: &str) -> Result<bool> {
        if sid.is_empty() || sid.len() > 32 {
            return Err(PlatformError::BadInput("sid malformed"));
        }
        let c = self.db().acquire();
        let n = BackendSessionsRepo::new(&c)
            .revoke_by_sid(user_id, sid)
            .await?;
        Ok(n > 0)
    }

    /// 下线除当前设备外的全部会话（"一键退出其他设备"）。
    pub(crate) async fn revoke_other_sessions(
        &self,
        user_id: &str,
        keep_token: &str,
    ) -> Result<usize> {
        // keep 参数同样要以摘要比对，否则会把当前会话一并删掉（AR-3/H-2）
        let keep = crate::auth::token_digest(keep_token);
        let c = self.db().acquire();
        let n = BackendSessionsRepo::new(&c)
            .revoke_others(user_id, &keep)
            .await?;
        Ok(n)
    }

    /// 会话的 `sid`（刷新链按 sid 归组）。
    pub(crate) async fn session_sid(&self, token: &str) -> Result<Option<String>> {
        let digest = crate::auth::token_digest(token);
        let c = self.db().acquire();
        BackendSessionsRepo::new(&c).sid_by_token(&digest).await
    }

    /// 登录成功后签发首枚刷新令牌（与访问会话同 sid，便于一起撤销）。
    pub(crate) async fn issue_refresh(
        &self,
        user_id: &str,
        sid: &str,
        device_id: &str,
    ) -> Result<String> {
        self.issue_refresh_audience(user_id, sid, device_id, wxlike_identity::Audience::User)
            .await
    }

    /// 与 [`Self::issue_refresh`] 同一条刷新链，仅 audience 可参数化
    /// （`user` / `admin`）；SQL 仍走 identity `refresh::issue_with`，不建第二套表。
    pub(crate) async fn issue_refresh_audience(
        &self,
        user_id: &str,
        sid: &str,
        device_id: &str,
        audience: wxlike_identity::Audience,
    ) -> Result<String> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        crate::domain::repo::sessions::issue_refresh_audience(
            &c, user_id, sid, device_id, audience, now,
        )
        .await
    }

    /// 成对签发 access 会话 + 首枚 refresh 令牌（同一 sid），**同一事务**提交
    /// （#635 P1-5）：access 落库、sid 回读、refresh 链签发任一步失败都整体回滚，
    /// 不留"有 access 无 refresh"或反之的半截会话。facade 登录/扫码成对签发走这里。
    pub(crate) async fn issue_session_pair_for_device(
        &self,
        user_id: &str,
        ttl_ms: u64,
        device_id: &str,
        device_name: &str,
        ip: &str,
        audience: wxlike_identity::Audience,
    ) -> Result<(String, String, String)> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        // 闭包内先借 audience 取 &str 写会话，借用结束后再按值移动给 refresh 签发。
        let audience_str = audience.as_str();
        let access = insert_session_on(
            &c,
            user_id,
            ttl_ms,
            device_id,
            device_name,
            ip,
            audience_str,
        )
        .await?;
        let digest = crate::auth::token_digest(&access);
        let sid = BackendSessionsRepo::new(&c)
            .sid_by_token(&digest)
            .await?
            .ok_or_else(|| PlatformError::Internal("issued session missing sid".into()))?;
        let refresh = crate::domain::repo::sessions::issue_refresh_audience(
            &c, user_id, &sid, device_id, audience, now,
        )
        .await?;
        Ok((access, sid, refresh))
    }

    /// 轮换刷新令牌：旧访问会话作废，发新访问会话 + 新刷新令牌。
    ///
    /// 重放检测在 [`refresh::rotate`] 里：旧令牌第二次出现即作废整条链。
    /// 这里的顺序是"先轮换、再换会话"——轮换失败就不该留下新会话。
    pub(crate) async fn rotate_refresh(&self, raw: &str, ip: &str) -> Result<(Rotated, String)> {
        let now = wxlike_core::types::now_ms() as i64;
        let ttl_ms = self.options().session_ttl_ms;
        let c = self.db().acquire();
        // P2-5：轮换状态机、重放吊销、新 access 签发、sid 挂接与旧 access 清理
        // 复用同一条借出连接；不在闭包内再开第二条连接（SQLite 同线程重入 Mutex 会死锁）。
        let outcome = refresh::rotate_outcome_with(&StorageSqlExec(&c), raw, now).await?;
        // P1-1：用户面重放同样在本事务删除平台 access（与 admin 面共用 helper）。
        if let refresh::RotateOutcome::Rejected(refresh::RotateReject::Replay { sid }) = &outcome {
            revoke_access_on_replay(&c, raw, sid).await?;
        }
        let token = match &outcome {
            refresh::RotateOutcome::Rotated(rotated) => {
                let device_name =
                    crate::domain::repo::sessions::device_name_by_sid(&c, &rotated.sid)
                        .await?
                        .unwrap_or_default();
                let token = insert_session_on(
                    &c,
                    &rotated.user_id,
                    ttl_ms,
                    &rotated.device_id,
                    &device_name,
                    ip,
                    "user",
                )
                .await?;
                let digest = crate::auth::token_digest(&token);
                crate::domain::repo::sessions::update_sid(&c, &digest, &rotated.sid).await?;
                crate::domain::repo::sessions::delete_by_sid_except_token(
                    &c,
                    &rotated.sid,
                    &digest,
                )
                .await?;
                token
            }
            refresh::RotateOutcome::Rejected(_) => String::new(),
        };
        // 保持既有错误映射：Rejected 经 into_result 折成 Unauthorized/Expired 等；
        // 拒绝路径在 `?` 处提前返回，不会用到占位空 token。
        let rotated = outcome.into_result()?;
        Ok((rotated, token))
    }

    /// 作用域刷新旋转（adminx 管理面）：与 [`Self::rotate_refresh`] 同一条 identity
    /// 轮换链（条件 UPDATE 一次性消费、重放吊销整链、同 sid 续链），唯一区别是新
    /// access 按链上真实 `audience` 签发——admin 链出新 admin access，不降级成 user。
    /// audience 一致性由 facade 预检；这里只信任 identity 行保留的 `rotated.audience`
    /// （`mint_successor_with` 原样复制，客户端无法改写）。
    ///
    /// 重放（旧 refresh 二次使用 / 并发抢用失败）在**第一个事务内**除
    /// `identity_refresh.revoked_at` 外，再把平台 `sessions` 按 `user_id + sid`
    /// 一并删除，整链原子吊销；admin/user 链 sid 不同，互不牵连。
    pub(crate) async fn rotate_refresh_audience(
        &self,
        raw: &str,
        ip: &str,
    ) -> Result<(Rotated, String)> {
        let now = wxlike_core::types::now_ms() as i64;
        let ttl_ms = self.options().session_ttl_ms;
        let c = self.db().acquire();
        // P2-5：与用户面同一连接——轮换 + 重放吊销 + 新 access + sid 挂接 +
        // 旧 access 清理落在同一批语句上，失败整体回滚，不留半截新会话。
        let outcome = refresh::rotate_outcome_with(&StorageSqlExec(&c), raw, now).await?;
        if let refresh::RotateOutcome::Rejected(refresh::RotateReject::Replay { sid }) = &outcome {
            // identity 已在本事务 revoke_sid_with（revoked_at）；平台 access
            // 按 user_id+sid 同事务删除（P1-1，与用户面共用 helper）。
            revoke_access_on_replay(&c, raw, sid).await?;
        }
        let token = match &outcome {
            refresh::RotateOutcome::Rotated(rotated) => {
                let device_name =
                    crate::domain::repo::sessions::device_name_by_sid(&c, &rotated.sid)
                        .await?
                        .unwrap_or_default();
                // 新 access 沿用链上 audience（admin 链 → admin access）。
                let token = insert_session_on(
                    &c,
                    &rotated.user_id,
                    ttl_ms,
                    &rotated.device_id,
                    &device_name,
                    ip,
                    rotated.audience.as_str(),
                )
                .await?;
                let digest = crate::auth::token_digest(&token);
                crate::domain::repo::sessions::update_sid(&c, &digest, &rotated.sid).await?;
                crate::domain::repo::sessions::delete_by_sid_except_token(
                    &c,
                    &rotated.sid,
                    &digest,
                )
                .await?;
                token
            }
            refresh::RotateOutcome::Rejected(_) => String::new(),
        };
        let rotated = match outcome {
            refresh::RotateOutcome::Rotated(rotated) => rotated,
            refresh::RotateOutcome::Rejected(reject) => {
                // 重放单独成类（facade 可精确匹配）；其余拒绝（未知/吊销/过期/
                // 会话消失/临时认证）仍映射为既有 Unauthorized/Expired。
                return Err(match reject {
                    refresh::RotateReject::Replay { sid } => PlatformError::RefreshReplayed { sid },
                    other => PlatformError::from(IdError::from(other)),
                });
            }
        };
        // Rejected 已在上面提前 return；走到这里必为 Rotated，token 为真实新 access。
        Ok((rotated, token))
    }

    /// 授予一次 step-up（密码或 TOTP 已在上层校验过）。
    pub(crate) async fn grant_step_up(
        &self,
        user_id: &str,
        sid: &str,
        purpose: &str,
    ) -> Result<i64> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        crate::domain::repo::sessions::grant_step_up(&c, user_id, sid, purpose, now).await
    }

    /// 消费一次 step-up（单次有效）。
    pub(crate) async fn consume_step_up(
        &self,
        user_id: &str,
        sid: &str,
        purpose: &str,
    ) -> Result<()> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        crate::domain::repo::sessions::consume_step_up(&c, user_id, sid, purpose, now).await
    }

    /// 下线一台设备：删会话 + 作废该设备全部刷新令牌。
    ///
    /// 两步收敛进**同一事务**（#635 P1-5）：会话删除与刷新链吊销要么一起提交，
    /// 要么一起回滚，避免"会话已删但刷新链仍有效"的续期窗口。
    pub(crate) async fn revoke_device_sessions(
        &self,
        user_id: &str,
        device_id: &str,
    ) -> Result<usize> {
        if device_id.is_empty() || device_id.len() > DEVICE_ID_MAX_LEN {
            return Err(PlatformError::BadInput("device_id malformed"));
        }
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        let n = BackendSessionsRepo::new(&c)
            .delete_by_device(user_id, device_id)
            .await?;
        crate::domain::repo::sessions::revoke_device_refresh(&c, user_id, device_id, now).await?;
        Ok(n)
    }

    /// 撤销指定 sid 时同步作废它的刷新链（否则刷新能把会话续回来）。
    pub(crate) async fn revoke_refresh_of_sid(&self, sid: &str) -> Result<usize> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        crate::domain::repo::sessions::revoke_sid_refresh(&c, sid, now).await
    }

    /// 记录活跃时间（登录、设备页访问、关键操作时调用）。
    pub(crate) async fn touch_session(&self, token: &str) -> Result<()> {
        let token = crate::auth::token_digest(token);
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        BackendSessionsRepo::new(&c).touch(&token, now).await?;
        Ok(())
    }
}

/// 让被撤销的设备立刻清本地缓存：`session.revoked` 不进消息类型注册表，
/// 因此只在在线连接上飘过，不落进任何会话时间线。
pub(crate) fn cache_clear_envelope(user_id: &str, device_id: &str) -> wxlike_core::Envelope {
    let mut env = crate::system_envelope(
        &format!("sys-{user_id}"),
        "system",
        vec![user_id.to_string()],
        "",
    );
    env.body = wxlike_core::MsgBody::Custom {
        kind: "session.revoked".into(),
        payload: serde_json::json!({
            "device_id": device_id,
            "at_ms": wxlike_core::types::now_ms(),
        }),
    };
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn find_user_id_by_phone_resolves_active_account_only() {
        let platform = Platform::in_memory().expect("in-memory platform");
        let uid = platform.register("phone-user", "pw123456").await.unwrap();
        {
            let c = platform.db().acquire();
            c.execute(
                "UPDATE users SET phone = ?1 WHERE id = ?2",
                crate::storage::params!["+8613800138000", &uid],
            )
            .await
            .unwrap();
        }
        assert_eq!(
            platform
                .find_user_id_by_phone("+8613800138000")
                .await
                .unwrap(),
            Some(uid)
        );
        assert!(platform
            .find_user_id_by_phone("+8613800138999")
            .await
            .unwrap()
            .is_none());
    }
}
