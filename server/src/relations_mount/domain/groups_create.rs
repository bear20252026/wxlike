//! 建群命令面（S-04）：单事务 `idem_claim` → 写群+成员 → 幂等回执。
//!
//! 从 [`crate::relations_mount::domain::groups`] 拆出，避免 `groups.rs` 同时承载读模型、成员管理与
//! 建群事务而越过单文件增长线。建群的幂等状态机复用
//! [`wxlike_platform::domain::idem`]（钱包 `wallet_idem` 与通用 `idempotency` 的单一实现），
//! 不在本模块另写第二套占位/分类。

use wxlike_platform::error::{PlatformError, Result};
use wxlike_platform::validate;
use wxlike_platform::{MailboxRead, PendingMemberSnapshot};

use crate::relations_mount::domain::groups::{MAX_GROUP_MEMBERS, ROLE_MEMBER, ROLE_OWNER};
use crate::relations_mount::repo::groups::{insert_group, insert_member, user_exists};
use wxlike_platform::domain::idem::{idem_complete, idem_guard, IdemCtx, IDEM_TABLE_GENERIC};

/// 建群幂等结果：`Done` 携带新群 id、群主显示名与首次响应；`Replay` 原样
/// 回放首次响应（不再建群、不再发通知）。
pub(crate) enum GroupCreateOutcome {
    Done {
        group_id: String,
        creator_name: String,
        reply: serde_json::Value,
    },
    Replay(serde_json::Value),
}

/// 建群入参的纯校验结果（事务前完成，无效请求不占事务）。
struct PreparedGroup {
    id: String,
    owner: String,
    name: String,
    requested: Vec<String>,
    now: i64,
}

impl crate::relations_mount::RelationsService {
    /// 建群入参的纯校验（事务前完成，无效请求不占事务）。
    async fn prepare_group_create(
        owner: &str,
        name: &str,
        member_ids: &[String],
    ) -> Result<PreparedGroup> {
        let name = validate::name(name)?;
        let owner = validate::id(owner)?.to_string();
        let id = wxlike_platform::auth::random_hex(8);
        let now = wxlike_core::types::now_ms() as i64;

        // de-duplicate requested members, keep caller order for the log
        let mut requested: Vec<String> = Vec::with_capacity(member_ids.len());
        for m in member_ids {
            let m = validate::id(m)?.to_string();
            if m != owner && !requested.contains(&m) {
                requested.push(m);
            }
        }
        if requested.len() + 1 > MAX_GROUP_MEMBERS {
            return Err(PlatformError::BadInput("group member limit exceeded"));
        }
        Ok(PreparedGroup {
            id,
            owner,
            name: name.to_string(),
            requested,
            now,
        })
    }

    /// 事务内写群行 + 群主/成员行；调用方负责 `with_tx` 边界。
    async fn insert_group_rows(
        port: &wxlike_platform::storage::StorageConnection,
        prep: &PreparedGroup,
    ) -> Result<()> {
        for m in &prep.requested {
            if !user_exists(port, m).await? {
                return Err(PlatformError::NotFound);
            }
        }
        insert_group(port, &prep.id, &prep.name, &prep.owner, prep.now).await?;
        insert_member(port, &prep.id, &prep.owner, ROLE_OWNER, prep.now).await?;
        for m in &prep.requested {
            insert_member(port, &prep.id, m, ROLE_MEMBER, prep.now).await?;
        }
        Ok(())
    }

    pub async fn create_group(
        &self,
        owner: &str,
        name: &str,
        member_ids: &[String],
    ) -> Result<String> {
        // 无幂等键时守卫必为 Fresh，不可能产生 Replay；用 let-else 收敛。
        let GroupCreateOutcome::Done { group_id, .. } = self
            .create_group_with_idem(owner, name, member_ids, None)
            .await?
        else {
            unreachable!("无幂等键的建群不可能产生 Replay")
        };
        Ok(group_id)
    }

    /// 建群主入口：带键时 `idem_claim` 占位 → 建群+成员 → 幂等回执在
    /// **同一事务**提交（S-04）；`Replay` 直接回放首次响应，`Conflict`/
    /// `InFlight` 由守卫返回 409，不建群。无键时跳过占位/回执。
    pub(crate) async fn create_group_with_idem(
        &self,
        owner: &str,
        name: &str,
        member_ids: &[String],
        idem: Option<IdemCtx<'_>>,
    ) -> Result<GroupCreateOutcome> {
        let (outcome, _) = self
            .create_group_with_idem_inner(owner, name, member_ids, idem, true)
            .await?;
        Ok(outcome)
    }

    /// 建群但暂不刷新信箱快照：async HTTP 路径在阻塞池里调用，返回结果与
    /// 待执行的快照任务，回到 async 上下文后直接 `.await` 快照端口。
    pub(crate) async fn create_group_with_idem_without_snapshot(
        &self,
        owner: &str,
        name: &str,
        member_ids: &[String],
        idem: Option<IdemCtx<'_>>,
    ) -> Result<(GroupCreateOutcome, Option<PendingMemberSnapshot>)> {
        self.create_group_with_idem_inner(owner, name, member_ids, idem, false)
            .await
    }

    async fn create_group_with_idem_inner(
        &self,
        owner: &str,
        name: &str,
        member_ids: &[String],
        idem: Option<IdemCtx<'_>>,
        sync_snapshot: bool,
    ) -> Result<(GroupCreateOutcome, Option<PendingMemberSnapshot>)> {
        let prep = Self::prepare_group_create(owner, name, member_ids).await?;
        let creator_id = prep.owner.clone();
        let key = idem.as_ref().map(|c| c.key.to_string());
        let outcome = self
            .db()
            .with_tx(move |port| async move {
                let now = wxlike_core::types::now_ms() as i64;
                if let Some(replay) =
                    idem_guard(&port, IDEM_TABLE_GENERIC, &prep.owner, idem.as_ref(), now).await?
                {
                    return Ok(GroupCreateOutcome::Replay(replay));
                }
                Self::insert_group_rows(&port, &prep).await?;
                // 测试故障点：群行/成员行写入后、回执与提交前失败 → 整笔回滚，
                // 模拟进程在 commit 前崩溃（占位与群行一起消失，重试不重复建群）。
                if self
                    .fault_after_group_create
                    .load(std::sync::atomic::Ordering::SeqCst)
                {
                    return Err(PlatformError::Internal(
                        "fault injection: crash after group insert before commit".into(),
                    ));
                }
                let reply = serde_json::json!({
                    "group_id": prep.id,
                    "members": prep.requested.len() + 1,
                });
                if let Some(key) = &key {
                    idem_complete(
                        &port,
                        IDEM_TABLE_GENERIC,
                        &prep.owner,
                        key,
                        &reply.to_string(),
                    )
                    .await?;
                }
                Ok(GroupCreateOutcome::Done {
                    group_id: prep.id.clone(),
                    creator_name: String::new(),
                    reply,
                })
            })
            .await?;

        let GroupCreateOutcome::Done {
            group_id, reply, ..
        } = outcome
        else {
            return Ok((outcome, None));
        };
        // 提交后的缓存/信箱副作用：必须在事务提交后做，避免锁内重入。
        self.invalidate_group(&group_id).await;
        self.set_owner_kind(&group_id, wxlike_message::OwnerType::Group)
            .await?;
        let snapshot = if sync_snapshot {
            self.sync_mailbox_members(&group_id).await;
            None
        } else {
            self.mailbox_snapshot_job(&group_id).await
        };
        let creator_name = self
            .profile_of(&creator_id)
            .await
            .map(|u| u.name)
            .unwrap_or_default();
        Ok((
            GroupCreateOutcome::Done {
                group_id,
                creator_name,
                reply,
            },
            snapshot,
        ))
    }
}
