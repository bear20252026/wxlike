//! 频道角色与频道消息：频道角色继承/权限闸门、建频道、发/撤消息、
//! 频道角色授予与信箱成员快照同步。

use super::*;

use crate::error::{PlatformError, Result};
use crate::storage::StorageConnection;
use crate::validate;
use crate::Platform;

use crate::domain::read::{mail_port, PendingMemberSnapshot};
use crate::domain::repo::communities::{
    channel_community as repo_channel_community, channel_ids as repo_channel_ids,
    channel_kind as repo_channel_kind, channel_role_raw as repo_channel_role,
    channel_roles_raw as repo_channel_roles_raw, community_member_ids as repo_community_member_ids,
    community_role as repo_community_role, delete_channel_role as repo_delete_channel_role,
    insert_channel as repo_insert_channel, list_channels as repo_list_channels,
    upsert_channel_role as repo_upsert_channel_role,
};

fn valid_kind(kind: &str) -> bool {
    CHANNEL_KINDS.contains(&kind)
}

impl Platform {
    // ---- 频道角色（C2）----

    /// 有效频道角色：**先验社区成员身份**，再看频道专属覆盖行，最后继承社区角色。
    ///
    /// 被踢出社区的用户可能仍残留 `channel_role` 覆盖行（踢人只删
    /// `community_members`，不级联删频道角色）；若先查覆盖行就会让他继续保有
    /// 频道版主权限（#654 CRITICAL 1）。因此成员资格是一切频道角色的前提：
    /// 非成员一律 `None`（`can_in_channel` 落 false、`require_in_channel` 落 403），
    /// 覆盖行与角色继承都不能越过这道闸。
    pub(crate) async fn effective_channel_role(
        &self,
        channel: &str,
        user: &str,
    ) -> Result<Option<ChannelRole>> {
        let c = self.db().acquire();
        let Some(community) = repo_channel_community(&c, channel).await? else {
            return Err(PlatformError::NotFound);
        };
        // 成员资格先于角色覆盖：非成员（含被踢者）直接无角色，残留覆盖行不豁免。
        let Some(community_role) = repo_community_role(&c, &community, user).await? else {
            return Ok(None);
        };
        if let Some(stored) = repo_channel_role(&c, channel, user).await? {
            if let Some(role) = ChannelRole::parse(&stored) {
                return Ok(Some(role));
            }
        }
        Ok(Some(ChannelRole::from_community(community_role)))
    }

    /// 频道内的权限点判定（与 `Platform::can` 同形状：没权限返回 false，
    /// 不返回错误——UI 要能把按钮显示成灰的）。频道不存在才报错。
    pub(crate) async fn can_in_channel(
        &self,
        channel: &str,
        user: &str,
        perm: crate::domain::perms::Perm,
    ) -> Result<bool> {
        Ok(match self.effective_channel_role(channel, user).await? {
            Some(role) => channel_role_perms(role).contains(&perm),
            None => false,
        })
    }

    /// 频道内的硬闸门：非成员与缺权限点都是 403。
    pub(super) async fn require_in_channel(
        &self,
        channel: &str,
        user: &str,
        perm: crate::domain::perms::Perm,
    ) -> Result<ChannelRole> {
        let c = self.db().acquire();
        require_channel_perm_on_port(&c, channel, user, perm).await
    }

    /// ADR-28：async 域方法里的频道权限闸门走 blocking pool（端口版），
    /// 不在 tokio worker 上同步 acquire / 查库；闭包只拿端口，不跨 await 持守卫。
    pub(super) async fn require_in_channel_offloaded(
        &self,
        channel: &str,
        user: &str,
        perm: crate::domain::perms::Perm,
    ) -> Result<()> {
        let channel = channel.to_owned();
        let user = user.to_owned();
        self.db()
            .offload_port(move |port| async move {
                require_channel_perm_on_port(&port, &channel, &user, perm)
                    .await
                    .map(|_| ())
            })
            .await
    }
    // ---- 频道 ----

    pub(crate) async fn create_channel(
        &self,
        community: &str,
        actor: &str,
        name: &str,
        kind: &str,
    ) -> Result<String> {
        let id = self
            .create_channel_without_snapshot(community, actor, name, kind)
            .await?;
        // 频道的扇出名单从社区成员来（C3）——不落这一步，频道时间线只有作者
        // 自己看得见未读，别人永远收不到。
        self.sync_channel_members(&id).await?;
        Ok(id)
    }

    /// 建频道但暂不写信箱快照：供 async HTTP 路径在 offload 里建行/映射，
    /// 回到 async 上下文后直接 `.await` [`PendingMemberSnapshot::apply`]。
    /// 同步 API 仍由 [`Self::create_channel`] 包一层（保留既有同步语义/测试）。
    pub(crate) async fn create_channel_without_snapshot(
        &self,
        community: &str,
        actor: &str,
        name: &str,
        kind: &str,
    ) -> Result<String> {
        let community = validate::id(community)?;
        self.require_manager(community, actor).await?;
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
        )
        .await?;
        drop(c);
        // 信箱按属主组织，HTTP 拿到的是 conv_id，所以要落一张映射
        self.set_owner_kind(&id, wxlike_message::OwnerType::Channel)
            .await?;
        Ok(id)
    }

    pub(crate) async fn list_channels(
        &self,
        community: &str,
        user: &str,
    ) -> Result<Vec<ChannelRow>> {
        self.require_member(community, user).await?;
        let c = self.db().acquire();
        repo_list_channels(&c, community).await
    }

    /// 频道发消息：走读扩散信箱端口（不变式 1/3），按消息类型与频道形态双重闸门。
    /// 返回 `(信箱 seq, msg_id)`——撤回要 msg_id，只回 seq 等于让调用方猜。
    ///
    /// W1c 方向 2：信箱写走 [`wxlike_message::MessageStorePort::append`]（async）；
    /// SQLite 端口适配器内部已把同步事务放进阻塞线程池，handler 直接 `.await`，
    /// 不再需要 `crate::db::offload` 整段搬运。
    pub(crate) async fn send_channel_message(
        &self,
        channel: &str,
        actor: &str,
        type_id: &str,
        text: &str,
    ) -> Result<(u64, String)> {
        let channel = validate::id(channel)?;
        let actor = validate::id(actor)?;
        // ADR-28：发消息前三道闸（类型白名单 / 类型权限 / 频道形态）都是同步
        // 读库与纯判定，整体进 blocking pool，不在 tokio worker 上直接 lock。
        let channel_owned = channel.to_owned();
        let actor_owned = actor.to_owned();
        let type_owned = type_id.to_owned();
        self.db()
            .offload_port(move |port| async move {
                send_allowed_on_port(&port, &channel_owned, &actor_owned, &type_owned).await
            })
            .await?;
        if text.is_empty() || text.chars().count() > 5_000 {
            return Err(PlatformError::BadInput("text required"));
        }
        let store = self
            .message_port()
            .ok_or_else(|| PlatformError::Mail("message store unavailable".into()))?;
        let msg_id = crate::auth::random_hex(16);
        match store
            .append(
                (wxlike_message::OwnerType::Channel, channel),
                actor,
                type_id,
                &msg_id,
                text,
            )
            .await
        {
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
    pub(crate) async fn recall_channel_message(
        &self,
        channel: &str,
        actor: &str,
        msg_id: &str,
    ) -> Result<()> {
        let channel = validate::id(channel)?;
        let actor = validate::id(actor)?;
        let msg_id = validate::id(msg_id)?;
        let store = self
            .message_port()
            .ok_or(PlatformError::Mail("message store unavailable".into()))?;
        let owner = (wxlike_message::OwnerType::Channel, channel);
        let sender =
            mail_port(store.sender_of(owner, msg_id).await)?.ok_or(PlatformError::NotFound)?;
        if sender == actor {
            mail_port(store.withdraw(owner, msg_id, actor).await)?;
        } else {
            self.require_in_channel(channel, actor, crate::domain::perms::Perm::DeleteAnyMessage)
                .await?;
            mail_port(store.withdraw_as(owner, msg_id, actor).await)?;
        }
        self.audit(actor, "channel.recall", channel, msg_id).await;
        Ok(())
    }

    /// 频道角色名单：所有社区成员都在列，`role` 是**有效**角色（行覆盖 or 继承）。
    pub(crate) async fn channel_roles(
        &self,
        channel: &str,
        actor: &str,
    ) -> Result<Vec<ChannelRoleRow>> {
        let channel = validate::id(channel)?;
        self.effective_channel_role(channel, actor)
            .await?
            .ok_or(PlatformError::Forbidden)?;
        let community = self
            .channel_community(channel)
            .await?
            .ok_or(PlatformError::NotFound)?;
        let c = self.db().acquire();
        let rows = repo_channel_roles_raw(&c, channel, &community).await?;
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
    pub(crate) async fn set_channel_role(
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
        self.require_grantor(channel, actor).await?;
        let community = self
            .channel_community(channel)
            .await?
            .ok_or(PlatformError::NotFound)?;
        let current = self.require_member(&community, target).await?;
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
        )
        .await?;
        drop(c);
        self.audit(actor, "channel.set_role", target, role).await;
        Ok(parsed)
    }

    /// 撤掉覆盖行 = 回到继承（社区角色说了算），不是"把人踢出频道"。
    pub(crate) async fn reset_channel_role(
        &self,
        channel: &str,
        actor: &str,
        target: &str,
    ) -> Result<()> {
        let channel = validate::id(channel)?;
        let target = validate::id(target)?;
        self.require_grantor(channel, actor).await?;
        let c = self.db().acquire();
        repo_delete_channel_role(&c, channel, target).await?;
        drop(c);
        self.audit(actor, "channel.reset_role", target, "").await;
        Ok(())
    }

    async fn require_grantor(&self, channel: &str, actor: &str) -> Result<ChannelRole> {
        let actor = validate::id(actor)?;
        self.require_in_channel(channel, actor, crate::domain::perms::Perm::ManageRoles)
            .await
    }

    pub(crate) async fn fetch_channel_messages(
        &self,
        channel: &str,
        user: &str,
        after_seq: u64,
        limit: usize,
    ) -> Result<(Vec<wxlike_message::MailMessage>, Option<u64>)> {
        let channel = validate::id(channel)?;
        // ADR-28：频道存在性 + 社区成员闸门是同步读库，整体进 blocking pool；
        // 顺序保持"先频道 NotFound，再成员 Forbidden"。
        let channel_owned = channel.to_owned();
        let user_owned = user.to_owned();
        self.db()
            .offload_port(move |port| async move {
                let community = repo_channel_community(&port, &channel_owned)
                    .await?
                    .ok_or(PlatformError::NotFound)?;
                repo_community_role(&port, &community, &user_owned)
                    .await?
                    .ok_or(PlatformError::Forbidden)?;
                Ok(())
            })
            .await?;
        let store = self
            .message_port()
            .ok_or_else(|| PlatformError::Mail("message store unavailable".into()))?;
        store
            .fetch(
                (wxlike_message::OwnerType::Channel, channel),
                after_seq,
                limit,
            )
            .await
            .map_err(PlatformError::from)
    }
    /// 频道信箱的成员快照（C3：扇出的第一层）。全量重置，理由同
    /// `groups::sync_mailbox_members`——漏一次增量会让某人永远收不到消息。
    /// 没有信箱时静默跳过（纯控制面测试/演示没有投递）。
    pub(crate) async fn sync_channel_members(&self, channel: &str) -> Result<()> {
        let Some(community) = self.channel_community(channel).await? else {
            return Err(PlatformError::NotFound);
        };
        let Some(store) = self.message_port().cloned() else {
            return Ok(());
        };
        let ids = self.community_member_ids(&community).await?;
        let owner = (wxlike_message::OwnerType::Channel, channel);
        mail_port(store.reset_member_snapshot(owner, &ids).await)
    }

    /// 收集频道的信箱成员快照任务（同步 DB 读，调用方在阻塞池里调用）；
    /// HTTP async 路径拿到后直接 `.await` [`PendingMemberSnapshot::apply`]。
    /// 频道不存在返回 `NotFound`；没有信箱端口时返回 `Ok(None)`（与
    /// [`Self::sync_channel_members`] 的静默跳过一致）。
    pub(crate) async fn channel_snapshot_job(
        &self,
        channel: &str,
    ) -> Result<Option<PendingMemberSnapshot>> {
        let Some(community) = self.channel_community(channel).await? else {
            return Err(PlatformError::NotFound);
        };
        let Some(store) = self.message_port().cloned() else {
            return Ok(None);
        };
        let ids = self.community_member_ids(&community).await?;
        Ok(Some(PendingMemberSnapshot::new(
            store,
            wxlike_message::OwnerType::Channel,
            channel,
            ids,
        )))
    }

    /// 社区成员变更后的频道快照任务列表（同步 DB 读，阻塞池内调用）。
    /// 没有信箱端口或社区下没有频道时返回空列表；不吞 DB 错误。
    pub(crate) async fn community_snapshot_jobs(
        &self,
        community: &str,
    ) -> Result<Vec<PendingMemberSnapshot>> {
        let Some(store) = self.message_port().cloned() else {
            return Ok(Vec::new());
        };
        let c = self.db().acquire();
        let channels = repo_channel_ids(&c, community).await?;
        let ids = repo_community_member_ids(&c, community).await?;
        drop(c);
        Ok(channels
            .into_iter()
            .map(|channel| {
                PendingMemberSnapshot::new(
                    store.clone(),
                    wxlike_message::OwnerType::Channel,
                    &channel,
                    ids.clone(),
                )
            })
            .collect())
    }

    /// 社区成员变了 → 该社区下**每个**频道的快照都要重写。
    ///
    /// 成本是 频道数 × 成员数 行插入；社区内频道数受"管理员手工建频道"约束，
    /// 成员变更是低频操作，所以宁可整表重写也不要漏。真到了万人社区 × 几十个
    /// 频道，这里要换成增量成员日志（`append_member_change` 已经有位置）。
    pub(crate) async fn sync_community_channels(&self, community: &str) -> Result<()> {
        let channels = {
            let c = self.db().acquire();
            repo_channel_ids(&c, community).await?
        };
        for channel in channels {
            self.sync_channel_members(&channel).await?;
        }
        Ok(())
    }

    async fn community_member_ids(&self, community: &str) -> Result<Vec<String>> {
        let c = self.db().acquire();
        repo_community_member_ids(&c, community).await
    }
}

/// 端口版 `Platform::effective_channel_role`：专属行优先，否则继承社区角色；
/// 频道不存在返回 `NotFound`（与同步版一致）。
async fn effective_channel_role_on_port(
    port: &StorageConnection,
    channel: &str,
    user: &str,
) -> Result<Option<ChannelRole>> {
    let Some(community) = repo_channel_community(port, channel).await? else {
        return Err(PlatformError::NotFound);
    };
    // #654 CRITICAL 1：成员资格先于频道覆盖行；非成员（含被踢者）直接无角色。
    let Some(community_role) = repo_community_role(port, &community, user).await? else {
        return Ok(None);
    };
    if let Some(role_str) = repo_channel_role(port, channel, user).await? {
        if let Some(role) = ChannelRole::parse(&role_str) {
            return Ok(Some(role));
        }
    }
    Ok(Some(ChannelRole::from_community(community_role)))
}

/// 端口版 `Platform::require_in_channel`：非成员 / 缺权限点均为 403。
async fn require_channel_perm_on_port(
    port: &StorageConnection,
    channel: &str,
    user: &str,
    perm: crate::domain::perms::Perm,
) -> Result<ChannelRole> {
    let role = effective_channel_role_on_port(port, channel, user)
        .await?
        .ok_or(PlatformError::Forbidden)?;
    if channel_role_perms(role).contains(&perm) {
        Ok(role)
    } else {
        Err(PlatformError::Forbidden)
    }
}

/// 发消息闸门的同步 DB / 纯判定部分（ADR-28：在 blocking pool 的端口上执行）。
/// 顺序与旧 `Platform::require_send_allowed` 一致：客户端可发类型 → 类型权限点
/// → 频道形态（announce 额外要求 `PostInAnnounce`）。
async fn send_allowed_on_port(
    port: &StorageConnection,
    channel: &str,
    user: &str,
    type_id: &str,
) -> Result<()> {
    if !CLIENT_SENDABLE.contains(&type_id) {
        return Err(PlatformError::BadInput(
            "kind must be text|image|msg.file|msg.sticker|msg.voice|msg.video",
        ));
    }
    let by_type = perm_for_type(type_id).ok_or(PlatformError::BadInput(
        "message type not allowed in a channel",
    ))?;
    require_channel_perm_on_port(port, channel, user, by_type).await?;
    if repo_channel_kind(port, channel).await?.as_deref() == Some("announce") {
        require_channel_perm_on_port(
            port,
            channel,
            user,
            crate::domain::perms::Perm::PostInAnnounce,
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use crate::domain::perms::Perm;
    use crate::Platform;

    /// #654 CRITICAL 1：被踢者残留的 `channel_role` 覆盖行不得继续授权；
    /// 重新加入后社区角色恒为 member，不得恢复旧频道 moderator。
    #[tokio::test]
    async fn kicked_member_loses_stale_channel_role_and_rejoin_does_not_restore_moderator() {
        let p = Platform::in_memory().unwrap();
        let owner = p.register("owner", "pw").await.unwrap();
        let bob = p.register("bob", "pw").await.unwrap();
        let community = p.create_community(&owner, "社群", 10).await.unwrap();
        p.join_community(&community, &bob).await.unwrap();
        let channel = p
            .create_channel(&community, &owner, "综合", "text")
            .await
            .unwrap();

        // owner 把 bob 提为频道 moderator（显式覆盖行），先确认提权生效。
        let granted = p
            .set_channel_role(&channel, &owner, &bob, "moderator")
            .await
            .unwrap();
        assert_eq!(granted, ChannelRole::Moderator);
        assert_eq!(
            p.effective_channel_role(&channel, &bob).await.unwrap(),
            Some(ChannelRole::Moderator)
        );
        assert!(p
            .can_in_channel(&channel, &bob, Perm::DeleteAnyMessage)
            .await
            .unwrap());

        // owner 踢掉 bob：成员资格先于覆盖行，残留 channel_role 不再有效。
        p.kick_member(&community, &owner, &bob).await.unwrap();
        assert_eq!(
            p.effective_channel_role(&channel, &bob).await.unwrap(),
            None,
            "被踢者即使残留 channel_role 行也不得有有效角色"
        );
        assert!(!p
            .can_in_channel(&channel, &bob, Perm::PostMessage)
            .await
            .unwrap());
        assert!(p
            .require_in_channel(&channel, &bob, Perm::PostMessage)
            .await
            .is_err());
        // async 生产路径走 blocking port 版判定，同样不得被残留覆盖行绕过。
        assert!(p
            .send_channel_message(&channel, &bob, "text", "越权消息")
            .await
            .is_err());

        // 频道角色名单（LEFT JOIN 社区成员）里不再有 bob。
        let roster = p.channel_roles(&channel, &owner).await.unwrap();
        assert!(
            !roster.iter().any(|r| r.user_id == bob),
            "kick 必须清掉频道角色覆盖行"
        );

        // bob 重新加入：社区角色恒为 member，不得恢复成旧频道 moderator。
        assert_eq!(p.join_community(&community, &bob).await.unwrap(), "joined");
        assert_eq!(
            p.effective_channel_role(&channel, &bob).await.unwrap(),
            Some(ChannelRole::Member),
            "重进不得恢复旧频道 moderator"
        );
        assert!(!p
            .can_in_channel(&channel, &bob, Perm::DeleteAnyMessage)
            .await
            .unwrap());
    }
}
