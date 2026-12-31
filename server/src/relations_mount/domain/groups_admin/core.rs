//! P3 群管理补齐（合同 §3.3）：公告、禁言（全员/单人/定时解除）、
//! 入群审批 + 邀请 token（带过期）、@所有人（owner/admin 限定）。
//!
//! 与 groups.rs 的关系：同一个 `Platform` 的扩展 impl（模块化单体的 crate
//! 内分文件），路由独立注册。禁言的**发送侧拦截**由 hub 接线复用
//! `Platform::is_muted`（P3-8）；此处先落存储面与 HTTP 面。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::relations_mount::repo::groups_admin`]。

use serde::{Deserialize, Serialize};
use wxlike_platform::error::{PlatformError, Result};
use wxlike_platform::validate;
use wxlike_platform::AuditTrail;

use crate::relations_mount::domain::groups::{GroupCacheEntry, ROLE_ADMIN, ROLE_OWNER};
use crate::relations_mount::repo::groups::{
    group_members_version as repo_group_members_version, has_member, lock_group_row,
    members as repo_members, meta_of, role_of as repo_role_of,
};
use crate::relations_mount::repo::groups_admin::{
    all_muted, announcement, cas_join_request_status, delete_member_mute, group_mentions_for_user,
    insert_group_mention, insert_invite, insert_join_request_pending_if_absent,
    insert_member_direct, invite, join_approval, join_requests, lock_join_request_status,
    member_count, mute_until, set_all_muted, set_join_approval, upsert_announcement,
    upsert_member_mute, user_exists,
};

// ---------------------------------------------------------------------------
// 公告
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GroupAnnouncement {
    pub text: String,
    pub media_id: String,
    pub pinned_by: String,
    pub updated_at: i64,
}

/// 一条"@ 我的提及"增量记录（`GET /api/groups/{id}/mentions` 返回）。
/// 只含消息 id 与发送者，不含消息正文——拉取方再按消息 id 取正文。
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct GroupMention {
    pub message_id: String,
    pub group_id: String,
    pub sender_id: String,
    pub created_at: i64,
}

/// 计算邀请过期时间戳（毫秒）。
///
/// ttl 为 `u64`：超 `i64` 时饱和到 `i64::MAX`，再与 `now_ms` 饱和相加，避免
/// `ttl as i64` 回绕成负值（负 `expires_at` 会让邀请立即过期/比较反转，#652 MEDIUM）。
/// 饱和到 `i64::MAX` 表示"远未来过期"，与合法超大 ttl 的业务意图一致。
fn invite_expires_at(now_ms: i64, ttl_ms: u64) -> i64 {
    // 超 i64 的 ttl 饱和到 i64::MAX（远未来过期），避免 `as i64` 回绕成负值。
    // 这里是显式哨兵饱和（非吞错默认；#657 禁的是缺省值/假默认，而非显式饱和哨兵）。
    let ttl_i64 = i64::try_from(ttl_ms).unwrap_or(i64::MAX);
    now_ms.saturating_add(ttl_i64)
}

/// 在给定连接（`acquire` 连接或 `with_tx` 事务连接）上完成"直接加成员"的
/// 全部校验与写入（含群行锁与上限计数）；缓存失效等提交后副作用由调用方负责。
/// 供 `join_by_token` 与 `decide_join_request` 的单事务批准路径复用（#635 P1-5、#652）。
async fn add_member_direct_on(
    c: &wxlike_platform::storage::StorageConnection,
    group: &str,
    user: &str,
) -> Result<()> {
    // 先锁群行（PG FOR UPDATE；SQLite 写事务序列化）：成员计数与插入在同一把
    // 锁内完成，并发邀请/审批直入不会在 READ COMMITTED 下突破成员上限（#652 HIGH 6）。
    // 锁 helper 同时完成群存在性判断，群缺失直接 NotFound。
    lock_group_row(c, group).await?;
    if member_count(c, group).await? as usize
        >= crate::relations_mount::domain::groups::MAX_GROUP_MEMBERS
    {
        return Err(PlatformError::BadInput("group member limit exceeded"));
    }
    if !user_exists(c, user).await? {
        return Err(PlatformError::NotFound);
    }
    let now = wxlike_core::types::now_ms() as i64;
    insert_member_direct(
        c,
        group,
        user,
        crate::relations_mount::domain::groups::ROLE_MEMBER,
        now,
    )
    .await?;
    Ok(())
}

/// `decide_join_request` 事务内终态：区分状态翻转（审计）与幂等重复调用（仅缓存失效/无副作用）。
enum DecideOutcome {
    ApprovedTransition,
    ApprovedIdempotent,
    RejectedTransition,
    RejectedIdempotent,
}

/// 审批分支（事务内，已持群行锁与申请行锁）：approved 幂等并确保成员行存在；
/// pending/rejected 先写成员再 CAS 翻 approved，影响行必须为 1。
async fn decide_approve_in_tx(
    c: &wxlike_platform::storage::StorageConnection,
    group: &str,
    user: &str,
    status: &str,
) -> Result<DecideOutcome> {
    match status {
        "approved" => {
            if !has_member(c, group, user).await? {
                add_member_direct_on(c, group, user).await?;
            }
            Ok(DecideOutcome::ApprovedIdempotent)
        }
        "pending" | "rejected" => {
            add_member_direct_on(c, group, user).await?;
            let changed = cas_join_request_status(c, group, user, status, "approved").await?;
            if changed != 1 {
                return Err(PlatformError::Storage(
                    "join request status changed concurrently".into(),
                ));
            }
            Ok(DecideOutcome::ApprovedTransition)
        }
        other => Err(PlatformError::Storage(format!(
            "unknown join request status: {other}"
        ))),
    }
}

/// 驳回分支（事务内）：rejected 幂等；approved 明确 409（须先移除成员）；pending CAS→rejected。
async fn decide_reject_in_tx(
    c: &wxlike_platform::storage::StorageConnection,
    group: &str,
    user: &str,
    status: &str,
) -> Result<DecideOutcome> {
    match status {
        "rejected" => Ok(DecideOutcome::RejectedIdempotent),
        "approved" => Err(PlatformError::Blocked(
            "join request already approved; remove the member first",
        )),
        "pending" => {
            let changed = cas_join_request_status(c, group, user, "pending", "rejected").await?;
            if changed != 1 {
                return Err(PlatformError::Storage(
                    "join request status changed concurrently".into(),
                ));
            }
            Ok(DecideOutcome::RejectedTransition)
        }
        other => Err(PlatformError::Storage(format!(
            "unknown join request status: {other}"
        ))),
    }
}

/// 审批/拒绝事务主体：锁群行 → 事务内权限 → 锁申请行 → 分派 approve/reject。
async fn decide_join_request_in_tx(
    c: &wxlike_platform::storage::StorageConnection,
    group: &str,
    actor: &str,
    user: &str,
    approve: bool,
) -> Result<DecideOutcome> {
    // 旧 assert_manager 对“群不存在/非管理员”均返 Forbidden；群行锁的 NotFound
    // 显式映射为 Forbidden，保持既有 HTTP 403 语义（其它错误原样传播）。
    lock_group_row(c, group).await.map_err(|e| match e {
        PlatformError::NotFound => PlatformError::Forbidden,
        other => other,
    })?;
    let actor_role = repo_role_of(c, group, actor).await?;
    if actor_role.as_deref() != Some(ROLE_OWNER) && actor_role.as_deref() != Some(ROLE_ADMIN) {
        return Err(PlatformError::Forbidden);
    }
    let status = lock_join_request_status(c, group, user)
        .await?
        .ok_or(PlatformError::NotFound)?;
    if approve {
        decide_approve_in_tx(c, group, user, &status).await
    } else {
        decide_reject_in_tx(c, group, user, &status).await
    }
}

/// token 入群：申请行已存在时按当前状态分支（rejected 永不回退、pending 幂等、approved 补建）。
async fn join_by_token_resolve_status(
    c: &wxlike_platform::storage::StorageConnection,
    group: &str,
    user: &str,
    status: &str,
) -> Result<&'static str> {
    match status {
        "rejected" => Err(PlatformError::Forbidden),
        "pending" => Ok("pending"),
        "approved" => {
            if !has_member(c, group, user).await? {
                add_member_direct_on(c, group, user).await?;
            }
            Ok("joined")
        }
        other => Err(PlatformError::Storage(format!(
            "unknown join request status: {other}"
        ))),
    }
}

/// token 入群：无申请行时按审批开关直入或插入 pending；并发插入败者回读当前状态分支。
async fn join_by_token_create_or_pending(
    c: &wxlike_platform::storage::StorageConnection,
    group: &str,
    user: &str,
) -> Result<&'static str> {
    let approval = join_approval(c, group).await?;
    if approval == 0 {
        add_member_direct_on(c, group, user).await?;
        return Ok("joined");
    }
    let inserted =
        insert_join_request_pending_if_absent(c, group, user, wxlike_core::types::now_ms() as i64)
            .await?;
    if inserted == 1 {
        return Ok("pending");
    }
    let current = lock_join_request_status(c, group, user)
        .await?
        .ok_or_else(|| PlatformError::Storage("join request vanished after insert".into()))?;
    match current.as_str() {
        "pending" => Ok("pending"),
        "rejected" => Err(PlatformError::Forbidden),
        "approved" => {
            if !has_member(c, group, user).await? {
                add_member_direct_on(c, group, user).await?;
            }
            Ok("joined")
        }
        other => Err(PlatformError::Storage(format!(
            "unknown join request status: {other}"
        ))),
    }
}

/// token 入群事务主体：锁群行 → 成员/解散复查 → 锁申请行 → 已有状态分支或新建 pending。
async fn join_by_token_in_tx(
    c: &wxlike_platform::storage::StorageConnection,
    group: &str,
    user: &str,
) -> Result<&'static str> {
    lock_group_row(c, group).await?;
    if has_member(c, group, user).await? {
        return Ok("already_member");
    }
    // 无 group_meta 行的既有群按 ("public", false) 处理（与旧 group_meta_of 一致），
    // 不得因缺 meta 行返回 NotFound；群不存在已由前面的 lock_group_row 保证。
    let dissolved_at = meta_of(c, group)
        .await?
        .and_then(|(_, dissolved_at)| dissolved_at);
    if dissolved_at.is_some() {
        return Err(PlatformError::Blocked("group dissolved"));
    }
    let prior = lock_join_request_status(c, group, user).await?;
    if let Some(status) = prior.as_deref() {
        return join_by_token_resolve_status(c, group, user, status).await;
    }
    join_by_token_create_or_pending(c, group, user).await
}

impl crate::relations_mount::RelationsService {
    pub(crate) async fn set_announcement(
        &self,
        group: &str,
        actor: &str,
        text: &str,
        media_id: &str,
    ) -> Result<()> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor).await?;
        if text.chars().count() > 2_000 {
            return Err(PlatformError::BadInput("announcement too long"));
        }
        upsert_announcement(
            &self.db().acquire(),
            group,
            text,
            media_id,
            actor,
            wxlike_core::types::now_ms() as i64,
        )
        .await?;
        Ok(())
    }

    pub(crate) async fn announcement(&self, group: &str) -> Result<Option<GroupAnnouncement>> {
        let group = validate::id(group)?;
        Ok(announcement(&self.db().acquire(), group)
            .await?
            .map(|r| GroupAnnouncement {
                text: r.text,
                media_id: r.media_id,
                pinned_by: r.pinned_by,
                updated_at: r.updated_at,
            }))
    }

    // ---------------------------------------------------------------------------
    // 禁言（全员 + 单人定时）
    // ---------------------------------------------------------------------------

    pub(crate) async fn set_member_mute(
        &self,
        group: &str,
        actor: &str,
        target: &str,
        until_ms: u64,
    ) -> Result<()> {
        let (group, target) = (validate::id(group)?, validate::id(target)?);
        self.assert_manager(group, actor).await?;
        if !self.is_member(group, target).await? {
            return Err(PlatformError::NotFound);
        }
        let role = self.role_of(group, target).await?;
        if role == "owner" {
            return Err(PlatformError::BadInput("the owner cannot be muted"));
        }
        let c = self.db().acquire();
        // 禁言截止时间为毫秒时间戳，超 i64 时饱和而非回绕成负时间（#635 P2）。
        let until_i64 = i64::try_from(until_ms).unwrap_or(i64::MAX);
        upsert_member_mute(&c, group, target, until_i64).await?;
        Ok(())
    }

    pub(crate) async fn clear_member_mute(
        &self,
        group: &str,
        actor: &str,
        target: &str,
    ) -> Result<()> {
        let (group, target) = (validate::id(group)?, validate::id(target)?);
        self.assert_manager(group, actor).await?;
        if !delete_member_mute(&self.db().acquire(), group, target).await? {
            return Err(PlatformError::NotFound);
        }
        Ok(())
    }

    pub(crate) async fn set_all_mute(&self, group: &str, actor: &str, on: bool) -> Result<()> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor).await?;
        set_all_muted(&self.db().acquire(), group, on).await
    }

    /// 全员禁言的当前状态（#318 遗留缺口的服务端一半）：写入侧只有
    /// `set_all_mute`，读取侧此前只有发送裁决内部查得到，命令面与
    /// 客户端都无从读——这里给一个与公告读取对称的域方法。
    pub(crate) async fn all_muted(&self, group: &str) -> Result<bool> {
        let group = validate::id(group)?;
        all_muted(&self.db().acquire(), group).await
    }

    /// 发送侧裁决（hub 接线复用）：全员禁言对 owner/admin 无效；单人禁言
    /// 按 until_ms 定时解除（到点自然放行，无需 sweeper）。
    pub(crate) async fn is_muted(&self, group: &str, user: &str) -> Result<bool> {
        let group = validate::id(group)?;
        let role = self.role_of(group, user).await?;
        if role == "owner" || role == "admin" {
            return Ok(false);
        }
        if self.all_muted(group).await? {
            return Ok(true);
        }
        let until = mute_until(&self.db().acquire(), group, user).await?;
        Ok(until
            .map(|u| u > wxlike_core::types::now_ms() as i64)
            .unwrap_or(false))
    }

    /// 审批开关（owner/admin 切换；审批开的群 token 入群转请求）。
    pub(crate) async fn set_join_approval(&self, group: &str, actor: &str, on: bool) -> Result<()> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor).await?;
        set_join_approval(&self.db().acquire(), group, on).await
    }

    /// 审批开关当前状态（成员可读，供桌面/客户端设置页回显；非成员 403）。
    pub(crate) async fn join_approval_enabled(&self, group: &str) -> Result<bool> {
        let group = validate::id(group)?;
        Ok(join_approval(&self.db().acquire(), group).await? != 0)
    }

    pub(crate) async fn create_invite(
        &self,
        group: &str,
        actor: &str,
        ttl_ms: u64,
    ) -> Result<GroupInvite> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor).await?;
        let token = wxlike_platform::auth::random_hex(16);
        let expires = invite_expires_at(wxlike_core::types::now_ms() as i64, ttl_ms);
        insert_invite(&self.db().acquire(), &token, group, actor, expires).await?;
        Ok(GroupInvite {
            token,
            group_id: group.to_string(),
            created_by: actor.to_string(),
            expires_at: expires,
        })
    }

    /// token 入群：审批开 → pending 请求；审批关 → 直接入群。
    ///
    /// #652 HIGH 6：成员身份/群状态/申请状态读取、群行与申请行加锁、成员写入与
    /// 申请 UPSERT 全部收敛到同一事务。`rejected` 永远不能凭 token 回退为
    /// `pending`；`pending` 幂等；并发 token 入群/审批不会把已决状态覆回。
    /// 缓存失效在提交后执行。
    async fn join_by_token_tx(&self, token: &str, user: &str) -> Result<(&'static str, String)> {
        let token = validate::id(token)?;
        let user = validate::id(user)?;
        // 邀请行不可变（仅过期时间），事务外读取即可；过期判断不依赖群状态。
        let row = {
            let c = self.db().acquire();
            invite(&c, token).await?
        };
        let Some(invite) = row else {
            return Err(PlatformError::NotFound);
        };
        let group = invite.group_id;
        if invite.expires_at <= wxlike_core::types::now_ms() as i64 {
            return Err(PlatformError::BadInput("invite expired"));
        }
        // 状态读取、群行/申请行加锁、成员写入与申请 UPSERT 全部收敛到同一事务。
        let group_tx = group.clone();
        let state = self
            .db()
            .with_tx(move |c| async move { join_by_token_in_tx(&c, &group_tx, user).await })
            .await?;
        Ok((state, group))
    }

    /// HTTP async 路径：token 直接入群后返回信箱快照任务，由 handler `.await`
    /// 直接写端口（不在阻塞池里走 `block_on_message_port`）。
    pub(crate) async fn join_by_token_without_snapshot(
        &self,
        token: &str,
        user: &str,
    ) -> Result<(&'static str, Option<wxlike_platform::PendingMemberSnapshot>)> {
        let (state, group) = self.join_by_token_tx(token, user).await?;
        if state == "joined" {
            self.invalidate_group(&group).await;
            Ok((state, self.mailbox_snapshot_job(&group).await))
        } else {
            Ok((state, None))
        }
    }

    pub async fn join_requests(&self, group: &str, actor: &str) -> Result<Vec<(String, String)>> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor).await?;
        Ok(join_requests(&self.db().acquire(), group)
            .await?
            .into_iter()
            .map(|r| (r.user_id, r.requested_at.to_string()))
            .collect())
    }

    async fn decide_join_request_tx(
        &self,
        group: &str,
        actor: &str,
        user: &str,
        approve: bool,
    ) -> Result<(DecideOutcome, String, String)> {
        let group = validate::id(group)?.to_string();
        let user = validate::id(user)?.to_string();
        // #652 HIGH 6：权限读取、申请行锁定、成员写入与状态 CAS 翻转收敛到同一
        // 事务（见 `decide_join_request_in_tx`）。PG 对 group 行 + group_join_requests
        // 行加 FOR UPDATE；SQLite 写事务由进程内 Mutex 串行。并发 approve vs reject
        // 只能产生一致终态：批准成功则成员+approved，拒绝成功则无成员+rejected；
        // 已 approved 再 reject 明确返回 409，绝不出现"成员已入群但申请 rejected"。
        let group_tx = group.clone();
        let user_tx = user.clone();
        let outcome = self
            .db()
            .with_tx(move |c| async move {
                decide_join_request_in_tx(&c, &group_tx, actor, &user_tx, approve).await
            })
            .await?;
        Ok((outcome, group, user))
    }

    /// HTTP async 路径：审批通过的缓存失效/审计仍同步完成，信箱成员快照
    /// 任务返回给 handler 直接 `.await`（批准幂等重放也重试一次快照修复）。
    pub(crate) async fn decide_join_request_without_snapshot(
        &self,
        group: &str,
        actor: &str,
        user: &str,
        approve: bool,
    ) -> Result<Option<wxlike_platform::PendingMemberSnapshot>> {
        let (outcome, group, user) = self
            .decide_join_request_tx(group, actor, user, approve)
            .await?;
        // 缓存失效与审计一律在事务提交后执行。
        match outcome {
            DecideOutcome::ApprovedTransition => {
                self.invalidate_group(&group).await;
                self.audit(actor, "group.join_approve", &user, &group).await;
                Ok(self.mailbox_snapshot_job(&group).await)
            }
            DecideOutcome::ApprovedIdempotent => {
                self.invalidate_group(&group).await;
                Ok(self.mailbox_snapshot_job(&group).await)
            }
            DecideOutcome::RejectedTransition => {
                self.audit(actor, "group.join_reject", &user, &group).await;
                Ok(None)
            }
            DecideOutcome::RejectedIdempotent => Ok(None),
        }
    }

    pub async fn decide_join_request(
        &self,
        group: &str,
        actor: &str,
        user: &str,
        approve: bool,
    ) -> Result<()> {
        let (outcome, group, user) = self
            .decide_join_request_tx(group, actor, user, approve)
            .await?;
        // 缓存失效与审计一律在事务提交后执行。
        match outcome {
            DecideOutcome::ApprovedTransition => {
                self.invalidate_group(&group).await;
                self.audit(actor, "group.join_approve", &user, &group).await;
                self.sync_mailbox_members(&group).await;
            }
            DecideOutcome::ApprovedIdempotent => {
                self.invalidate_group(&group).await;
                self.sync_mailbox_members(&group).await;
            }
            DecideOutcome::RejectedTransition => {
                self.audit(actor, "group.join_reject", &user, &group).await;
            }
            DecideOutcome::RejectedIdempotent => {}
        }
        Ok(())
    }

    // ---------------------------------------------------------------------------
    // @所有人（owner/admin 限定）
    // ---------------------------------------------------------------------------

    /// @所有人：manager 专属。构造 mention Custom 帧并经 EventSink 扇给全体
    /// 成员（未指定 user_ids 语义 = all），帧内带 all 标记。
    pub(crate) async fn mention_all(&self, group: &str, actor: &str, text: &str) -> Result<String> {
        let group = validate::id(group)?.to_string();
        let group_for_task = group.clone();
        let actor_for_task = actor.to_string();
        self.db()
            .offload_port(move |port| async move {
                let role = repo_role_of(&port, &group_for_task, &actor_for_task)
                    .await?
                    .ok_or(PlatformError::Forbidden)?;
                if role == "owner" || role == "admin" {
                    Ok(())
                } else {
                    Err(PlatformError::Forbidden)
                }
            })
            .await?;
        if text.is_empty() || text.chars().count() > 2_000 {
            return Err(PlatformError::BadInput("text required"));
        }
        let group_for_task = group.clone();
        let cache = std::sync::Arc::clone(&self.group_cache);
        let members = self
            .db()
            .offload_port(move |port| async move {
                // 版本先于锁读取：群不存在（None）→ 空名单，等价于旧 group_exists 早退。
                let Some(version) = repo_group_members_version(&port, &group_for_task).await?
                else {
                    return Ok(Vec::new());
                };
                // 锁内只读快照；版本一致才命中，避免持锁跨 DB。
                let cached = {
                    let guard = cache
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.get(&group_for_task).cloned()
                };
                if let Some(hit) = cached {
                    if hit.version == version {
                        return Ok(hit.members);
                    }
                }
                let members: Vec<String> = repo_members(&port, &group_for_task)
                    .await?
                    .into_iter()
                    .map(|m| m.user_id)
                    .collect();
                // 回填前双检：并发 miss 时若已有不旧于本次版本的条目，以缓存为准。
                let mut guard = cache
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(existing) = guard.get(&group_for_task) {
                    if existing.version >= version {
                        return Ok(existing.members.clone());
                    }
                }
                guard.insert(
                    group_for_task,
                    GroupCacheEntry {
                        version,
                        members: members.clone(),
                    },
                );
                Ok(members)
            })
            .await?;
        let mut env = wxlike_platform::system_envelope(&group, actor, members.clone(), "");
        env.body = wxlike_core::MsgBody::Custom {
            kind: "mention".into(),
            payload: serde_json::json!({ "text": text, "all": true, "user_ids": members }),
        };
        // 先落库再扇出：落库失败则不发实时帧、不返回成功，避免"只在前端高亮"。
        let msg_id = hex::encode(env.msg_id);
        self.record_group_mentions(&group, actor, &msg_id, &members)
            .await?;
        self.emit(env).await;
        Ok(text.to_string())
    }

    // ---------------------------------------------------------------------------
    // @提及落库 + 增量拉取（P0 群聊端到端）
    // ---------------------------------------------------------------------------

    /// 记录一条群消息的 @提及（`POST /api/groups/{id}/mentions` 的域实现，
    /// 也是 @所有人 内部落库入口）。
    ///
    /// 严格校验：群存在、发送者是成员、每个被提及者都是当前群成员（非成员
    /// 直接 422，不静默丢弃）；同一 `(message_id, mentioned_user_id)` 幂等。
    /// 审计只记操作者/被操作群/消息 id，不记消息正文。返回实际新增行数。
    pub(crate) async fn record_group_mentions(
        &self,
        group: &str,
        actor: &str,
        message_id: &str,
        mentioned: &[String],
    ) -> Result<usize> {
        let group = validate::id(group)?;
        let actor = validate::id(actor)?;
        let message_id = validate_message_id(message_id).await?;
        if !self.group_exists(group).await? {
            return Err(PlatformError::NotFound);
        }
        if !self.is_member(group, actor).await? {
            return Err(PlatformError::NotFound);
        }
        let mut targets: Vec<String> = Vec::with_capacity(mentioned.len());
        for raw in mentioned {
            let uid = validate::id(raw)?;
            if targets.iter().any(|t| t == uid) {
                continue;
            }
            if !self.is_member(group, uid).await? {
                return Err(PlatformError::BadInput(
                    "mentioned user is not a group member",
                ));
            }
            targets.push(uid.to_string());
        }
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        let mut inserted = 0usize;
        for uid in &targets {
            inserted += insert_group_mention(&c, group, message_id, actor, uid, now).await?;
        }
        drop(c);
        self.audit(actor, "group.mention", group, message_id).await;
        Ok(inserted)
    }

    /// 增量拉取"发给我的 @提及"（`GET /api/groups/{id}/mentions`）。
    /// 仅群成员可拉；`since_ms` 为上次游标（严格大于），`limit` 夹紧到 1..=200。
    pub(crate) async fn group_mentions_pull(
        &self,
        group: &str,
        actor: &str,
        since_ms: i64,
        limit: i64,
    ) -> Result<Vec<GroupMention>> {
        let group = validate::id(group)?;
        if !self.is_member(group, actor).await? {
            return Err(PlatformError::Forbidden);
        }
        let limit = limit.clamp(1, 200);
        let c = self.db().acquire();
        group_mentions_for_user(&c, group, actor, since_ms.max(0), limit).await
    }
}

// ---------------------------------------------------------------------------
// 邀请 token + 入群审批
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct GroupInvite {
    pub token: String,
    pub group_id: String,
    pub created_by: String,
    pub expires_at: i64,
}

/// message_id 是发送侧生成的不透明 id（可能含 `-`/`_`），不套用 hex 的 [`validate::id`]，
/// 但拒绝空串、控制字符与超长，避免脏数据进主键。
async fn validate_message_id(s: &str) -> Result<&str> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 128 || s.chars().any(char::is_control) {
        return Err(PlatformError::BadInput("invalid message id"));
    }
    Ok(s)
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("rt")
            .block_on(f)
    }
    use super::invite_expires_at;
    use std::sync::{Arc, Barrier, Mutex};
    use wxlike_platform::error::PlatformError;
    use wxlike_platform::storage::params;
    use wxlike_platform::storage::sql_port::RelExecAdapter;
    use wxlike_platform::Platform;
    use wxlike_relations::account_purge::purge_account_relations_via;

    use crate::relations_mount::RelationsService;

    /// 本地 `cargo test --lib` 多线程并行时，多个 postgres_ 用例共用进程级
    /// WXLIKE_STORAGE/WXLIKE_PG_URL 环境变量；CI 以 `--test-threads=1` 运行，
    /// 这里再加进程内锁保证本地并行也不互相踩踏（#652）。
    static PG_ENV_LOCK: Mutex<()> = Mutex::new(());

    /// 持有 `PG_ENV_LOCK` 直到测试函数结束。`open_pg` 返回时 guard 不能 drop，否则
    /// 测试体（含 worker 线程 `Platform::open_with` 仍读 `WXLIKE_*` env）期间锁已释放，
    /// 无法串行化并发 `set_var`。`Deref` 到 [`Platform`]，既有调用点 `let Some(p) =
    /// open_pg()` 无需改动。
    struct PgTestEnv {
        service: Arc<RelationsService>,
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl std::ops::Deref for PgTestEnv {
        type Target = RelationsService;
        fn deref(&self) -> &RelationsService {
            &self.service
        }
    }

    fn open_pg() -> Option<PgTestEnv> {
        let guard = PG_ENV_LOCK.lock().unwrap();
        let url = match std::env::var("WXLIKE_TEST_PG_URL") {
            Ok(url) => url,
            Err(_) => return None,
        };
        if url.is_empty() {
            eprintln!("skip: WXLIKE_TEST_PG_URL not set (env-gated PG integration test)");
            return None;
        }
        // set_var 必须在锁内；guard 随返回的 PgTestEnv 活到测试函数末尾。
        std::env::set_var("WXLIKE_STORAGE", "postgres");
        std::env::set_var("WXLIKE_PG_URL", &url);
        let platform = Platform::open_with(None, wxlike_platform::PlatformOptions::default())
            .expect("open PG platform");
        Some(PgTestEnv {
            service: RelationsService::new(Arc::new(platform)),
            _guard: guard,
        })
    }

    #[tokio::test]
    async fn invite_expires_at_saturates_overflow_without_negative() {
        let now = 1_700_000_000_000_i64;
        assert_eq!(invite_expires_at(now, 0), now);
        assert_eq!(invite_expires_at(now, 3_600_000), now + 3_600_000);
        // u64::MAX 不得 `as i64` 回绕成负值：饱和到 i64::MAX（远未来）。
        let expires = invite_expires_at(now, u64::MAX);
        assert_eq!(expires, i64::MAX);
        assert!(expires > now);
        // now 本身接近 i64::MAX 时饱和相加也不溢出。
        assert_eq!(invite_expires_at(i64::MAX - 10, 100), i64::MAX);
    }

    /// #652 任务 1：真实 PG 行锁下并发 approve/reject 只能产生一致终态。
    #[tokio::test]
    async fn postgres_652_decide_approve_reject_serialized() {
        let Some(p) = open_pg() else { return };
        let suffix = wxlike_platform::auth::random_hex(8);
        let owner = p
            .register(&format!("pg652o_{suffix}"), "pw")
            .await
            .expect("register owner");
        let cand = p
            .register(&format!("pg652c_{suffix}"), "pw")
            .await
            .expect("register candidate");
        let gid = p
            .create_group(&owner, "pg652-decide", &[])
            .await
            .expect("create group");
        {
            let c = p.db().acquire();
            c.execute(
                "INSERT INTO group_join_requests(group_id, user_id, status, requested_at) \
                 VALUES(?1, ?2, 'pending', 1)",
                params![gid, cand],
            )
            .await
            .expect("seed join request");
        }

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for approve in [true, false] {
            let barrier = barrier.clone();
            let gid = gid.clone();
            let owner = owner.clone();
            let cand = cand.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                block_on(async move {
                    let worker = RelationsService::new(Arc::new(
                        Platform::open_with(None, wxlike_platform::PlatformOptions::default())
                            .expect("open worker PG platform"),
                    ));
                    worker
                        .decide_join_request(&gid, &owner, &cand, approve)
                        .await
                })
            }));
        }
        let mut results = Vec::new();
        for h in handles {
            results.push(h.join().expect("decide worker thread"));
        }
        for r in &results {
            if let Err(e) = r {
                let dbg = format!("{e:?}");
                assert!(
                    dbg.contains("Blocked"),
                    "unexpected concurrent decide error: {dbg}"
                );
            }
        }

        let c = p.db().acquire();
        let status: String = c
            .query_row(
                "SELECT status FROM group_join_requests WHERE group_id = ?1 AND user_id = ?2",
                params![gid, cand],
                |r| r.get(0),
            )
            .await
            .expect("request row");
        let members: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND user_id = ?2",
                params![gid, cand],
                |r| r.get(0),
            )
            .await
            .expect("member count");
        match status.as_str() {
            "approved" => assert_eq!(members, 1, "approved 必须有成员行"),
            "rejected" => assert_eq!(members, 0, "rejected 必须无成员行"),
            other => panic!("unexpected terminal status: {other}"),
        }
        drop(c);

        let c = p.db().acquire();
        c.execute(
            "DELETE FROM group_members WHERE group_id = ?1",
            params![gid],
        )
        .await
        .expect("cleanup members");
        c.execute(
            "DELETE FROM group_join_requests WHERE group_id = ?1",
            params![gid],
        )
        .await
        .expect("cleanup requests");
        c.execute("DELETE FROM groups WHERE id = ?1", params![gid])
            .await
            .expect("cleanup group");
        c.execute("DELETE FROM users WHERE id = ?1", params![owner])
            .await
            .expect("cleanup owner");
        c.execute("DELETE FROM users WHERE id = ?1", params![cand])
            .await
            .expect("cleanup cand");
    }

    /// #652 任务 6：两个并发注销共享多个群时，按 group_id 升序逐群删除不得触发
    /// PG 40P01 死锁；两个用户的成员行都被清掉。
    #[tokio::test]
    async fn postgres_652_account_purge_shared_groups_no_deadlock() {
        let Some(p) = open_pg() else { return };
        let suffix = wxlike_platform::auth::random_hex(8);
        let ua = p
            .register(&format!("pg652a_{suffix}"), "pw")
            .await
            .expect("register ua");
        let ub = p
            .register(&format!("pg652b_{suffix}"), "pw")
            .await
            .expect("register ub");
        let g1 = p
            .create_group(&ua, "pg652-g1", &[])
            .await
            .expect("create g1");
        let g2 = p
            .create_group(&ua, "pg652-g2", &[])
            .await
            .expect("create g2");
        {
            let c = p.db().acquire();
            for g in [&g1, &g2] {
                c.execute(
                    "INSERT INTO group_members(group_id, user_id, role, my_remark, joined_at) \
                     VALUES(?1, ?2, 'member', '', 1)",
                    params![g, ub],
                )
                .await
                .expect("seed ub membership");
            }
        }

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for uid in [ua.clone(), ub.clone()] {
            let barrier = barrier.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                block_on(async move {
                    let worker = RelationsService::new(Arc::new(
                        Platform::open_with(None, wxlike_platform::PlatformOptions::default())
                            .expect("open worker PG platform"),
                    ));
                    worker
                        .db()
                        .with_tx(move |c| async move {
                            purge_account_relations_via(&RelExecAdapter(&c), &uid)
                                .await
                                .map_err(|e| PlatformError::Storage(format!("purge: {e}")))
                        })
                        .await
                })
            }));
        }
        for h in handles {
            let removed = h.join().expect("purge worker thread").expect("purge tx");
            assert!(
                removed >= 2,
                "each user has 2 group_members rows, got {removed}"
            );
        }

        let c = p.db().acquire();
        for uid in [&ua, &ub] {
            let n: i64 = c
                .query_row(
                    "SELECT COUNT(*) FROM group_members WHERE user_id = ?1",
                    params![uid],
                    |r| r.get(0),
                )
                .await
                .expect("count");
            assert_eq!(n, 0, "purge must remove all group_members for {uid}");
        }
        drop(c);

        let c = p.db().acquire();
        for g in [&g1, &g2] {
            c.execute("DELETE FROM group_members WHERE group_id = ?1", params![g])
                .await
                .expect("cleanup members");
            c.execute("DELETE FROM groups WHERE id = ?1", params![g])
                .await
                .expect("cleanup group");
        }
        c.execute("DELETE FROM users WHERE id = ?1", params![ua])
            .await
            .expect("cleanup ua");
        c.execute("DELETE FROM users WHERE id = ?1", params![ub])
            .await
            .expect("cleanup ub");
    }
}
