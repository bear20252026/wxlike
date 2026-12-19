//! P3 群管理补齐（合同 §3.3）：公告、禁言（全员/单人/定时解除）、
//! 入群审批 + 邀请 token（带过期）、@所有人（owner/admin 限定）。
//!
//! 与 groups.rs 的关系：同一个 `Platform` 的扩展 impl（模块化单体的 crate
//! 内分文件），路由独立注册。禁言的**发送侧拦截**由 hub 接线复用
//! `Platform::is_muted`（P3-8）；此处先落存储面与 HTTP 面。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::groups_admin`]。

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;
use serde::{Deserialize, Serialize};

use super::super::groups::GroupCacheEntry;
use super::super::repo::groups::{
    group_exists as repo_group_exists, group_members_version as repo_group_members_version,
    members as repo_members, role_of as repo_role_of,
};
use super::super::repo::groups_admin::{
    all_muted, announcement, delete_member_mute, group_mentions_for_user, insert_group_mention,
    insert_invite, insert_member_direct, invite, join_approval, join_request_status, join_requests,
    member_count, mute_until, set_all_muted, set_join_approval, update_join_request_status,
    upsert_announcement, upsert_join_request, upsert_member_mute, user_exists,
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

/// 在给定连接（`acquire` 连接或 `with_tx` 事务连接）上完成"直接加成员"的
/// 全部校验与写入；缓存失效等提交后副作用由调用方负责。供 `add_member_direct`
/// 与 `decide_join_request` 的单事务批准路径复用（#635 P1-5）。
fn add_member_direct_on(
    c: &crate::storage::StorageConnection<'_>,
    group: &str,
    user: &str,
) -> Result<()> {
    if !repo_group_exists(c, group)? {
        return Err(PlatformError::NotFound);
    }
    if member_count(c, group)? as usize >= crate::domain::groups::MAX_GROUP_MEMBERS {
        return Err(PlatformError::BadInput("group member limit exceeded"));
    }
    if !user_exists(c, user)? {
        return Err(PlatformError::NotFound);
    }
    let now = wxlike_core::types::now_ms() as i64;
    insert_member_direct(c, group, user, crate::domain::groups::ROLE_MEMBER, now)?;
    Ok(())
}

impl Platform {
    pub(crate) fn set_announcement(
        &self,
        group: &str,
        actor: &str,
        text: &str,
        media_id: &str,
    ) -> Result<()> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor)?;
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
        )?;
        Ok(())
    }

    pub(crate) fn announcement(&self, group: &str) -> Result<Option<GroupAnnouncement>> {
        let group = validate::id(group)?;
        Ok(
            announcement(&self.db().acquire(), group)?.map(|r| GroupAnnouncement {
                text: r.text,
                media_id: r.media_id,
                pinned_by: r.pinned_by,
                updated_at: r.updated_at,
            }),
        )
    }

    // ---------------------------------------------------------------------------
    // 禁言（全员 + 单人定时）
    // ---------------------------------------------------------------------------

    pub(crate) fn set_member_mute(
        &self,
        group: &str,
        actor: &str,
        target: &str,
        until_ms: u64,
    ) -> Result<()> {
        let (group, target) = (validate::id(group)?, validate::id(target)?);
        self.assert_manager(group, actor)?;
        if !self.is_member(group, target)? {
            return Err(PlatformError::NotFound);
        }
        let role = self.role_of(group, target)?;
        if role == "owner" {
            return Err(PlatformError::BadInput("the owner cannot be muted"));
        }
        let c = self.db().acquire();
        // 禁言截止时间为毫秒时间戳，超 i64 时饱和而非回绕成负时间（#635 P2）。
        let until_i64 = i64::try_from(until_ms).unwrap_or(i64::MAX);
        upsert_member_mute(&c, group, target, until_i64)?;
        Ok(())
    }

    pub(crate) fn clear_member_mute(&self, group: &str, actor: &str, target: &str) -> Result<()> {
        let (group, target) = (validate::id(group)?, validate::id(target)?);
        self.assert_manager(group, actor)?;
        if !delete_member_mute(&self.db().acquire(), group, target)? {
            return Err(PlatformError::NotFound);
        }
        Ok(())
    }

    pub(crate) fn set_all_mute(&self, group: &str, actor: &str, on: bool) -> Result<()> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor)?;
        set_all_muted(&self.db().acquire(), group, on)
    }

    /// 全员禁言的当前状态（#318 遗留缺口的服务端一半）：写入侧只有
    /// `set_all_mute`，读取侧此前只有发送裁决内部查得到，命令面与
    /// 客户端都无从读——这里给一个与公告读取对称的域方法。
    pub(crate) fn all_muted(&self, group: &str) -> Result<bool> {
        let group = validate::id(group)?;
        all_muted(&self.db().acquire(), group)
    }

    /// 发送侧裁决（hub 接线复用）：全员禁言对 owner/admin 无效；单人禁言
    /// 按 until_ms 定时解除（到点自然放行，无需 sweeper）。
    pub(crate) fn is_muted(&self, group: &str, user: &str) -> Result<bool> {
        let group = validate::id(group)?;
        let role = self.role_of(group, user)?;
        if role == "owner" || role == "admin" {
            return Ok(false);
        }
        if self.all_muted(group)? {
            return Ok(true);
        }
        let until = mute_until(&self.db().acquire(), group, user)?;
        Ok(until
            .map(|u| u > wxlike_core::types::now_ms() as i64)
            .unwrap_or(false))
    }

    /// token/审批路径的成员直入：与 add_members 同一套不变量（存在性、上限、
    /// 缓存失效），但**不做 actor 管理员断言**——授权来自有效邀请/批准本身。
    fn add_member_direct(&self, group: &str, user: &str) -> Result<()> {
        let (group, user) = (validate::id(group)?, validate::id(user)?);
        let c = self.db().acquire();
        add_member_direct_on(&c, group, user)?;
        drop(c);
        self.invalidate_group(group);
        Ok(())
    }

    /// 审批开关（owner/admin 切换；审批开的群 token 入群转请求）。
    pub(crate) fn set_join_approval(&self, group: &str, actor: &str, on: bool) -> Result<()> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor)?;
        set_join_approval(&self.db().acquire(), group, on)
    }

    /// 审批开关当前状态（成员可读，供桌面/客户端设置页回显；非成员 403）。
    pub(crate) fn join_approval_enabled(&self, group: &str) -> Result<bool> {
        let group = validate::id(group)?;
        Ok(join_approval(&self.db().acquire(), group)? != 0)
    }

    pub(crate) fn create_invite(
        &self,
        group: &str,
        actor: &str,
        ttl_ms: u64,
    ) -> Result<GroupInvite> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor)?;
        let token = crate::auth::random_hex(16);
        let expires = wxlike_core::types::now_ms() as i64 + ttl_ms as i64;
        insert_invite(&self.db().acquire(), &token, group, actor, expires)?;
        Ok(GroupInvite {
            token,
            group_id: group.to_string(),
            created_by: actor.to_string(),
            expires_at: expires,
        })
    }

    /// token 入群：审批开 → pending 请求；审批关 → 直接入群。
    pub(crate) fn join_by_token(&self, token: &str, user: &str) -> Result<&'static str> {
        let token = validate::id(token)?;
        let user = validate::id(user)?;
        // scope the guard: is_member/add_members re-lock the same non-reentrant
        // Mutex — holding it across those calls deadlocked the caller's thread
        let row = {
            let c = self.db().acquire();
            invite(&c, token)?
        };
        let Some(invite) = row else {
            return Err(PlatformError::NotFound);
        };
        let (group, expires_at) = (invite.group_id, invite.expires_at);
        if expires_at <= wxlike_core::types::now_ms() as i64 {
            return Err(PlatformError::BadInput("invite expired"));
        }
        if self.is_member(&group, user)? {
            return Ok("already_member");
        }
        let (_, dissolved) = self.group_meta_of(&group)?;
        if dissolved {
            return Err(PlatformError::Blocked("group dissolved"));
        }
        // 历史申请状态优先于审批开关：被拒用户不能凭 token 自行入群（即使审批
        // 后来被关掉）；pending 重复提交幂等返回 pending；approved 但成员行缺失
        // （历史数据/异常中断）时补建成员行。
        let prior = join_request_status(&self.db().acquire(), &group, user)?;
        match prior.as_deref() {
            Some("rejected") => return Err(PlatformError::Forbidden),
            Some("pending") => return Ok("pending"),
            Some("approved") => {
                self.add_member_direct(&group, user)?;
                return Ok("joined");
            }
            _ => {}
        }
        let approval = join_approval(&self.db().acquire(), &group)?;
        if approval == 0 {
            self.add_member_direct(&group, user)?;
            Ok("joined")
        } else {
            upsert_join_request(
                &self.db().acquire(),
                &group,
                user,
                wxlike_core::types::now_ms() as i64,
            )?;
            Ok("pending")
        }
    }

    pub fn join_requests(&self, group: &str, actor: &str) -> Result<Vec<(String, String)>> {
        let group = validate::id(group)?;
        self.assert_manager(group, actor)?;
        Ok(join_requests(&self.db().acquire(), group)?
            .into_iter()
            .map(|r| (r.user_id, r.requested_at.to_string()))
            .collect())
    }

    pub fn decide_join_request(
        &self,
        group: &str,
        actor: &str,
        user: &str,
        approve: bool,
    ) -> Result<()> {
        let (group, user) = (validate::id(group)?, validate::id(user)?);
        self.assert_manager(group, actor)?;
        let status = join_request_status(&self.db().acquire(), group, user)?;
        let Some(status) = status else {
            return Err(PlatformError::NotFound);
        };
        if approve {
            // 重复 approve 幂等：已 approved 时确保成员行存在后直接成功。
            if status == "approved" {
                self.add_member_direct(group, user)?;
                return Ok(());
            }
            // pending / rejected：管理员显式批准 → 成为成员。rejected 可由管理员
            // 重新批准，但用户自行凭 token 入群仍被 join_by_token 拒绝。
            // 成员写入与申请状态翻转在同一事务内提交（#635 P1-5），避免"人已入群
            // 但申请仍 pending"或反向的半截状态；缓存失效在提交后执行。
            self.db().with_tx(|c| {
                add_member_direct_on(c, group, user)?;
                update_join_request_status(c, group, user, "approved")?;
                Ok(())
            })?;
            self.invalidate_group(group);
            self.audit(actor, "group.join_approve", user, group);
            Ok(())
        } else {
            // 重复 reject 幂等。
            if status == "rejected" {
                return Ok(());
            }
            // 已批准入群的不能直接驳回：先移除成员，避免"申请 rejected 但人在群里"。
            if status == "approved" {
                return Err(PlatformError::Blocked(
                    "join request already approved; remove the member first",
                ));
            }
            update_join_request_status(&self.db().acquire(), group, user, "rejected")?;
            self.audit(actor, "group.join_reject", user, group);
            Ok(())
        }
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
            .offload_port(move |port| {
                let role = repo_role_of(port, &group_for_task, &actor_for_task)?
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
            .offload_port(move |port| {
                // 版本先于锁读取：群不存在（None）→ 空名单，等价于旧 group_exists 早退。
                let Some(version) = repo_group_members_version(port, &group_for_task)? else {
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
                let members: Vec<String> = repo_members(port, &group_for_task)?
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
        let mut env = crate::system_envelope(&group, actor, members.clone(), "");
        env.body = wxlike_core::MsgBody::Custom {
            kind: "mention".into(),
            payload: serde_json::json!({ "text": text, "all": true, "user_ids": members }),
        };
        // 先落库再扇出：落库失败则不发实时帧、不返回成功，避免"只在前端高亮"。
        let msg_id = hex::encode(env.msg_id);
        self.record_group_mentions(&group, actor, &msg_id, &members)?;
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
    pub(crate) fn record_group_mentions(
        &self,
        group: &str,
        actor: &str,
        message_id: &str,
        mentioned: &[String],
    ) -> Result<usize> {
        let group = validate::id(group)?;
        let actor = validate::id(actor)?;
        let message_id = validate_message_id(message_id)?;
        if !self.group_exists(group)? {
            return Err(PlatformError::NotFound);
        }
        if !self.is_member(group, actor)? {
            return Err(PlatformError::NotFound);
        }
        let mut targets: Vec<String> = Vec::with_capacity(mentioned.len());
        for raw in mentioned {
            let uid = validate::id(raw)?;
            if targets.iter().any(|t| t == uid) {
                continue;
            }
            if !self.is_member(group, uid)? {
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
            inserted += insert_group_mention(&c, group, message_id, actor, uid, now)?;
        }
        drop(c);
        self.audit(actor, "group.mention", group, message_id);
        Ok(inserted)
    }

    /// 增量拉取"发给我的 @提及"（`GET /api/groups/{id}/mentions`）。
    /// 仅群成员可拉；`since_ms` 为上次游标（严格大于），`limit` 夹紧到 1..=200。
    pub(crate) fn group_mentions_pull(
        &self,
        group: &str,
        actor: &str,
        since_ms: i64,
        limit: i64,
    ) -> Result<Vec<GroupMention>> {
        let group = validate::id(group)?;
        if !self.is_member(group, actor)? {
            return Err(PlatformError::Forbidden);
        }
        let limit = limit.clamp(1, 200);
        let c = self.db().acquire();
        group_mentions_for_user(&c, group, actor, since_ms.max(0), limit)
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
fn validate_message_id(s: &str) -> Result<&str> {
    let s = s.trim();
    if s.is_empty() || s.chars().count() > 128 || s.chars().any(char::is_control) {
        return Err(PlatformError::BadInput("invalid message id"));
    }
    Ok(s)
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------
