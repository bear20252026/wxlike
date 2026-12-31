//! WP-02 friend relations: request -> accept/decline, address book, remarks,
//! incremental sync cursor, and the system envelopes pushed through the hub.
//!
//! Model: `friends` stores **two rows per friendship** (a->b and b->a) written
//! in one transaction, so each side can hold its own remark. `contact_log` is
//! the append-only source for `/api/friends/changes?since=<seq>`.
//!
//! Authorization rule: a request is always attributed to the authenticated
//! caller — the body cannot name another `from_uid` (WP-02 A3).
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::relations_mount::repo::friends`]。

use serde::Serialize;
use wxlike_platform::error::{PlatformError, Result};
use wxlike_platform::validate;
use wxlike_platform::{AccountRecovery, Platform};
// `find_id_by_name` 是 wxlike-persistence `UsersRepo` trait 的方法；
// `BackendUsersRepo` 实现了它，但 trait 必须在作用域内才能调用。

use crate::relations_mount::repo::friends::{
    accept_request, are_friends, changes, changes_head, decline_request, delete_friend,
    ensure_friend, friends, incoming_requests, insert_request, log, outgoing_requests,
    reopen_request, request_by_id, request_by_pair, set_remark, user_exists,
};
use wxlike_platform::domain::repo::users::{self as users_repo, BackendUsersRepo};

/// 好友申请行；状态机在领域层，仓储层只负责存取。
///
/// 领域视图与仓储记录**共用这一个结构**：两者字段完全一致，拆成
/// `RequestRow` + `RequestRecord` 只多出两份逐字段搬运。`RequestRow`
/// 保留为别名，序列化字段名与顺序不变。
#[derive(Serialize)]
pub struct RequestRecord {
    pub id: String,
    pub from_uid: String,
    pub to_uid: String,
    pub message: String,
    pub status: String,
    pub created_at: i64,
}

pub type RequestRow = RequestRecord;

/// 通讯录行；`tags` 已从 JSON 解成数组，`starred` 已从 0/1 解成布尔。
///
/// 移动端真实化（2026-12）：`nickname/avatar/signature/gender/region` 由仓储
/// 层一次性 JOIN `users` 带出，客户端一次 `GET /api/friends` 即可渲染通讯录，
/// 不再对每个好友串行 `GET /api/profile/{id}`（消除 N+1）。
///
/// 隐私边界：这里**不包含 phone**。手机号只在本人 `/api/me` 与本人 profile
/// 返回；好友列表是"已建立好友关系"作用域内的批量投影，signature/gender/region
/// 作为通讯录展示字段对好友可见（与单用户公开 profile 的严格矩阵不同，差异见
/// `profile_visibility.rs` 模块文档）。
#[derive(Serialize)]
pub struct FriendRecord {
    pub friend_id: String,
    pub remark: String,
    pub source: String,
    pub created_at: i64,
    /// P3 关系元数据（成员私有）：星标 / 标签(数组) / 分组名。
    pub starred: bool,
    pub tags: serde_json::Value,
    pub friend_group: String,
    /// 对方昵称（users.name）；账号缺失时为空串。
    pub nickname: String,
    /// 对方头像 media_id/URL。
    pub avatar: String,
    /// 对方签名（好友关系作用域内的通讯录展示字段）。
    pub signature: String,
    /// 对方性别展示字段。
    pub gender: String,
    /// 对方地区展示字段。
    pub region: String,
}

pub type FriendRow = FriendRecord;

/// 加好友目标解析失败的语义分类；handler 据此映射成稳定错误码，
/// 而不是返回 200 空对象或把"未命中"与"格式错"混为一谈。
#[derive(Debug)]
pub(crate) enum FriendTargetError {
    /// 三种目标（user_id/handle/phone）一个都没给，或给了多个。
    Required,
    /// 目标格式不合法（如手机号位数不对、user_id 非 hex）。
    BadFormat(&'static str),
    /// 解析后不存在/已注销。handle 与 phone 的未命中统一成这一个码，
    /// 不向调用方区分"号不存在"与"手机号未注册"，避免枚举。
    NotFound,
    /// 手机号查找触发 per-user 限流；`retry_after_ms` 供 429 响应。
    RateLimited { retry_after_ms: u64 },
    /// 存储层故障（区别于"目标不存在"，handler 映射 500 而非 404）。
    Internal,
}

#[derive(Serialize)]
pub struct ChangeRow {
    pub seq: i64,
    pub subject_id: String,
    pub kind: String,
    pub changed_at: i64,
}

pub(crate) async fn display_name(p: &Platform, user_id: &str) -> String {
    p.profile_of(user_id)
        .await
        .map(|x| x.name)
        .unwrap_or_default()
}

impl crate::relations_mount::RelationsService {
    /// Creates (or reuses) the pending request from `from_uid` to `to_uid`.
    /// Returns `(request_id, recipient_id)`.
    pub(crate) async fn send_friend_request(
        &self,
        from_uid: &str,
        to_uid: &str,
        message: &str,
    ) -> Result<(String, String)> {
        // P3 ADR-24: 拉黑是好友申请的前置闸门
        if self.is_blocked(from_uid, to_uid).await? {
            return Err(PlatformError::Forbidden);
        }
        let from_uid = validate::id(from_uid)?.to_string();
        let to_uid = validate::id(to_uid)?.to_string();
        let message = validate::note(message)?.to_string();
        if from_uid == to_uid {
            return Err(PlatformError::BadInput("cannot add yourself"));
        }
        let id = wxlike_platform::auth::random_hex(8);
        let now = wxlike_core::types::now_ms() as i64;
        // 申请行 + 双向 contact_log 必须在同一事务内提交（#635 P1-5）：
        // 任一日志写失败都回滚申请，避免"有申请无日志"或半条申请。
        self.db()
            .with_tx(move |c| async move {
                if !user_exists(&c, &to_uid).await? {
                    return Err(PlatformError::NotFound);
                }
                if let Some((existing_id, status)) = request_by_pair(&c, &from_uid, &to_uid).await?
                {
                    // Re-adding someone you already added: idempotent for the caller but
                    // never a second inbox entry.
                    if status == "pending" || status == "accepted" {
                        return Err(PlatformError::Conflict("request".into()));
                    }
                    reopen_request(&c, &existing_id, &message, now).await?;
                    log(&c, &to_uid, &from_uid, "request", now).await?;
                    log(&c, &from_uid, &to_uid, "request", now).await?;
                    return Ok((existing_id, to_uid.clone()));
                }
                insert_request(&c, &id, &from_uid, &to_uid, &message, now).await?;
                // Both sides log it: the sender's other devices need to learn that a
                // request exists, not just the recipient.
                log(&c, &to_uid, &from_uid, "request", now).await?;
                log(&c, &from_uid, &to_uid, "request", now).await?;
                Ok((id.clone(), to_uid.clone()))
            })
            .await
    }

    /// 把加好友请求里的三种目标（`user_id` / WxLike 号 `handle` / 手机号
    /// `phone`）统一解析成 `user_id`。
    ///
    /// 安全与反枚举（移动端真实化任务 #3）：
    /// * 三种目标**互斥且至少一个**，否则 [`FriendTargetError::Required`]；
    /// * `user_id` 走 [`validate::id`] + 存在性校验，保持旧 `to_user_id` 语义；
    /// * `handle` 即登录名 `users.name`，只查活跃账号（`deleted_at IS NULL`）；
    /// * `phone` 先归一化校验，再走**鉴权 + per-user 限流**：复用 wxlike-risk
    ///   的 `FriendRequest` 动作（1h 窗口，默认 30 次节流 / 100 次拒绝），专用
    ///   键 `phone-lookup:{me}` 与端点级中间件桶（键=user_id）隔离；命中与未命中
    ///   都计数，防止"只在未命中时计数"被绕过。未命中统一返回
    ///   [`FriendTargetError::NotFound`]，不向调用方区分"号不存在"与"手机号未注册"。
    ///
    /// 本方法只做解析；真正的申请落库仍由 [`Self::send_friend_request`] 完成，
    /// 后者会再做拉黑/自己/重复申请等校验。
    pub(crate) async fn resolve_friend_target(
        &self,
        me: &str,
        user_id: Option<&str>,
        handle: Option<&str>,
        phone: Option<&str>,
    ) -> std::result::Result<String, FriendTargetError> {
        let provided = [user_id.is_some(), handle.is_some(), phone.is_some()]
            .into_iter()
            .filter(|present| *present)
            .count();
        if provided != 1 {
            return Err(FriendTargetError::Required);
        }
        if let Some(uid) = user_id {
            let uid = validate::id(uid).map_err(|_| FriendTargetError::BadFormat("user_id"))?;
            let c = self.db().acquire();
            let exists = user_exists(&c, uid)
                .await
                .map_err(|_| FriendTargetError::Internal)?;
            if !exists {
                return Err(FriendTargetError::NotFound);
            }
            return Ok(uid.to_string());
        }
        if let Some(h) = handle {
            let h = validate::handle(h).map_err(|_| FriendTargetError::BadFormat("handle"))?;
            let c = self.db().acquire();
            let repo = BackendUsersRepo::new(&c);
            let found = repo
                .find_id_by_name(h, false, None)
                .await
                .map_err(|_| FriendTargetError::Internal)?;
            return found.ok_or(FriendTargetError::NotFound);
        }
        // 仅剩 phone 分支。
        let raw = phone.unwrap_or_default();
        let normalized =
            validate::normalize_phone(raw).map_err(|_| FriendTargetError::BadFormat("phone"))?;
        if normalized.is_empty() {
            return Err(FriendTargetError::Required);
        }
        // 限流闸门在查库之前：Throttle/Deny（FriendRequest 动作不发 captcha
        // 挑战）统一翻译成 429 退避，明确拒绝枚举。
        let key = format!("phone-lookup:{me}");
        if let Err(err) = self
            .risk_gate(wxlike_risk::Action::FriendRequest, &key, None)
            .await
        {
            let retry_after_ms = match err {
                PlatformError::RateLimited { retry_after_ms } => retry_after_ms,
                _ => 60_000,
            };
            return Err(FriendTargetError::RateLimited { retry_after_ms });
        }
        let c = self.db().acquire();
        let found = users_repo::find_id_by_phone(&c, &normalized)
            .await
            .map_err(|_| FriendTargetError::Internal)?;
        // 命中/未命中都记一次：枚举者无法通过"只刷未命中"规避计数。
        let _ = self
            .risk_record(wxlike_risk::Action::FriendRequest, &key)
            .await;
        found.ok_or(FriendTargetError::NotFound)
    }

    pub(crate) async fn load_request(&self, req_id: &str) -> Result<RequestRow> {
        let c = self.db().acquire();
        request_by_id(&c, req_id)
            .await?
            .ok_or(PlatformError::NotFound)
    }

    /// Only the recipient of a pending request may accept it, and the
    /// friendship rows + both contact-log entries commit atomically.
    pub(crate) async fn accept_request(&self, me: &str, req_id: &str) -> Result<RequestRow> {
        let req = self.load_request(req_id).await?;
        if req.to_uid != me {
            return Err(PlatformError::Forbidden);
        }
        if req.status != "pending" {
            return Err(PlatformError::Conflict("request".into()));
        }
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .with_tx(move |conn| async move {
                if !accept_request(&conn, req_id).await? {
                    // lost a race with a concurrent accept/decline
                    return Err(PlatformError::Conflict("request".into()));
                }
                for (a, b) in [
                    (req.from_uid.as_str(), req.to_uid.as_str()),
                    (req.to_uid.as_str(), req.from_uid.as_str()),
                ] {
                    ensure_friend(&conn, a, b, req_id, now).await?;
                    log(&conn, a, b, "accepted", now).await?;
                }
                Ok(req)
            })
            .await
    }

    pub(crate) async fn decline_request(&self, me: &str, req_id: &str) -> Result<RequestRow> {
        let req = self.load_request(req_id).await?;
        if req.to_uid != me {
            return Err(PlatformError::Forbidden);
        }
        if req.status != "pending" {
            return Err(PlatformError::Conflict("request".into()));
        }
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .with_tx(move |conn| async move {
                // #340: the verdict rides on the write itself, like accept above —
                // the pre-check reads outside the lock, so two concurrent declines
                // can both pass it; only the conditional UPDATE picks one winner.
                if !decline_request(&conn, req_id).await? {
                    // lost a race with a concurrent accept/decline
                    return Err(PlatformError::Conflict("request".into()));
                }
                log(&conn, &req.from_uid, &req.to_uid, "declined", now).await?;
                log(&conn, &req.to_uid, &req.from_uid, "declined", now).await?;
                Ok(req)
            })
            .await
    }

    pub(crate) async fn incoming_requests(&self, me: &str) -> Result<Vec<RequestRow>> {
        // The inbox is the pending queue: answered requests (accepted/declined)
        // leave it, which is what makes "decline empties the inbox" observable.
        incoming_requests(&self.db().acquire(), me).await
    }

    pub(crate) async fn outgoing_requests(&self, me: &str) -> Result<Vec<RequestRow>> {
        // Outgoing keeps every status so the sender can see who declined.
        outgoing_requests(&self.db().acquire(), me).await
    }

    pub(crate) async fn friends(&self, me: &str) -> Result<Vec<FriendRow>> {
        friends(&self.db().acquire(), me).await
    }

    pub(crate) async fn are_friends(&self, a: &str, b: &str) -> Result<bool> {
        are_friends(&self.db().acquire(), a, b).await
    }

    pub(crate) async fn set_remark(&self, me: &str, friend: &str, remark: &str) -> Result<()> {
        let friend = validate::id(friend)?.to_string();
        let remark = validate::remark(remark)?.to_string();
        if !set_remark(&self.db().acquire(), me, &friend, &remark).await? {
            return Err(PlatformError::NotFound);
        }
        Ok(())
    }

    /// Mutual removal: both rows and both log entries in one transaction.
    pub(crate) async fn remove_friend(&self, me: &str, other: &str) -> Result<()> {
        let other = validate::id(other)?.to_string();
        let now = wxlike_core::types::now_ms() as i64;
        {
            let c = self.db().acquire();
            if !are_friends(&c, me, &other).await? {
                return Err(PlatformError::NotFound);
            }
        }
        self.db()
            .with_tx(move |conn| async move {
                delete_friend(&conn, me, &other).await?;
                delete_friend(&conn, &other, me).await?;
                for (a, b) in [(me, other.as_str()), (other.as_str(), me)] {
                    log(&conn, a, b, "removed", now).await?;
                }
                Ok(())
            })
            .await
    }

    /// Incremental address-book sync: everything for `me` after `since`.
    pub(crate) async fn changes(&self, me: &str, since: i64, limit: i64) -> Result<Vec<ChangeRow>> {
        Ok(changes(&self.db().acquire(), me, since, limit)
            .await?
            .into_iter()
            .map(|c| ChangeRow {
                seq: c.seq,
                subject_id: c.subject_id,
                kind: c.kind,
                changed_at: c.changed_at,
            })
            .collect())
    }

    /// Highest log sequence, for the client to store as its next cursor.
    pub(crate) async fn changes_head(&self, me: &str) -> Result<i64> {
        changes_head(&self.db().acquire(), me).await
    }
}

#[cfg(test)]
mod mobile_target_tests {
    use super::*;

    /// 手机号查找走专用 per-user 键 `phone-lookup:{me}`，命中与未命中都计数；
    /// 连刷超过风控阈值后必须返回 `RateLimited`（handler 映射 429
    /// FRIEND_LOOKUP_RATE_LIMITED），而不是继续查库或把未命中统一成 404。
    ///
    /// 放在领域层直调，避开 HTTP 中间件按 user_id 键的另一道桶，只验证
    /// 手机号专用限流本身。
    #[tokio::test]
    async fn phone_lookup_is_throttled_on_the_dedicated_user_key() {
        let p = crate::relations_mount::RelationsService::new(std::sync::Arc::new(
            Platform::in_memory().expect("in-memory platform"),
        ));
        // 阈值取运行配置，避免硬编码。未注册手机号每次都返回统一 NotFound
        // （防枚举），但 gate 在查库前、record 在未命中后都计数；连刷到阈值后
        // 必须在查库前转成 RateLimited，而不是继续返回 NotFound。
        let threshold = p.risk().config().friend_request_throttle_at;
        let mut limited = false;
        for _ in 0..(threshold + 5) {
            match p
                .resolve_friend_target("alice", None, None, Some("13900000000"))
                .await
            {
                Ok(_) => {}
                Err(FriendTargetError::NotFound) => {}
                Err(FriendTargetError::RateLimited { .. }) => {
                    limited = true;
                    break;
                }
                Err(other) => panic!("期望限流，实际 {other:?}"),
            }
        }
        assert!(limited, "手机号查找必须在阈值后返回 RateLimited");
    }

    /// 三种目标互斥：一个都不给 / 给多个都归 Required（handler 映射 400）。
    #[tokio::test]
    async fn target_must_be_exactly_one() {
        let p = crate::relations_mount::RelationsService::new(std::sync::Arc::new(
            Platform::in_memory().expect("in-memory platform"),
        ));
        assert!(matches!(
            p.resolve_friend_target("alice", None, None, None).await,
            Err(FriendTargetError::Required)
        ));
        assert!(matches!(
            p.resolve_friend_target("alice", Some("u"), Some("h"), None)
                .await,
            Err(FriendTargetError::Required)
        ));
    }
}
