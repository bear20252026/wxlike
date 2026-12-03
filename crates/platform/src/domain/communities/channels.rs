//! 频道角色与频道消息：频道角色继承/权限闸门、建频道、发/撤消息、
//! 频道角色授予与信箱成员快照同步。

use super::*;

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;

use crate::domain::repo::communities::{
    channel_ids as repo_channel_ids,
    channel_role_raw as repo_channel_role,
    channel_roles_raw as repo_channel_roles_raw,
    community_member_ids as repo_community_member_ids,
    delete_channel_role as repo_delete_channel_role,
    insert_channel as repo_insert_channel,
    list_channels as repo_list_channels,
    upsert_channel_role as repo_upsert_channel_role,
};

fn valid_kind(kind: &str) -> bool {
    CHANNEL_KINDS.contains(&kind)
}


impl Platform {
    // ---- 频道角色（C2）----

    /// 频道专属的那一行；没有行 = 继承社区角色。
    fn channel_role_row(&self, channel: &str, user: &str) -> Result<Option<ChannelRole>> {
        let c = self.db().acquire();
        let stored = repo_channel_role(&c, channel, user)?;
        Ok(stored.and_then(|s| ChannelRole::parse(&s)))
    }

    /// 有效频道角色：专属行优先，其次继承社区角色，都不是成员 = `None`。
    pub(crate) fn effective_channel_role(
        &self,
        channel: &str,
        user: &str,
    ) -> Result<Option<ChannelRole>> {
        if let Some(role) = self.channel_role_row(channel, user)? {
            return Ok(Some(role));
        }
        let Some(community) = self.channel_community(channel)? else {
            return Err(PlatformError::NotFound);
        };
        Ok(self
            .community_role(&community, user)?
            .map(ChannelRole::from_community))
    }

    /// 频道内的权限点判定（与 `Platform::can` 同形状：没权限返回 false，
    /// 不返回错误——UI 要能把按钮显示成灰的）。频道不存在才报错。
    pub(crate) fn can_in_channel(
        &self,
        channel: &str,
        user: &str,
        perm: crate::domain::perms::Perm,
    ) -> Result<bool> {
        Ok(match self.effective_channel_role(channel, user)? {
            Some(role) => channel_role_perms(role).contains(&perm),
            None => false,
        })
    }

    /// 频道内的硬闸门：非成员与缺权限点都是 403。
    pub(super) fn require_in_channel(
        &self,
        channel: &str,
        user: &str,
        perm: crate::domain::perms::Perm,
    ) -> Result<ChannelRole> {
        let role = self
            .effective_channel_role(channel, user)?
            .ok_or(PlatformError::Forbidden)?;
        if channel_role_perms(role).contains(&perm) {
            Ok(role)
        } else {
            Err(PlatformError::Forbidden)
        }
    }

    /// 发消息要过的三道闸：客户端可发类型 → 类型权限点（文字 / 附件）→ 频道形态。
    fn require_send_allowed(&self, channel: &str, user: &str, type_id: &str) -> Result<()> {
        if !CLIENT_SENDABLE.contains(&type_id) {
            return Err(PlatformError::BadInput(
                "kind must be text|image|msg.file|msg.sticker|msg.voice|msg.video",
            ));
        }
        let by_type = perm_for_type(type_id).ok_or(PlatformError::BadInput(
            "message type not allowed in a channel",
        ))?;
        self.require_in_channel(channel, user, by_type)?;
        if self.channel_kind(channel)?.as_deref() == Some("announce") {
            self.require_in_channel(channel, user, crate::domain::perms::Perm::PostInAnnounce)?;
        }
        Ok(())
    }
    // ---- 频道 ----

    pub(crate) fn create_channel(
        &self,
        community: &str,
        actor: &str,
        name: &str,
        kind: &str,
    ) -> Result<String> {
        let community = validate::id(community)?;
        self.require_manager(community, actor)?;
        let name = validate::name(name)?;
        if !valid_kind(kind) {
            return Err(PlatformError::BadInput(
                "kind must be text|announce|voice|live",
            ));
        }
        let id = crate::auth::random_hex(8);
        let c = self.db().acquire();
        repo_insert_channel(
            &c,
            &id,
            community,
            name,
            kind,
            wxlike_core::types::now_ms() as i64,
        )?;
        drop(c);
        // 信箱按属主组织，HTTP 拿到的是 conv_id，所以要落一张映射
        self.set_owner_kind(&id, wxlike_message::OwnerType::Channel)?;
        // 频道的扇出名单从社区成员来（C3）——不落这一步，频道时间线只有作者
        // 自己看得见未读，别人永远收不到。
        self.sync_channel_members(&id)?;
        Ok(id)
    }

    pub(crate) fn list_channels(&self, community: &str, user: &str) -> Result<Vec<ChannelRow>> {
        self.require_member(community, user)?;
        let c = self.db().acquire();
        repo_list_channels(&c, community)
    }

    /// 频道发消息：走读扩散信箱（不变式 1/3），按消息类型与频道形态双重闸门。
    /// 返回 `(信箱 seq, msg_id)`——撤回要 msg_id，只回 seq 等于让调用方猜。
    ///
    /// ADR-28 样板 ①「消息写」：这个方法**刻意不是 `async fn`**——它里面
    /// `store.append(..)` 是一条同步事务（seq 分配 + mailbox 行 + 投影一次提交），
    /// 挂在 await 上下文里就把 tokio worker 占满。签名改回同步之后，handler 用
    /// `crate::db::offload` 整段搬到阻塞线程池，事务边界一动不动。
    pub(crate) fn send_channel_message(
        &self,
        channel: &str,
        actor: &str,
        type_id: &str,
        text: &str,
    ) -> Result<(u64, String)> {
        let channel = validate::id(channel)?;
        let actor = validate::id(actor)?;
        self.require_send_allowed(channel, actor, type_id)?;
        if text.is_empty() || text.chars().count() > 5_000 {
            return Err(PlatformError::BadInput("text required"));
        }
        let store = self
            .message_store
            .as_ref()
            .ok_or_else(|| PlatformError::Mail("message store unavailable".into()))?;
        let msg_id = crate::auth::random_hex(16);
        match store.append(
            (wxlike_message::OwnerType::Channel, channel),
            actor,
            type_id,
            &msg_id,
            text,
        ) {
            // 随机 msg_id 撞车近乎不可能，但撞上了必须说清楚，不能假装发成功
            Ok(Some(seq)) => Ok((seq, msg_id)),
            Ok(None) => Err(PlatformError::Mail("message id collision".into())),
            Err(e) => Err(PlatformError::from(e)),
        }
    }

    /// 撤回频道消息（C2 验收：moderator 能撤他人消息）。
    ///
    /// 本人的走信箱原有 `withdraw`（那里头就一条硬规矩：非作者一律拒绝）；
    /// 撤别人的必须先过 `DeleteAnyMessage`，再走 `withdraw_as`——**权限判断在
    /// 平台层，信箱只多一个"actor 不必是作者"的入口**，且变更事件里记的是
    /// 管理员本人，谁撤的可查（不变式 7）。
    pub(crate) fn recall_channel_message(
        &self,
        channel: &str,
        actor: &str,
        msg_id: &str,
    ) -> Result<()> {
        let channel = validate::id(channel)?;
        let actor = validate::id(actor)?;
        let msg_id = validate::id(msg_id)?;
        let store = self
            .message_store
            .as_ref()
            .ok_or_else(|| PlatformError::Mail("message store unavailable".into()))?;
        let owner = (wxlike_message::OwnerType::Channel, channel);
        let sender = store
            .sender_of(owner, msg_id)?
            .ok_or(PlatformError::NotFound)?;
        if sender == actor {
            store.withdraw(owner, msg_id, actor)?;
        } else {
            self.require_in_channel(channel, actor, crate::domain::perms::Perm::DeleteAnyMessage)?;
            store.withdraw_as(owner, msg_id, actor)?;
        }
        self.audit(actor, "channel.recall", channel, msg_id);
        Ok(())
    }

    /// 频道角色名单：所有社区成员都在列，`role` 是**有效**角色（行覆盖 or 继承）。
    pub(crate) fn channel_roles(&self, channel: &str, actor: &str) -> Result<Vec<ChannelRoleRow>> {
        let channel = validate::id(channel)?;
        self.effective_channel_role(channel, actor)?
            .ok_or(PlatformError::Forbidden)?;
        let community = self
            .channel_community(channel)?
            .ok_or(PlatformError::NotFound)?;
        let c = self.db().acquire();
        let rows = repo_channel_roles_raw(&c, channel, &community)?;
        Ok(rows
            .into_iter()
            .map(|(user_id, community_role, explicit, granted_by)| {
                let role = explicit
                    .as_deref()
                    .and_then(ChannelRole::parse)
                    .unwrap_or_else(|| ChannelRole::from_community(community_role));
                ChannelRoleRow {
                    user_id,
                    role: role.as_str().to_string(),
                    inherited: explicit.is_none(),
                    granted_by: granted_by.unwrap_or_default(),
                }
            })
            .collect())
    }

    /// 覆盖某人的频道角色。`owner` 不在可授予之列——频道 owner 就是社区群主，
    /// 转让是另一套流程（与 `Platform::set_member_role` 同一道口子）。
    pub(crate) fn set_channel_role(
        &self,
        channel: &str,
        actor: &str,
        target: &str,
        role: &str,
    ) -> Result<ChannelRole> {
        let channel = validate::id(channel)?;
        let target = validate::id(target)?;
        let parsed = ChannelRole::parse(role).ok_or(PlatformError::BadInput(
            "role must be moderator|member|guest",
        ))?;
        if parsed == ChannelRole::Owner {
            return Err(PlatformError::BadInput(
                "channel owner comes from the community owner; transfer it instead of granting",
            ));
        }
        self.require_grantor(channel, actor)?;
        let community = self
            .channel_community(channel)?
            .ok_or(PlatformError::NotFound)?;
        let current = self.require_member(&community, target)?;
        if current == ROLE_OWNER {
            return Err(PlatformError::Forbidden);
        }
        let c = self.db().acquire();
        repo_upsert_channel_role(
            &c,
            channel,
            target,
            parsed.as_str(),
            actor,
            wxlike_core::types::now_ms() as i64,
        )?;
        drop(c);
        self.audit(actor, "channel.set_role", target, role);
        Ok(parsed)
    }

    /// 撤掉覆盖行 = 回到继承（社区角色说了算），不是"把人踢出频道"。
    pub(crate) fn reset_channel_role(
        &self,
        channel: &str,
        actor: &str,
        target: &str,
    ) -> Result<()> {
        let channel = validate::id(channel)?;
        let target = validate::id(target)?;
        self.require_grantor(channel, actor)?;
        let c = self.db().acquire();
        repo_delete_channel_role(&c, channel, target)?;
        drop(c);
        self.audit(actor, "channel.reset_role", target, "");
        Ok(())
    }

    fn require_grantor(&self, channel: &str, actor: &str) -> Result<ChannelRole> {
        let actor = validate::id(actor)?;
        self.require_in_channel(channel, actor, crate::domain::perms::Perm::ManageRoles)
    }

    pub(crate) fn fetch_channel_messages(
        &self,
        channel: &str,
        user: &str,
        after_seq: u64,
        limit: usize,
    ) -> Result<(Vec<wxlike_message::MailMessage>, Option<u64>)> {
        let channel = validate::id(channel)?;
        let Some(community) = self.channel_community(channel)? else {
            return Err(PlatformError::NotFound);
        };
        self.require_member(&community, user)?;
        let store = self.message_store.as_ref().ok_or_else(|| {
            PlatformError::Sqlite(rusqlite::Error::InvalidColumnType(
                0,
                "mailbox".into(),
                rusqlite::types::Type::Null,
            ))
        })?;
        store
            .fetch(
                (wxlike_message::OwnerType::Channel, channel),
                after_seq,
                limit,
            )
            .map_err(|e| e.into())
    }
    /// 频道信箱的成员快照（C3：扇出的第一层）。全量重置，理由同
    /// `groups::sync_mailbox_members`——漏一次增量会让某人永远收不到消息。
    /// 没有信箱时静默跳过（纯控制面测试/演示没有投递）。
    pub(crate) fn sync_channel_members(&self, channel: &str) -> Result<()> {
        let Some(community) = self.channel_community(channel)? else {
            return Err(PlatformError::NotFound);
        };
        let Some(store) = self.message_store.as_ref() else {
            return Ok(());
        };
        let ids = self.community_member_ids(&community)?;
        store.reset_member_snapshot((wxlike_message::OwnerType::Channel, channel), &ids)?;
        Ok(())
    }

    /// 社区成员变了 → 该社区下**每个**频道的快照都要重写。
    ///
    /// 成本是 频道数 × 成员数 行插入；社区内频道数受"管理员手工建频道"约束，
    /// 成员变更是低频操作，所以宁可整表重写也不要漏。真到了万人社区 × 几十个
    /// 频道，这里要换成增量成员日志（`append_member_change` 已经有位置）。
    pub(crate) fn sync_community_channels(&self, community: &str) -> Result<()> {
        let channels = {
            let c = self.db().acquire();
            repo_channel_ids(&c, community)?
        };
        for channel in channels {
            self.sync_channel_members(&channel)?;
        }
        Ok(())
    }

    fn community_member_ids(&self, community: &str) -> Result<Vec<String>> {
        let c = self.db().acquire();
        repo_community_member_ids(&c, community)
    }
}
