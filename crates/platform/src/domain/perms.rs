//! 权限矩阵（**参照 Rocket.Chat 的 roles × permissions 模型**）。
//!
//! Rocket.Chat 把权限做成"角色持有一组 permission 字符串"，端点只问
//! `can(user, 'manage-channel')`，不关心角色叫什么。我们沿用这个分层：
//!
//! * `Perm` —— 权限点，字符串名与 Rocket.Chat 对齐（便于对照与将来做管理后台）；
//! * `role_perms(role)` —— 角色 → 权限集，纯函数，好测；
//! * `Platform::can/require_perm` —— 端点侧唯一入口。
//!
//! 与既有 `require_manager` 的关系：`require_manager` 是"是不是管理员"的粗判，
//! 这里替换成按权限点判。老的粗判仍保留给 live 等未迁移模块，但新代码一律用
//! 权限点——**判角色会让"加一个权限"变成改所有端点**。
//!
//! 角色是社区内的数字（`ROLE_MEMBER=0`、`ROLE_OWNER=1`、`ROLE_ADMIN=2`，
//! 注意 owner 比 admin 小，别用大小比较判强弱）。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::domain::repo::perms`]。

use crate::domain::communities::{ROLE_ADMIN, ROLE_MEMBER, ROLE_OWNER};
use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;
use serde::Serialize;

use super::repo::perms::{
    delete_channel_roles_for_member, delete_channel_row, delete_thread_subs_for_member,
    remove_member, rename_channel, set_channel_kind, set_member_role_row,
};

/// 权限点。字符串名与 Rocket.Chat 的 permission 命名保持一致或可直接对照。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Perm {
    /// 在普通频道发消息
    PostMessage,
    /// 在公告频道发消息（Rocket.Chat: `post-readonly` 的反面）
    PostInAnnounce,
    /// 发带附件的消息（图/文件/语音/视频/贴纸）——Zone C · C2 的消息类型闸门
    PostMedia,
    /// 在频道里开新话题
    CreateThread,
    /// 新建频道
    CreateChannel,
    /// 改名/改类型/删频道
    ManageChannel,
    /// 加人/踢人
    ManageMembers,
    /// 授予或撤销管理员
    ManageRoles,
    /// 撤回他人消息
    DeleteAnyMessage,
    /// 置顶消息
    PinMessage,
    /// 通话录制
    RecordCall,
}

impl Perm {
    pub fn as_str(self) -> &'static str {
        match self {
            Perm::PostMessage => "post-message",
            Perm::PostInAnnounce => "post-announce",
            Perm::PostMedia => "post-media",
            Perm::CreateThread => "create-thread",
            Perm::CreateChannel => "create-channel",
            Perm::ManageChannel => "manage-channel",
            Perm::ManageMembers => "manage-members",
            Perm::ManageRoles => "manage-roles",
            Perm::DeleteAnyMessage => "delete-any-message",
            Perm::PinMessage => "pin-message",
            Perm::RecordCall => "record-call",
        }
    }

    fn parse(s: &str) -> Option<Perm> {
        Some(match s {
            "post-message" => Perm::PostMessage,
            "post-announce" => Perm::PostInAnnounce,
            "post-media" => Perm::PostMedia,
            "create-thread" => Perm::CreateThread,
            "create-channel" => Perm::CreateChannel,
            "manage-channel" => Perm::ManageChannel,
            "manage-members" => Perm::ManageMembers,
            "manage-roles" => Perm::ManageRoles,
            "delete-any-message" => Perm::DeleteAnyMessage,
            "pin-message" => Perm::PinMessage,
            "record-call" => Perm::RecordCall,
            _ => return None,
        })
    }
}

/// 成员的权限集。
///
/// * 群主：全部；
/// * 管理员：除"授予管理员"外全部——**提权必须群主亲自做**，否则一个被
///   盗号的管理员可以自我复制；
/// * 成员：只能发消息；公告频道连发消息都不行。
pub fn role_perms(role: i64) -> &'static [Perm] {
    const MEMBER: &[Perm] = &[Perm::PostMessage];
    const ADMIN: &[Perm] = &[
        Perm::PostMessage,
        Perm::PostInAnnounce,
        Perm::CreateChannel,
        Perm::ManageChannel,
        Perm::ManageMembers,
        Perm::DeleteAnyMessage,
        Perm::PinMessage,
        Perm::RecordCall,
    ];
    const OWNER: &[Perm] = &[
        Perm::PostMessage,
        Perm::PostInAnnounce,
        Perm::CreateChannel,
        Perm::ManageChannel,
        Perm::ManageMembers,
        Perm::ManageRoles,
        Perm::DeleteAnyMessage,
        Perm::PinMessage,
        Perm::RecordCall,
    ];
    match role {
        ROLE_OWNER => OWNER,
        ROLE_ADMIN => ADMIN,
        ROLE_MEMBER => MEMBER,
        _ => MEMBER,
    }
}

impl Platform {
    /// 我在这个社区的有效权限（未加入返回空集，而不是报错——UI 要能显示灰按钮）。
    pub(crate) async fn effective_perms(
        &self,
        community: &str,
        user: &str,
    ) -> Result<Vec<&'static str>> {
        let Ok(role) = self.require_member(community, user).await else {
            return Ok(Vec::new());
        };
        Ok(role_perms(role).iter().map(|p| p.as_str()).collect())
    }

    /// 我是否持有某个权限点。
    pub async fn can(&self, community: &str, user: &str, perm: Perm) -> Result<bool> {
        match self.require_member(community, user).await {
            Ok(role) => Ok(role_perms(role).contains(&perm)),
            Err(PlatformError::Forbidden) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub(crate) async fn require_perm(
        &self,
        community: &str,
        user: &str,
        perm: Perm,
    ) -> Result<i64> {
        let role = self.require_member(community, user).await?;
        if role_perms(role).contains(&perm) {
            Ok(role)
        } else {
            Err(PlatformError::Forbidden)
        }
    }

    /// 频道级权限判定：先由频道找到社区，再按社区角色判。
    pub(crate) async fn require_channel_perm(
        &self,
        channel: &str,
        user: &str,
        perm: Perm,
    ) -> Result<String> {
        let community = self
            .channel_community(channel)
            .await?
            .ok_or(PlatformError::NotFound)?;
        self.require_perm(&community, user, perm).await?;
        Ok(community)
    }

    // ---- 管理动作（端点直接调这些） ----

    /// 改频道名/类型。`kind` 只接受 `CHANNEL_KINDS` 里的值。
    pub async fn update_channel(
        &self,
        channel: &str,
        actor: &str,
        name: Option<&str>,
        kind: Option<&str>,
    ) -> Result<()> {
        let channel = validate::id(channel)?.to_string();
        let community = self
            .require_channel_perm(&channel, actor, Perm::ManageChannel)
            .await?;
        let name = match name {
            Some(n) => Some(validate::name(n)?.to_string()),
            None => None,
        };
        if let Some(k) = kind {
            if !crate::domain::communities::CHANNEL_KINDS.contains(&k) {
                return Err(PlatformError::BadInput("kind"));
            }
        }
        {
            let c = self.db().acquire();
            if let Some(n) = name {
                rename_channel(&c, &channel, &n).await?;
            }
            if let Some(k) = kind {
                set_channel_kind(&c, &channel, k).await?;
            }
        }
        self.audit(actor, "channel.update", &channel, "").await;
        let _ = community;
        Ok(())
    }

    /// 删频道（频道消息随外键级联删除，见 schema）。
    ///
    /// 频道删除后信箱 `member_snapshot` 也重置为空，避免已删除频道继续保留
    /// 旧成员名单；同步入口与 HTTP async 入口共用 `delete_channel_without_snapshot`。
    pub async fn delete_channel(&self, channel: &str, actor: &str) -> Result<()> {
        if let Some(snapshot) = self.delete_channel_without_snapshot(channel, actor).await? {
            snapshot.apply().await?;
        }
        Ok(())
    }

    /// 删频道并收集信箱快照清理任务；同步调用方在阻塞池里拿到任务，async HTTP
    /// 路径回到 async 上下文后直接 `.await` [`PendingMemberSnapshot::apply`]。
    pub(crate) async fn delete_channel_without_snapshot(
        &self,
        channel: &str,
        actor: &str,
    ) -> Result<Option<super::read::PendingMemberSnapshot>> {
        let channel = validate::id(channel)?.to_string();
        let community = self
            .require_channel_perm(&channel, actor, Perm::ManageChannel)
            .await?;
        {
            let c = self.db().acquire();
            delete_channel_row(&c, &channel).await?;
        }
        self.audit(actor, "channel.delete", &channel, "").await;
        let _ = community;
        let Some(store) = self.message_port().cloned() else {
            return Ok(None);
        };
        Ok(Some(super::read::PendingMemberSnapshot::new(
            store,
            wxlike_message::OwnerType::Channel,
            &channel,
            Vec::new(),
        )))
    }

    /// 改成员角色：`admin` / `member`。只有群主能授予或撤销管理员。
    pub async fn set_member_role(
        &self,
        community: &str,
        actor: &str,
        target: &str,
        role: &str,
    ) -> Result<()> {
        let community = validate::id(community)?.to_string();
        let target = validate::id(target)?.to_string();
        let new_role = match role {
            "admin" => ROLE_ADMIN,
            "member" => ROLE_MEMBER,
            _ => return Err(PlatformError::BadInput("role")),
        };
        if new_role == ROLE_ADMIN {
            // 提权：必须群主本人，且不能把群主降级（要走转让流程，另行实现）
            self.require_perm(&community, actor, Perm::ManageRoles)
                .await?;
        } else {
            self.require_perm(&community, actor, Perm::ManageMembers)
                .await?;
        }
        let current = self.require_member(&community, &target).await?;
        if current == ROLE_OWNER {
            return Err(PlatformError::Forbidden);
        }
        if current == ROLE_ADMIN && new_role == ROLE_MEMBER {
            // 管理员之间互相降级同样要群主，否则会变成内斗
            self.require_perm(&community, actor, Perm::ManageRoles)
                .await?;
        }
        {
            let c = self.db().acquire();
            set_member_role_row(&c, &community, &target, new_role).await?;
        }
        self.audit(actor, "community.set_role", &target, role).await;
        Ok(())
    }

    /// 踢出社区：不能踢群主；管理员之间不能互踢（要群主）。
    pub async fn kick_member(&self, community: &str, actor: &str, target: &str) -> Result<()> {
        let (community, target) = self
            .kick_member_without_snapshot(community, actor, target)
            .await?;
        // 频道信箱成员快照在事务外重建（sync 另开连接/锁，不能在 tx 闭包内重入
        // 同一把 std Mutex），把被踢者从该社区每个频道的扇出名单里移除。
        self.sync_community_channels(&community).await?;
        self.audit(actor, "community.kick", &target, "").await;
        Ok(())
    }

    /// 踢出社区但暂不刷新频道快照/写审计：async HTTP 路径在阻塞池里调用，
    /// 回到 async 上下文后按原顺序 `await` 快照再写审计。
    /// 返回已校验的 `(community, target)` 供后续步骤使用。
    pub(crate) async fn kick_member_without_snapshot(
        &self,
        community: &str,
        actor: &str,
        target: &str,
    ) -> Result<(String, String)> {
        let community = validate::id(community)?.to_string();
        let target = validate::id(target)?.to_string();
        let actor_role = self
            .require_perm(&community, actor, Perm::ManageMembers)
            .await?;
        let target_role = self.require_member(&community, &target).await?;
        if target_role == ROLE_OWNER {
            return Err(PlatformError::Forbidden);
        }
        if target_role == ROLE_ADMIN && actor_role != ROLE_OWNER {
            return Err(PlatformError::Forbidden);
        }
        // 踢人必须在同一事务里清干净所有“残留授权”，否则被踢者凭残留的
        // channel_role 覆盖行仍能保有频道版主权限（#654 CRITICAL 1）：
        // 1) community_members 成员行；2) 该用户在本社区所有频道的频道角色覆盖；
        // 3) 该用户在本社区所有话题的订阅行。任一步失败整体回滚，不做半删除。
        let tx_community = community.clone();
        let tx_target = target.clone();
        self.db()
            .with_tx(move |c| async move {
                remove_member(&c, &tx_community, &tx_target).await?;
                delete_channel_roles_for_member(&c, &tx_community, &tx_target).await?;
                delete_thread_subs_for_member(&c, &tx_community, &tx_target).await?;
                Ok(())
            })
            .await?;
        Ok((community, target))
    }
}

#[derive(Serialize)]
pub(crate) struct PermsReply {
    pub(crate) community_id: String,
    pub(crate) perms: Vec<&'static str>,
}

/// 供其它模块把字符串权限点翻成枚举（管理后台/审计回放会用到）。
pub fn parse_perm(s: &str) -> Option<Perm> {
    Perm::parse(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `parse_perm` 是 `pub` 且经 handler 层原路径转发（`wxlike_platform::perms::parse_perm`），
    /// 此前一个测试都没有。权限点名是管理后台/审计回放的契约，名对不上会静默放行或拒绝，
    /// 所以每个变体都往返一遍。
    #[tokio::test]
    async fn parse_perm_round_trips_every_variant() {
        for p in [
            Perm::PostMessage,
            Perm::PostInAnnounce,
            Perm::PostMedia,
            Perm::CreateThread,
            Perm::CreateChannel,
            Perm::ManageChannel,
            Perm::ManageMembers,
            Perm::ManageRoles,
            Perm::DeleteAnyMessage,
            Perm::PinMessage,
            Perm::RecordCall,
        ] {
            assert_eq!(parse_perm(p.as_str()), Some(p), "{}", p.as_str());
        }
        assert_eq!(parse_perm("no-such-perm"), None);
    }
}
