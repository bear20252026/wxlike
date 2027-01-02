//! WP-04 groups: creation, membership, roles, and the member table the hub
//! routes group messages by.
//!
//! Delivery model (write fan-out, decided by the task book): the hub asks
//! [`Membership::members_of`] for the conversation, drops anything from a
//! non-member before it is stored, and then delivers to each member except the
//! sender — parking frames for members who are offline. Group ids are used
//! directly as `Envelope.conv_id`.
//!
//! The membership list is cached in-process. Local membership changes drop the
//! entry immediately (`invalidate_group`), and every read also compares the
//! `members_version` stored in the cached entry against the DB row: a
//! membership change committed by another node bumps that version via a trigger,
//! so a stale local entry is detected and reloaded without a TTL. A1's
//! "缓存失效正确" test pins the local invalidation semantics; the cross-instance
//! test pins the DB-version path (`tests/groups/cross_node_cache.rs`).
//!
//! Note on `my_remark`: it is a column of `group_members`, so it belongs to the
//! member's **own** row and is that member's nickname for the group — not a
//! per-observer alias of another user. `PUT /api/groups/{id}/remark-mine`
//! therefore writes the caller's row, and the roster returned by
//! `GET /api/groups/{id}` shows each member's own chosen nickname.
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::relations_mount::repo::groups`]。

use serde::Serialize;
use wxlike_platform::error::{PlatformError, Result};
use wxlike_platform::validate;
use wxlike_platform::{AuditTrail, PendingMemberSnapshot};

use crate::relations_mount::repo::groups::{
    count_admins as repo_count_admins, delete_member, group_exists as repo_group_exists,
    group_header as repo_group_header, group_members_version as repo_group_members_version,
    groups_of_user as repo_groups_of_user, has_member, idempotent_response, insert_member,
    lock_group_row, mark_dissolved, member_count, member_ids, members as repo_members,
    members_page, meta_of, owner_of, remember_idempotent as repo_remember_idempotent,
    rename_group as repo_rename_group, role_of as repo_role_of,
    set_member_role as repo_set_member_role, set_my_remark as repo_set_my_remark, set_visibility,
    summary, user_exists,
};

// 建群命令面（单事务幂等）拆在 `groups_create`；handler 仍从 `domain::groups` 取类型。
pub(crate) use crate::relations_mount::domain::groups_create::GroupCreateOutcome;

/// Task book A4: adding more members than this is refused.
pub const MAX_GROUP_MEMBERS: usize = 1_000;
pub const ROLE_OWNER: &str = "owner";
pub const ROLE_ADMIN: &str = "admin";
pub const ROLE_MEMBER: &str = "member";

/// 进程内群成员缓存条目：成员名单 + 写入该名单时对应的 DB 成员版本。
///
/// 跨节点一致性不靠 TTL：每次 `Platform::cached_members` 读时把
/// [`Self::version`] 与 `groups.members_version` 比对，落后即回库重载。
/// 版本由 `group_members` 上的触发器在成员行变更时原子自增。
#[derive(Clone, Debug)]
pub(crate) struct GroupCacheEntry {
    pub(crate) version: i64,
    pub(crate) members: Vec<String>,
}

#[derive(Serialize)]
pub struct GroupInfo {
    pub id: String,
    pub name: String,
    pub owner_uid: String,
    pub created_at: i64,
    pub my_role: String,
    /// 可见性（G02-02）：private 的群不进任何"发现"面。
    pub visibility: String,
    /// 已解散：软删，历史消息仍在，但不能再加人 / 发消息。
    pub dissolved: bool,
    pub members: Vec<MemberRow>,
}

#[derive(Serialize, Clone, PartialEq)]
pub struct MemberRow {
    pub user_id: String,
    pub role: String,
    pub my_remark: String,
    pub joined_at: i64,
}

#[derive(Serialize)]
pub struct GroupSummary {
    pub id: String,
    pub name: String,
    pub owner_uid: String,
    pub member_count: i64,
    pub my_role: String,
}

impl crate::relations_mount::RelationsService {
    /// 幂等重放：同一个 `(user_id, key)` 已经执行过就返回**当时**的结果。
    ///
    /// 为什么放在平台层而不是命令层：重试可能来自 CLI、MCP、UI 任意一个入口，
    /// 只有服务端记住才有效。键由调用方给（`Idempotency-Key` 头），`user_id`
    /// 来自鉴权身份（S-04：裸 key 不再跨用户共享）。同键异参（`request_hash`
    /// 不同）返回 [`PlatformError::Conflict`]（HTTP 409），不静默重放。
    pub async fn replay_idempotent(
        &self,
        user_id: &str,
        key: &str,
        request_hash: &str,
    ) -> Result<Option<serde_json::Value>> {
        let c = self.db().acquire();
        let row = idempotent_response(&c, user_id, key).await?;
        drop(c);
        match row {
            Some((text, stored_hash)) => {
                if stored_hash != request_hash {
                    return Err(PlatformError::Conflict(
                        "idempotency key reused with different parameters".into(),
                    ));
                }
                Ok(Some(
                    serde_json::from_str(&text).map_err(PlatformError::Codec)?,
                ))
            }
            None => Ok(None),
        }
    }

    pub async fn remember_idempotent(
        &self,
        user_id: &str,
        key: &str,
        request_hash: &str,
        response: &serde_json::Value,
    ) -> Result<()> {
        let body = serde_json::to_string(response).map_err(PlatformError::Codec)?;
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        repo_remember_idempotent(&c, user_id, key, request_hash, &body, now).await?;
        Ok(())
    }

    /// 把群成员快照同步进信箱（P3：信箱成为成员与顺序的唯一真相）。
    ///
    /// 成员变更是低频操作，直接**全量重置**而不是增量：漏写一条增量会让某个
    /// 人永远收不到消息，而全量重置最多多花几毫秒。宁可慢一点，不要漏。
    ///
    /// 没有信箱（纯控制面测试/演示）时静默跳过——那些场景没有投递。
    pub(crate) async fn sync_mailbox_members(&self, group_id: &str) {
        let Some(store) = self.message_port().cloned() else {
            return;
        };
        let Ok(ids) = self.group_member_ids(group_id).await else {
            return;
        };
        if let Err(err) = store
            .reset_member_snapshot((wxlike_message::OwnerType::Group, group_id), &ids)
            .await
        {
            // 同步失败不该让建群/拉人失败：下次成员变更会再重置一次
            eprintln!("[platform] 信箱成员快照同步失败（{group_id}）: {err}");
        }
    }

    /// 收集群信箱成员快照任务（同步 DB 读，调用方位于阻塞池）；没有信箱
    /// 端口或读取成员失败时返回 `None`，与 [`Self::sync_mailbox_members`] 的
    /// 静默跳过一致。HTTP async 路径拿到任务后直接 `.await` 端口执行。
    pub(crate) async fn mailbox_snapshot_job(
        &self,
        group_id: &str,
    ) -> Option<PendingMemberSnapshot> {
        let store = self.message_port().cloned()?;
        let ids = self.group_member_ids(group_id).await.ok()?;
        Some(PendingMemberSnapshot::new(
            store,
            wxlike_message::OwnerType::Group,
            group_id,
            ids,
        ))
    }

    /// 群成员 id 列表（不含角色等展示字段）。
    async fn group_member_ids(&self, group_id: &str) -> Result<Vec<String>> {
        let c = self.db().acquire();
        member_ids(&c, group_id).await
    }

    /// Header row of a group: `(id, name, owner_uid, created_at)`.
    pub async fn group_header(
        &self,
        group_id: &str,
    ) -> Result<Option<(String, String, String, i64)>> {
        let c = self.db().acquire();
        repo_group_header(&c, group_id).await
    }

    pub async fn group_exists(&self, group_id: &str) -> Result<bool> {
        let c = self.db().acquire();
        repo_group_exists(&c, group_id).await
    }

    async fn role_of_row(&self, group_id: &str, user_id: &str) -> Result<Option<String>> {
        let c = self.db().acquire();
        repo_role_of(&c, group_id, user_id).await
    }

    pub async fn is_member(&self, group_id: &str, user_id: &str) -> Result<bool> {
        Ok(self.role_of_row(group_id, user_id).await?.is_some())
    }

    pub async fn role_of(&self, group_id: &str, user_id: &str) -> Result<String> {
        self.role_of_row(group_id, user_id)
            .await?
            .ok_or(PlatformError::Forbidden)
    }

    pub(crate) async fn assert_manager(&self, group_id: &str, user_id: &str) -> Result<String> {
        let role = self.role_of(group_id, user_id).await?;
        if role == ROLE_OWNER || role == ROLE_ADMIN {
            Ok(role)
        } else {
            Err(PlatformError::Forbidden)
        }
    }

    /// 组装群详情视图（`GET /api/groups/{id}` 与改名回执共用，避免两处拼装漂移）。
    /// 非成员走 `Platform::role_of` 的 403；群不存在走 404。
    pub async fn group_info_view(&self, actor: &str, group_id: &str) -> Result<GroupInfo> {
        let (id, name, owner_uid, created_at) = self
            .group_header(group_id)
            .await?
            .ok_or(PlatformError::NotFound)?;
        let my_role = self.role_of(group_id, actor).await?;
        let (visibility, dissolved) = self.group_meta_of(group_id).await?;
        Ok(GroupInfo {
            id,
            name,
            owner_uid,
            created_at,
            my_role,
            visibility,
            dissolved,
            members: self.group_members(group_id).await?,
        })
    }

    /// 群改名（`PUT /api/groups/{id}`）：仅 owner/admin。
    ///
    /// 存在性与成员身份先于角色判定：非成员与"群不存在"统一 404，
    /// 不向陌生人确认群是否存在；普通成员 403。名称走 `validate::name`
    /// （空白/长度/注入字符与建群同一套风格）；与现名相同 = 幂等成功，
    /// 不写库、不写审计。
    pub async fn rename_group(&self, actor: &str, group_id: &str, name: &str) -> Result<GroupInfo> {
        let group_id = validate::id(group_id)?.to_string();
        let header = self
            .group_header(&group_id)
            .await?
            .ok_or(PlatformError::NotFound)?;
        // 非成员（含已被移除者）一律 404，避免存在性侧信道。
        let actor_role = self
            .role_of_row(&group_id, actor)
            .await?
            .ok_or(PlatformError::NotFound)?;
        if actor_role != ROLE_OWNER && actor_role != ROLE_ADMIN {
            return Err(PlatformError::Forbidden);
        }
        let trimmed = validate::name(name)?.to_string();
        if header.1 != trimmed {
            let c = self.db().acquire();
            let changed = repo_rename_group(&c, &group_id, &trimmed).await?;
            drop(c);
            wxlike_platform::db::ensure_updated(changed)?;
            // 审计只记操作者与被操作群，不记消息正文；群名是元数据，detail 留空。
            self.audit(actor, "group.rename", &group_id, "").await;
        }
        self.group_info_view(actor, &group_id).await
    }

    /// 管理员任免（`PUT /api/groups/{id}/admins/{uid}`）：**仅 owner**。
    ///
    /// `grant=true` 设为 admin，`false` 撤为普通成员；目标已是目标角色时
    /// 幂等返回。不能改 owner 行；非成员目标 404；非 owner 操作者 403。
    /// 返回任免后的角色。
    ///
    /// #669 MEDIUM #10：旧实现事务外先查角色、再裸 UPDATE，既无群行锁也无
    /// 事务内复查，并发 `set_group_admin`/`remove_member` 可交错产生零管理员或
    /// 越权；且撤销最后一名 admin 没有对称保护（`remove_member` 删最后 admin 会
    /// 被拒，这里却能直接撤光）。现对齐 `Platform::remove_member`：事务外快速
    /// 失败保持 404 语义，权威权限/计数/更新在事务内锁群行后重读，CAS 影响行数
    /// 为 0 显式 NotFound，撤销最后 admin 与删除最后 admin 同口径拒绝。
    pub async fn set_group_admin(
        &self,
        actor: &str,
        group_id: &str,
        target: &str,
        grant: bool,
    ) -> Result<String> {
        let group_id = validate::id(group_id)?.to_string();
        let target = validate::id(target)?.to_string();
        // 事务外快速失败，保持既有 404 语义；权威权限/计数/更新在事务内加锁重读。
        if !self.group_exists(&group_id).await? {
            return Err(PlatformError::NotFound);
        }
        self.role_of_row(&group_id, actor)
            .await?
            .ok_or(PlatformError::NotFound)?;
        self.role_of_row(&group_id, &target)
            .await?
            .ok_or(PlatformError::NotFound)?;

        let gid_tx = group_id.clone();
        let target_tx = target.clone();
        let new_role = self
            .db()
            .with_tx(move |c| async move {
                Self::set_group_admin_in_tx(&c, &gid_tx, actor, &target_tx, grant).await
            })
            .await?;
        self.invalidate_group(&group_id).await;
        self.audit(
            actor,
            if grant {
                "group.admin_grant"
            } else {
                "group.admin_revoke"
            },
            &target,
            &group_id,
        )
        .await;
        Ok(new_role)
    }

    /// `set_group_admin` 事务主体：群行锁 → 锁内重读 actor/目标角色 → owner 矩阵
    /// → owner 行不可改 → 幂等 → 末位 admin 对称保护 → CAS 更新影响行数检查。
    /// 群行优先加锁统一 group→member 锁序，与 `remove_member_in_tx` 一致，避免
    /// 并发 revoke/remove 形成锁反转或零管理员（#669 MEDIUM #10）。
    async fn set_group_admin_in_tx(
        c: &wxlike_platform::storage::StorageConnection,
        group_id: &str,
        actor: &str,
        target: &str,
        grant: bool,
    ) -> Result<String> {
        lock_group_row(c, group_id).await?;
        let actor_role = repo_role_of(c, group_id, actor)
            .await?
            .ok_or(PlatformError::NotFound)?;
        if actor_role != ROLE_OWNER {
            return Err(PlatformError::Forbidden);
        }
        let target_role = repo_role_of(c, group_id, target)
            .await?
            .ok_or(PlatformError::NotFound)?;
        if target_role == ROLE_OWNER {
            return Err(PlatformError::BadInput("cannot change the owner role"));
        }
        let new_role = if grant { ROLE_ADMIN } else { ROLE_MEMBER };
        if target_role == new_role {
            return Ok(new_role.to_string());
        }
        // 对称末位管理员保护：撤销最后一名 admin 与 remove_member 删除最后一名
        // admin 同口径拒绝（owner 是独立角色，不计入 admin 数）；群行锁串行化并发
        // revoke/remove，后到者在锁内读到计数 1 即被拒，不会产生零管理员。
        if !grant && target_role == ROLE_ADMIN && repo_count_admins(c, group_id).await? <= 1 {
            return Err(PlatformError::BadInput("cannot revoke the last admin"));
        }
        let changed = repo_set_member_role(c, group_id, target, new_role).await?;
        if changed == 0 {
            // 角色读取与更新之间目标行消失（理论上被群行锁排除），显式失败不吞错。
            return Err(PlatformError::NotFound);
        }
        Ok(new_role.to_string())
    }

    pub async fn group_members(&self, group_id: &str) -> Result<Vec<MemberRow>> {
        let c = self.db().acquire();
        repo_members(&c, group_id).await
    }

    /// 游标页：`group_members` 的下推版（#331 第 3 条）。
    ///
    /// 排序与全量版一致（`joined_at, user_id`），游标是上一页最后一行的
    /// `user_id`：先把游标行的 `joined_at` 查出来，再用键集条件
    /// `(joined_at, user_id) > 游标行` 一次取回这一页——大群不再整表取回再切。
    /// 语义与执行器旧的内存切片（#315）逐条一致：
    /// * `after_user` 缺省/为空 = 从第一页开始；
    /// * 游标已不在群里（被移出）= **空页**，不是从头再给一遍
    ///   （从头给会让翻页游标永远打转）；
    /// * `limit = None` = 游标之后全给，`Some(0)` = 空页，负数按 0 算。
    pub async fn group_members_page(
        &self,
        group_id: &str,
        after_user: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<MemberRow>> {
        let sql_limit: i64 = match limit {
            None => -1,
            Some(n) => n.max(0),
        };
        let c = self.db().acquire();
        members_page(&c, group_id, after_user, sql_limit).await
    }

    pub async fn group_summary(&self, me: &str) -> Result<Vec<GroupSummary>> {
        let c = self.db().acquire();
        summary(&c, me).await
    }

    /// Returns how many members were actually added (duplicates are idempotent).
    pub async fn add_members(
        &self,
        group_id: &str,
        actor: &str,
        user_ids: &[String],
    ) -> Result<usize> {
        let (added, group_id) = self
            .add_members_without_snapshot(group_id, actor, user_ids)
            .await?;
        if added > 0 {
            self.sync_mailbox_members(&group_id).await;
        }
        Ok(added)
    }

    /// 拉人但暂不刷新信箱快照：async HTTP 路径在阻塞池里调用，回到 async
    /// 上下文后直接 `.await` 快照任务（返回已校验的群 id 供后续使用）。
    pub(crate) async fn add_members_without_snapshot(
        &self,
        group_id: &str,
        actor: &str,
        user_ids: &[String],
    ) -> Result<(usize, String)> {
        let group_id = validate::id(group_id)?.to_string();
        self.assert_manager(&group_id, actor).await?;
        if !self.group_exists(&group_id).await? {
            return Err(PlatformError::NotFound);
        }
        let mut cleaned: Vec<String> = Vec::with_capacity(user_ids.len());
        for u in user_ids {
            let u = validate::id(u)?.to_string();
            if !cleaned.contains(&u) {
                cleaned.push(u);
            }
        }

        let now = wxlike_core::types::now_ms() as i64;
        // 成员上限校验 + 存在性校验 + 批量插入收敛进同一事务（#635 P1-5）：
        // 避免"先查后插"之间的并发窗口与半批成员落库；提交后再做缓存失效与
        // 信箱同步等事务外副作用。
        let gid_tx = group_id.clone();
        let added = self
            .db()
            .with_tx(move |c| async move {
                // 先锁群行（PG FOR UPDATE；SQLite 写事务序列化）：计数与插入在同一把
                // 锁内完成，并发 add_members/邀请直入不会在 READ COMMITTED 下突破上限
                // （#652 HIGH 6）。锁 helper 同时确认群存在。
                lock_group_row(&c, &gid_tx).await?;
                // 锁内重读 actor 角色：事务外 assert_manager 与本事务之间 actor 可能被
                // 降权/移除，必须在群行锁保护下复查，非 owner/admin 一律 Forbidden（#652
                // 评审 should-fix）；合法 owner/admin 的返回类型与行为不变。
                Self::assert_manager_in_tx(&c, &gid_tx, actor).await?;
                let current = member_count(&c, &gid_tx).await? as usize;
                let mut new_count = current;
                for u in &cleaned {
                    if !has_member(&c, &gid_tx, u).await? {
                        new_count += 1;
                    }
                }
                if new_count > MAX_GROUP_MEMBERS {
                    return Err(PlatformError::BadInput("group member limit exceeded"));
                }
                let mut added = 0usize;
                for u in &cleaned {
                    if !user_exists(&c, u).await? {
                        return Err(PlatformError::NotFound);
                    }
                    added += insert_member(&c, &gid_tx, u, ROLE_MEMBER, now).await?;
                }
                Ok(added)
            })
            .await?;
        self.invalidate_group(&group_id).await;
        Ok((added, group_id))
    }

    /// 移除成员（`DELETE /api/groups/{id}/members/{uid}`）。
    ///
    /// 权限矩阵（服务端强校验，前端隐藏不算数）：
    /// * owner：可移除普通成员与 admin，但不能移除 owner 行、不能移除最后一名 admin；
    /// * admin：只能移除普通成员；移除 admin 仅 owner 可做（403）；
    /// * 普通成员：403；非成员/目标不存在：404（不泄露存在性）。
    ///
    /// 移除自己（`target == actor`）复用 `Platform::leave_group` 的唯一实现，
    /// 不造第二套退群语义；owner 退群仍被 leave_group 拒绝（须先转让）。
    ///
    /// 被移除者的登录会话不做全局吊销：群成员身份不是会话凭据，踢人只影响
    /// 群投递（成员缓存失效 + 信箱快照重置，见下）；重新加入后恢复投递。
    pub async fn remove_member(&self, group_id: &str, actor: &str, target: &str) -> Result<()> {
        let group_id = self
            .remove_member_without_snapshot(group_id, actor, target)
            .await?;
        self.sync_mailbox_members(&group_id).await;
        Ok(())
    }

    /// 移除成员但暂不刷新信箱快照（async HTTP 路径在阻塞池里调用；
    /// 返回已校验的群 id）。移除自己时复用 [`Self::leave_group_without_snapshot`]。
    pub(crate) async fn remove_member_without_snapshot(
        &self,
        group_id: &str,
        actor: &str,
        target: &str,
    ) -> Result<String> {
        let group_id = validate::id(group_id)?.to_string();
        let target = validate::id(target)?.to_string();
        // 事务外快速失败，保持既有 404 语义；权威权限/计数/删除在事务内加锁重读。
        if !self.group_exists(&group_id).await? {
            return Err(PlatformError::NotFound);
        }
        self.role_of_row(&group_id, actor)
            .await?
            .ok_or(PlatformError::NotFound)?;
        self.role_of_row(&group_id, &target)
            .await?
            .ok_or(PlatformError::NotFound)?;

        // 移除自己 = 退群：必须在打开本方法写事务**之前**先走 leave_group（独立
        // 事务），否则同连接/同非重入 Mutex 会自锁（#652 HIGH 6）。
        if target == actor {
            return self.leave_group_without_snapshot(&group_id, actor).await;
        }
        let gid_tx = group_id.clone();
        let target_tx = target.clone();
        self.db()
            .with_tx(move |c| async move {
                Self::remove_member_in_tx(&c, &gid_tx, actor, &target_tx).await
            })
            .await?;
        self.invalidate_group(&group_id).await;
        self.audit(actor, "group.remove_member", &target, &group_id)
            .await;
        Ok(group_id)
    }

    /// Self-service exit. The owner cannot simply leave: ownership must move
    /// first, otherwise the group is left unmanageable.
    ///
    /// 角色检查与成员行删除收敛到同一事务并锁群行（#652 HIGH 6），避免并发转让/
    /// 踢出与退群交错产生半截状态；删除影响 0 行显式 NotFound。
    pub async fn leave_group(&self, group_id: &str, actor: &str) -> Result<()> {
        let group_id = self.leave_group_without_snapshot(group_id, actor).await?;
        self.sync_mailbox_members(&group_id).await;
        Ok(())
    }

    /// 退群但暂不刷新信箱快照：async HTTP 路径在阻塞池里调用，返回已校验的
    /// 群 id 供回到 async 上下文后 `.await` 快照任务。
    pub(crate) async fn leave_group_without_snapshot(
        &self,
        group_id: &str,
        actor: &str,
    ) -> Result<String> {
        let group_id = validate::id(group_id)?.to_string();
        let gid_tx = group_id.clone();
        self.db()
            .with_tx(move |c| async move {
                // 旧 role_of 对“群不存在/非成员”均返 Forbidden；群行锁的 NotFound 显式
                // 映射为 Forbidden，保持既有 HTTP 403 语义（其它错误原样传播）。
                lock_group_row(&c, &gid_tx).await.map_err(|e| match e {
                    PlatformError::NotFound => PlatformError::Forbidden,
                    other => other,
                })?;
                let role = repo_role_of(&c, &gid_tx, actor)
                    .await?
                    .ok_or(PlatformError::Forbidden)?;
                if role == ROLE_OWNER {
                    return Err(PlatformError::BadInput(
                        "owner must transfer the group before leaving",
                    ));
                }
                let deleted = delete_member(&c, &gid_tx, actor).await?;
                if deleted == 0 {
                    return Err(PlatformError::NotFound);
                }
                Ok(())
            })
            .await?;
        self.invalidate_group(&group_id).await;
        self.audit(actor, "group.leave", &group_id, "").await;
        Ok(group_id)
    }

    /// 事务内管理员权限复查（#652 评审 should-fix）：群行锁后在**同一事务**重读
    /// actor 角色，与事务外 `Platform::assert_manager` 同一矩阵（owner/admin 放行，
    /// 其余含非成员/已移除一律 `Forbidden`），消除"事务外检查通过、进入事务前被降权
    /// 或移除"的窄窗口。群不存在已由前置 `lock_group_row` 以 `NotFound` 保证，故此处
    /// 缺角色行只可能是非成员/被移除，按旧 `assert_manager` 语义归 `Forbidden`。
    ///
    /// `remove_member_in_tx` 因要区分 actor/目标角色且对缺 actor 行保留 `NotFound`
    /// 防御映射，保留其自有读取；本 helper 服务于"仅校验操作者是管理员"的写路径。
    async fn assert_manager_in_tx(
        c: &wxlike_platform::storage::StorageConnection,
        group_id: &str,
        actor: &str,
    ) -> Result<String> {
        let role = repo_role_of(c, group_id, actor)
            .await?
            .ok_or(PlatformError::Forbidden)?;
        if role == ROLE_OWNER || role == ROLE_ADMIN {
            Ok(role)
        } else {
            Err(PlatformError::Forbidden)
        }
    }

    /// `remove_member` 事务主体：群行锁 → 锁内重读角色 → 权限矩阵 → 最后 admin
    /// 保护 → 删除影响行检查。群行优先加锁统一 group→member 锁序，避免与
    /// `leave_group`/并发踢人形成锁反转（#652 HIGH 6）。
    async fn remove_member_in_tx(
        c: &wxlike_platform::storage::StorageConnection,
        group_id: &str,
        actor: &str,
        target: &str,
    ) -> Result<()> {
        lock_group_row(c, group_id).await?;
        let actor_role = repo_role_of(c, group_id, actor)
            .await?
            .ok_or(PlatformError::NotFound)?;
        let target_role = repo_role_of(c, group_id, target)
            .await?
            .ok_or(PlatformError::NotFound)?;
        // 普通成员无权移除任何人（含 owner）：先判权限，再判目标特殊角色。
        if actor_role != ROLE_OWNER && actor_role != ROLE_ADMIN {
            return Err(PlatformError::Forbidden);
        }
        if target_role == ROLE_OWNER {
            return Err(PlatformError::BadInput("cannot remove the group owner"));
        }
        // admin 之间的任免仅 owner；admin 不能踢另一个 admin。
        if target_role == ROLE_ADMIN && actor_role != ROLE_OWNER {
            return Err(PlatformError::Forbidden);
        }
        // 不能移除最后一名管理员（owner 是独立角色，不计入 admin 数）；群行锁串行化
        // 并发踢 admin，两并发删最后两名 admin 时后者在锁内读到计数 1 即被拒（#652）。
        if target_role == ROLE_ADMIN && repo_count_admins(c, group_id).await? <= 1 {
            return Err(PlatformError::BadInput("cannot remove the last admin"));
        }
        let deleted = delete_member(c, group_id, target).await?;
        if deleted == 0 {
            // 角色读取与删除之间成员行消失（理论上被群行锁排除），显式失败不吞错。
            return Err(PlatformError::NotFound);
        }
        Ok(())
    }

    pub async fn set_my_remark(&self, group_id: &str, actor: &str, remark: &str) -> Result<()> {
        let group_id = validate::id(group_id)?.to_string();
        let remark = validate::remark(remark)?.to_string();
        let c = self.db().acquire();
        let changed = repo_set_my_remark(&c, &group_id, actor, &remark).await?;
        wxlike_platform::db::ensure_updated(changed)?;
        Ok(())
    }

    /// Every group `user_id` belongs to (P1 search authorization: the set of
    /// conversations whose history and search results this user may see).
    pub(crate) async fn groups_of_user(&self, user_id: &str) -> Result<Vec<String>> {
        let c = self.db().acquire();
        repo_groups_of_user(&c, user_id).await
    }

    // ---- membership cache (used by the hub through Membership) ----

    pub async fn cached_members(&self, group_id: &str) -> Result<Option<Vec<String>>> {
        // 跨节点版本校验：先取 DB 当前版本（群不存在 = None，保持 DM/非群语义）。
        // 版本由 group_members 触发器在成员行 INSERT/DELETE 时原子自增，因此其它
        // 节点提交的成员变更一定会让这里读到的版本变大。
        let db_version = {
            let c = self.db().acquire();
            repo_group_members_version(&c, group_id).await?
        };
        let Some(db_version) = db_version else {
            return Ok(None);
        };
        // 锁内只做只读快照；版本一致才走快路径。未命中/落后时**先释放锁**再查库，
        // 避免持 std Mutex 跨同步 DB 调用阻塞其它缓存读与 invalidate（#636 P2）。
        let cached = {
            let guard = self
                .group_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.get(group_id).cloned()
        };
        if let Some(entry) = &cached {
            if entry.version == db_version {
                return Ok(Some(entry.members.clone()));
            }
        }
        let members: Vec<String> = self
            .group_members(group_id)
            .await?
            .into_iter()
            .map(|m| m.user_id)
            .collect();
        // 回填前双检：并发 miss 时可能已被其它线程填入；若其版本不旧于本次 DB
        // 版本则以缓存为准，不覆盖。
        let mut guard = self
            .group_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(existing) = guard.get(group_id) {
            if existing.version >= db_version {
                return Ok(Some(existing.members.clone()));
            }
        }
        guard.insert(
            group_id.to_string(),
            GroupCacheEntry {
                version: db_version,
                members: members.clone(),
            },
        );
        Ok(Some(members))
    }

    /// Drops the cached roster after any membership change, so the hub's next
    /// lookup cannot serve a stale member list.
    pub async fn invalidate_group(&self, group_id: &str) {
        let mut guard = self
            .group_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.remove(group_id);
    }

    /// Entries currently cached (tests assert invalidation dropped them).
    pub fn group_cache_len(&self) -> usize {
        self.group_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// 群可见性：仅群主。写入 `group_meta`（关系域的群元数据表）。
    ///
    /// `private` 的含义是"不出现在发现 / 搜索里"，不是"成员看不到"——
    /// 非成员读群信息本来就是 403（见 `group_info`）。
    pub(crate) async fn set_group_visibility(
        &self,
        actor: &str,
        group_id: &str,
        visibility: &str,
    ) -> Result<()> {
        let vis = match visibility {
            "public" | "private" => visibility,
            _ => return Err(PlatformError::BadInput("visibility")),
        };
        let c = self.db().acquire();
        let Some(owner) = owner_of(&c, group_id).await? else {
            return Err(PlatformError::NotFound);
        };
        if owner != actor {
            return Err(PlatformError::Forbidden);
        }
        set_visibility(&c, group_id, vis).await?;
        Ok(())
    }

    /// 解散群：仅群主。软删（`group_meta.dissolved_at`），返回需要通知的成员。
    ///
    /// 不删 `groups` / `group_members` / 消息：解散是可追溯事件，历史消息仍要能读；
    /// "不能再写"由 `dissolved` 判定，不靠删数据。
    pub(crate) async fn dissolve_group(&self, actor: &str, group_id: &str) -> Result<Vec<String>> {
        let now = wxlike_core::types::now_ms() as i64;
        let c = self.db().acquire();
        let Some(owner) = owner_of(&c, group_id).await? else {
            return Err(PlatformError::NotFound);
        };
        if owner != actor {
            return Err(PlatformError::Forbidden);
        }
        mark_dissolved(&c, group_id, now, actor).await?;
        member_ids(&c, group_id).await
    }

    /// 群元数据（可见性 / 解散）—— 缺行时按 public、未解散处理。
    pub(crate) async fn group_meta_of(&self, group_id: &str) -> Result<(String, bool)> {
        let c = self.db().acquire();
        let row = meta_of(&c, group_id).await?;
        Ok(match row {
            Some((vis, dissolved)) => (vis, dissolved.is_some()),
            None => ("public".to_string(), false),
        })
    }

    /// 群二维码 / 邀请加入判定（供 `POST /api/v1/qr` 的 group target 复用；
    /// discovery_mount 由扫码/同步代理维护，本方法只提供权威群侧事实）。
    ///
    /// 回答四件事：群是否存在、是否已解散、可见性（public/private）、
    /// 调用者是否已是成员、入群是否需要审批。`joinable` = 存在且未解散且
    /// 尚非成员——审批开时 `join_by_token` 会落 pending，审批关时直接入群。
    pub(crate) async fn group_qr_joinability(
        &self,
        group_id: &str,
        user_id: &str,
    ) -> Result<GroupQrJoinability> {
        let group_id = validate::id(group_id)?.to_string();
        if !self.group_exists(&group_id).await? {
            return Ok(GroupQrJoinability {
                group_id,
                exists: false,
                dissolved: false,
                visibility: String::new(),
                already_member: false,
                approval_required: false,
                joinable: false,
            });
        }
        let (visibility, dissolved) = self.group_meta_of(&group_id).await?;
        let already_member = self.is_member(&group_id, user_id).await?;
        let approval_required = self.join_approval_enabled(&group_id).await?;
        Ok(GroupQrJoinability {
            joinable: !dissolved && !already_member,
            group_id,
            exists: true,
            dissolved,
            visibility,
            already_member,
            approval_required,
        })
    }

    /// 便捷判定：该用户能否凭有效邀请/二维码发起入群（存在、未解散、非成员）。
    /// 审批开关不影响 `joinable`——审批开时走 pending，由管理员批准后成为成员。
    pub(crate) async fn may_join_by_qr(&self, group_id: &str, user_id: &str) -> Result<bool> {
        Ok(self.group_qr_joinability(group_id, user_id).await?.joinable)
    }
}

/// 读 `Idempotency-Key` 头（建群与加人共用）：缺失/空/非法都当没带。
pub(crate) fn idempotency_key(headers: &axum::http::HeaderMap) -> Option<String> {
    headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

/// Group ops are announced inside the group as a `MsgKind::System` envelope.
pub(crate) fn group_notice(
    group_id: &str,
    actor: &str,
    recipients: &[String],
    text: &str,
) -> wxlike_core::Envelope {
    wxlike_platform::system_envelope(group_id, actor, recipients.to_vec(), text)
}

/// `group_qr_joinability` 的返回视图：二维码签发/扫码代理据此决定
/// 直接入群、转审批还是拒绝，并可向客户端回显 public/private 与解散状态。
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct GroupQrJoinability {
    pub group_id: String,
    pub exists: bool,
    pub dissolved: bool,
    /// `public` / `private`；群不存在时为空串。
    pub visibility: String,
    pub already_member: bool,
    /// 群是否开启入群审批（开启时 token 入群转 pending）。
    pub approval_required: bool,
    /// 存在 + 未解散 + 非成员。
    pub joinable: bool,
}

#[cfg(test)]
mod tests {
    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("rt")
            .block_on(f)
    }
    use super::*;
    use crate::relations_mount::RelationsService;
    use wxlike_platform::storage::params;
    use wxlike_platform::Platform;

    fn sqlite_platform() -> std::sync::Arc<RelationsService> {
        let platform = Platform::in_memory_with(wxlike_platform::PlatformOptions {
            session_ttl_ms: 60_000,
            pbkdf2_rounds: 1_000,
            ..Default::default()
        })
        .expect("open in-memory sqlite platform");
        RelationsService::new(std::sync::Arc::new(platform))
    }

    /// #652 评审 should-fix：事务内管理员复查矩阵——owner/admin 放行，普通成员与
    /// 非成员（含被移除者）一律 `Forbidden`；缺角色行不得误判为 `NotFound`。
    #[tokio::test]
    async fn assert_manager_in_tx_matrix_and_missing_role() {
        let p = sqlite_platform();
        let owner = p.register("owner", "pw").await.expect("register owner");
        let admin = p.register("admin", "pw").await.expect("register admin");
        let member = p.register("member", "pw").await.expect("register member");
        let gid = p
            .create_group(&owner, "g", &[])
            .await
            .expect("create group");
        {
            let c = p.db().acquire();
            c.execute(
                "INSERT INTO group_members(group_id, user_id, role, my_remark, joined_at) \
                 VALUES(?1, ?2, 'admin', '', 1)",
                params![gid, admin],
            )
            .await
            .expect("seed admin");
            c.execute(
                "INSERT INTO group_members(group_id, user_id, role, my_remark, joined_at) \
                 VALUES(?1, ?2, 'member', '', 1)",
                params![gid, member],
            )
            .await
            .expect("seed member");
        }
        p.db()
            .with_tx(move |c| async move {
                assert_eq!(
                    RelationsService::assert_manager_in_tx(&c, &gid, &owner)
                        .await?
                        .as_str(),
                    ROLE_OWNER
                );
                assert_eq!(
                    RelationsService::assert_manager_in_tx(&c, &gid, &admin)
                        .await?
                        .as_str(),
                    ROLE_ADMIN
                );
                let err = RelationsService::assert_manager_in_tx(&c, &gid, &member)
                    .await
                    .unwrap_err();
                assert!(
                    format!("{err:?}").contains("Forbidden"),
                    "plain member must be Forbidden: {err:?}"
                );
                let err = RelationsService::assert_manager_in_tx(&c, &gid, "outsider")
                    .await
                    .unwrap_err();
                assert!(
                    format!("{err:?}").contains("Forbidden"),
                    "non-member must be Forbidden: {err:?}"
                );
                Ok(())
            })
            .await
            .expect("tx");
    }

    /// #669 MEDIUM #10 负向回归：撤销最后一名 admin 必须与 remove_member 删除
    /// 最后 admin 对称拒绝；非 owner 操作者 403；幂等与多 admin 正常路径不变。
    #[tokio::test]
    async fn set_group_admin_revokes_last_admin_symmetrically() {
        let p = sqlite_platform();
        let owner = p.register("owner", "pw").await.expect("register owner");
        let admin = p.register("admin", "pw").await.expect("register admin");
        let other = p.register("other", "pw").await.expect("register other");
        let gid = p
            .create_group(&owner, "g", &[])
            .await
            .expect("create group");
        p.add_members(&gid, &owner, &[admin.clone(), other.clone()])
            .await
            .expect("add members");

        assert_eq!(
            p.set_group_admin(&owner, &gid, &admin, true)
                .await
                .expect("grant"),
            ROLE_ADMIN
        );
        // 非 owner（admin 自己）不能任免管理员。
        let err = p
            .set_group_admin(&admin, &gid, &other, true)
            .await
            .unwrap_err();
        assert!(format!("{err:?}").contains("Forbidden"), "got {err:?}");

        // 撤销唯一 admin：对称末位保护拒绝，角色保持 admin。
        let err = p
            .set_group_admin(&owner, &gid, &admin, false)
            .await
            .unwrap_err();
        assert!(
            format!("{err:?}").contains("last admin"),
            "revoking the last admin must be rejected: {err:?}"
        );
        assert_eq!(p.role_of(&gid, &admin).await.expect("role"), ROLE_ADMIN);

        // 第二名 admin 在位时，撤销其中一名成功。
        p.set_group_admin(&owner, &gid, &other, true)
            .await
            .expect("grant other");
        assert_eq!(
            p.set_group_admin(&owner, &gid, &admin, false)
                .await
                .expect("revoke"),
            ROLE_MEMBER
        );
        assert_eq!(p.role_of(&gid, &admin).await.expect("role"), ROLE_MEMBER);
        assert_eq!(p.role_of(&gid, &other).await.expect("role"), ROLE_ADMIN);

        // 幂等：目标已是 member 时重复撤销不报错、不写库。
        assert_eq!(
            p.set_group_admin(&owner, &gid, &admin, false)
                .await
                .expect("idempotent revoke"),
            ROLE_MEMBER
        );
        // owner 行不可被任免。
        let err = p
            .set_group_admin(&owner, &gid, &owner, false)
            .await
            .unwrap_err();
        assert!(format!("{err:?}").contains("owner role"), "got {err:?}");
    }

    /// #669 MEDIUM #10 SQLite 双线程 Barrier 并发：一个线程 revoke admin、另一个
    /// 线程 remove 另一名 admin，群行锁/写事务串行化后恰好一个成功，最终至少保留
    /// 一名 admin（不产生零管理员），且失败者必须是末位保护拒绝而非越权/吞错。
    #[tokio::test]
    async fn sqlite_concurrent_revoke_and_remove_never_zero_admins() {
        use std::sync::{Arc, Barrier};

        let p = sqlite_platform();
        let owner = p.register("owner", "pw").await.expect("owner");
        let a1 = p.register("a1", "pw").await.expect("a1");
        let a2 = p.register("a2", "pw").await.expect("a2");
        let gid = p.create_group(&owner, "g", &[]).await.expect("group");
        p.add_members(&gid, &owner, &[a1.clone(), a2.clone()])
            .await
            .expect("add members");
        p.set_group_admin(&owner, &gid, &a1, true)
            .await
            .expect("grant a1");
        p.set_group_admin(&owner, &gid, &a2, true)
            .await
            .expect("grant a2");

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for (target, op) in [(a1.clone(), "revoke"), (a2.clone(), "remove")] {
            let p = Arc::clone(&p);
            let barrier = Arc::clone(&barrier);
            let gid = gid.clone();
            let owner = owner.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                block_on(async move {
                    match op {
                        "revoke" => p
                            .set_group_admin(&owner, &gid, &target, false)
                            .await
                            .map(|_| ()),
                        "remove" => p.remove_member(&gid, &owner, &target).await,
                        _ => unreachable!(),
                    }
                })
            }));
        }

        let mut ok = 0usize;
        let mut rejected = 0usize;
        for h in handles {
            match h.join().expect("worker thread") {
                Ok(()) => ok += 1,
                Err(e) => {
                    assert!(
                        format!("{e:?}").contains("last admin"),
                        "loser must be the last-admin guard, got {e:?}"
                    );
                    rejected += 1;
                }
            }
        }
        assert_eq!(ok, 1, "并发 revoke/remove 恰好一个成功");
        assert_eq!(rejected, 1, "另一个被末位管理员保护拒绝");

        let c = p.db().acquire();
        let admins: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND role = 'admin'",
                params![gid],
                |r| r.get(0),
            )
            .await
            .expect("count admins");
        let members: i64 = c
            .query_row(
                "SELECT COUNT(*) FROM group_members WHERE group_id = ?1",
                params![gid],
                |r| r.get(0),
            )
            .await
            .expect("count members");
        assert_eq!(admins, 1, "不得产生零管理员");
        // 调度不同：revoke 先赢 → a1 降为 member、a2 留任 admin（3 人）；
        // remove 先赢 → a2 被删、a1 留任 admin（2 人）。两种结局都不得零管理员。
        assert!(
            (2..=3).contains(&members),
            "owner 与剩余管理员必须仍在群内: {members}"
        );
    }
}

#[cfg(test)]
mod pg_concurrency_tests {
    fn block_on<F: std::future::Future>(f: F) -> F::Output {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("rt")
            .block_on(f)
    }
    use std::sync::{Arc, Barrier, Mutex};
    use wxlike_platform::storage::params;
    use wxlike_platform::storage::StorageConnection;
    use wxlike_platform::Platform;

    use crate::relations_mount::RelationsService;

    static PG_ENV_LOCK: Mutex<()> = Mutex::new(());

    /// 持有 `PG_ENV_LOCK` 直到测试函数结束。`open_pg` 返回时 guard 不能 drop，否则
    /// 测试体（含 worker 线程 `Platform::open_with` 仍读 `WXLIKE_*` env）期间锁已释放，
    /// 无法串行化并发 `set_var`。`Deref` 到 `Platform`，既有调用点 `let Some(p) =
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

    async fn seed_user(c: &StorageConnection, id: &str) {
        c.execute(
            "INSERT INTO users(id, name, pw_salt, pw_hash, pw_rounds, avatar, signature, created_at) \
             VALUES(?1, ?1, 'x', 'x', 1, '', '', 0)",
            params![id],
        )
        .await.expect("seed user");
    }

    async fn seed_member(c: &StorageConnection, gid: &str, uid: &str, role: &str) {
        c.execute(
            "INSERT INTO group_members(group_id, user_id, role, my_remark, joined_at) \
             VALUES(?1, ?2, ?3, '', 1)",
            params![gid, uid, role],
        )
        .await
        .expect("seed member");
    }

    async fn member_count(c: &StorageConnection, gid: &str) -> i64 {
        c.query_row(
            "SELECT COUNT(*) FROM group_members WHERE group_id = ?1",
            params![gid],
            |r| r.get(0),
        )
        .await
        .expect("count")
    }

    async fn admin_count(c: &StorageConnection, gid: &str) -> i64 {
        c.query_row(
            "SELECT COUNT(*) FROM group_members WHERE group_id = ?1 AND role = 'admin'",
            params![gid],
            |r| r.get(0),
        )
        .await
        .expect("admin count")
    }

    /// #652 任务 3：真实 PG 行锁下并发 add_members 最多到 MAX_GROUP_MEMBERS。
    #[tokio::test]
    async fn postgres_652_add_members_cap_never_exceeded() {
        let Some(p) = open_pg() else { return };
        let suffix = wxlike_platform::auth::random_hex(8);
        // 直接播种的 user id 会经 validate::id（仅 ASCII 字母数字），不得含 `-`/`_`。
        let owner = format!("pg652capo{suffix}");
        seed_user(&p.db().acquire(), &owner).await;
        let gid = p
            .create_group(&owner, "pg652-cap", &[])
            .await
            .expect("create group");

        // owner 已占 1 席；再塞 997 → 998，距上限 2。
        {
            let c = p.db().acquire();
            for i in 0..997 {
                let uid = format!("pg652capm{suffix}{i:04}");
                seed_user(&c, &uid).await;
                seed_member(&c, &gid, &uid, "member").await;
            }
        }
        assert_eq!(member_count(&p.db().acquire(), &gid).await, 998);

        let mut new_users = Vec::new();
        for i in 0..8 {
            let uid = format!("pg652capn{suffix}{i:02}");
            seed_user(&p.db().acquire(), &uid).await;
            new_users.push(uid);
        }

        let barrier = Arc::new(Barrier::new(8));
        let mut handles = Vec::new();
        for uid in new_users {
            let barrier = barrier.clone();
            let gid = gid.clone();
            let owner = owner.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                block_on(async move {
                    let worker = RelationsService::new(Arc::new(
                        Platform::open_with(None, wxlike_platform::PlatformOptions::default())
                            .expect("open worker PG platform"),
                    ));
                    worker.add_members(&gid, &owner, &[uid]).await
                })
            }));
        }
        let mut ok = 0usize;
        let mut cap_err = 0usize;
        for h in handles {
            match h.join().expect("add worker thread") {
                Ok(n) => {
                    assert_eq!(n, 1);
                    ok += 1;
                }
                Err(e) => {
                    assert!(
                        format!("{e:?}").contains("group member limit exceeded"),
                        "got {e:?}"
                    );
                    cap_err += 1;
                }
            }
        }
        assert_eq!(ok, 2, "998 + 2 到上限");
        assert_eq!(cap_err, 6, "其余并发被上限拒绝");
        assert_eq!(member_count(&p.db().acquire(), &gid).await, 1_000);

        let c = p.db().acquire();
        c.execute(
            "DELETE FROM group_members WHERE group_id = ?1",
            params![gid],
        )
        .await
        .expect("cleanup members");
        c.execute("DELETE FROM groups WHERE id = ?1", params![gid])
            .await
            .expect("cleanup group");
        c.execute(
            "DELETE FROM users WHERE id LIKE ?1",
            params![format!("%{suffix}%")],
        )
        .await
        .expect("cleanup users");
    }

    /// #652 任务 4：真实 PG 行锁下并发移除最后两名 admin 只能成功一个。
    #[tokio::test]
    async fn postgres_652_remove_last_admins_serialized() {
        let Some(p) = open_pg() else { return };
        let suffix = wxlike_platform::auth::random_hex(8);
        // 直接播种的 user id 会经 validate::id（仅 ASCII 字母数字），不得含 `-`/`_`。
        let owner = format!("pg652admo{suffix}");
        let a1 = format!("pg652adma1{suffix}");
        let a2 = format!("pg652adma2{suffix}");
        seed_user(&p.db().acquire(), &owner).await;
        seed_user(&p.db().acquire(), &a1).await;
        seed_user(&p.db().acquire(), &a2).await;
        let gid = p
            .create_group(&owner, "pg652-adm", &[])
            .await
            .expect("create group");
        {
            let c = p.db().acquire();
            seed_member(&c, &gid, &a1, "admin").await;
            seed_member(&c, &gid, &a2, "admin").await;
        }
        assert_eq!(admin_count(&p.db().acquire(), &gid).await, 2);

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for target in [a1.clone(), a2.clone()] {
            let barrier = barrier.clone();
            let gid = gid.clone();
            let owner = owner.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                block_on(async move {
                    let worker = RelationsService::new(Arc::new(
                        Platform::open_with(None, wxlike_platform::PlatformOptions::default())
                            .expect("open worker PG platform"),
                    ));
                    worker.remove_member(&gid, &owner, &target).await
                })
            }));
        }
        let mut ok = 0usize;
        let mut last_admin_err = 0usize;
        for h in handles {
            match h.join().expect("remove worker thread") {
                Ok(()) => ok += 1,
                Err(e) => {
                    assert!(format!("{e:?}").contains("last admin"), "got {e:?}");
                    last_admin_err += 1;
                }
            }
        }
        assert_eq!(ok, 1, "恰好移除一名 admin");
        assert_eq!(last_admin_err, 1, "另一名被最后管理员保护拒绝");
        assert_eq!(admin_count(&p.db().acquire(), &gid).await, 1);
        // 初始 owner+a1+a2=3；并发移除恰有一名 admin 成功，最终为 owner + 剩余 1 名 admin = 2。
        assert_eq!(member_count(&p.db().acquire(), &gid).await, 2);

        let c = p.db().acquire();
        c.execute(
            "DELETE FROM group_members WHERE group_id = ?1",
            params![gid],
        )
        .await
        .expect("cleanup members");
        c.execute("DELETE FROM groups WHERE id = ?1", params![gid])
            .await
            .expect("cleanup group");
        c.execute(
            "DELETE FROM users WHERE id LIKE ?1",
            params![format!("%{suffix}%")],
        )
        .await
        .expect("cleanup users");
    }

    /// #669 MEDIUM #10：真实 PG 行锁下并发 revoke 一名 admin 与 remove 另一名 admin，
    /// 恰好一个成功；后到者在锁内读到 admin 计数 1 被末位保护拒绝，最终不产生零管理员。
    #[tokio::test]
    async fn postgres_669_set_admin_revoke_vs_remove_serialized() {
        let Some(p) = open_pg() else { return };
        let suffix = wxlike_platform::auth::random_hex(8);
        let owner = format!("pg669admo{suffix}");
        let a1 = format!("pg669adma1{suffix}");
        let a2 = format!("pg669adma2{suffix}");
        seed_user(&p.db().acquire(), &owner).await;
        seed_user(&p.db().acquire(), &a1).await;
        seed_user(&p.db().acquire(), &a2).await;
        let gid = p
            .create_group(&owner, "pg669-adm", &[])
            .await
            .expect("create group");
        {
            let c = p.db().acquire();
            seed_member(&c, &gid, &a1, "admin").await;
            seed_member(&c, &gid, &a2, "admin").await;
        }
        assert_eq!(admin_count(&p.db().acquire(), &gid).await, 2);

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        // T1：owner 撤销 a1；T2：owner 移除 a2。
        for (target, op) in [(a1.clone(), "revoke"), (a2.clone(), "remove")] {
            let barrier = barrier.clone();
            let gid = gid.clone();
            let owner = owner.clone();
            handles.push(std::thread::spawn(move || {
                barrier.wait();
                block_on(async move {
                    let worker = RelationsService::new(Arc::new(
                        Platform::open_with(None, wxlike_platform::PlatformOptions::default())
                            .expect("open worker PG platform"),
                    ));
                    match op {
                        "revoke" => worker
                            .set_group_admin(&owner, &gid, &target, false)
                            .await
                            .map(|_| ()),
                        "remove" => worker.remove_member(&gid, &owner, &target).await,
                        _ => unreachable!(),
                    }
                })
            }));
        }
        let mut ok = 0usize;
        let mut last_admin_err = 0usize;
        for h in handles {
            match h.join().expect("worker thread") {
                Ok(()) => ok += 1,
                Err(e) => {
                    assert!(
                        format!("{e:?}").contains("last admin"),
                        "loser must be last-admin guard: {e:?}"
                    );
                    last_admin_err += 1;
                }
            }
        }
        assert_eq!(ok, 1, "恰好一个并发操作成功");
        assert_eq!(last_admin_err, 1, "另一个被末位管理员保护拒绝");
        assert_eq!(
            admin_count(&p.db().acquire(), &gid).await,
            1,
            "不得零管理员"
        );
        let members = member_count(&p.db().acquire(), &gid).await;
        assert!(
            (2..=3).contains(&members),
            "owner 与剩余管理员必须在群内: {members}"
        );

        let c = p.db().acquire();
        c.execute(
            "DELETE FROM group_members WHERE group_id = ?1",
            params![gid],
        )
        .await
        .expect("cleanup members");
        c.execute("DELETE FROM groups WHERE id = ?1", params![gid])
            .await
            .expect("cleanup group");
        c.execute(
            "DELETE FROM users WHERE id LIKE ?1",
            params![format!("%{suffix}%")],
        )
        .await
        .expect("cleanup users");
    }
}
