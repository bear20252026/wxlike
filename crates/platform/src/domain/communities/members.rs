//! 社区成员/角色与社区本体：成员资格、社区角色判定、建社区/入社区/成员列表。

use super::*;

use crate::error::{PlatformError, Result};
use crate::validate;
use crate::Platform;

use crate::domain::repo::communities::{
    channel_community as repo_channel_community,
    channel_kind as repo_channel_kind,
    community_members as repo_community_members,
    community_role as repo_community_role,
    create_community as repo_create_community,
    insert_community_member as repo_insert_community_member,
    join_limits as repo_join_limits,
    my_communities as repo_my_communities,
};

impl Platform {
    // ---- 成员/角色（TangSeng 形状） ----

    pub(super) fn community_role(&self, community: &str, user: &str) -> Result<Option<i64>> {
        let c = self.db().acquire();
        repo_community_role(&c, community, user)
    }

    pub(crate) fn require_member(&self, community: &str, user: &str) -> Result<i64> {
        self.community_role(community, user)?
            .ok_or(PlatformError::Forbidden)
    }

    pub(crate) fn require_manager(&self, community: &str, user: &str) -> Result<()> {
        match self.require_member(community, user)? {
            r if r == ROLE_OWNER || r == ROLE_ADMIN => Ok(()),
            _ => Err(PlatformError::Forbidden),
        }
    }

    pub(crate) fn channel_community(&self, channel: &str) -> Result<Option<String>> {
        let c = self.db().acquire();
        repo_channel_community(&c, channel)
    }

    /// 频道发送裁决：announce 型仅管理员/群主（Mattermost 广播频道语义）；
    /// 其余三型成员可发。直播/语音的时间线在此为过渡承载，P5 媒体面接管。
    /// 频道类型（`text|announce|voice|live`）；不存在返回 `None`。
    pub(crate) fn channel_kind(&self, channel: &str) -> Result<Option<String>> {
        let c = self.db().acquire();
        repo_channel_kind(&c, channel)
    }

    pub(crate) fn channel_send_allowed(&self, channel: &str, user: &str) -> Result<bool> {
        let perm = if self.channel_kind(channel)?.as_deref() == Some("announce") {
            crate::domain::perms::Perm::PostInAnnounce
        } else {
            crate::domain::perms::Perm::PostMessage
        };
        self.can_in_channel(channel, user, perm)
    }
    // ---- 社区 ----

    pub(crate) fn create_community(
        &self,
        owner: &str,
        name: &str,
        member_limit: i64,
    ) -> Result<String> {
        let name = validate::name(name)?;
        let owner = validate::id(owner)?;
        let member_limit = member_limit.clamp(2, 100_000);
        let id = crate::auth::random_hex(8);
        let now = wxlike_core::types::now_ms() as i64;
        self.db()
            .with_tx(|c| repo_create_community(c, &id, name, owner, member_limit, now))?;
        Ok(id)
    }

    pub(crate) fn join_community(&self, community: &str, user: &str) -> Result<&'static str> {
        let community = validate::id(community)?;
        let user = validate::id(user)?;
        if self.community_role(community, user)?.is_some() {
            return Ok("already_member");
        }
        // 锁必须在 sync 之前放掉：sync 自己还要开一次锁，std Mutex 不可重入。
        {
            let c = self.db().acquire();
            let Some((limit, current)) = repo_join_limits(&c, community)? else {
                return Err(PlatformError::NotFound);
            };
            if current >= limit {
                return Err(PlatformError::BadInput("community member limit reached"));
            }
            repo_insert_community_member(
                &c,
                community,
                user,
                ROLE_MEMBER,
                wxlike_core::types::now_ms() as i64,
            )?;
        }
        self.sync_community_channels(community)?;
        Ok("joined")
    }

    pub(crate) fn my_communities(&self, user: &str) -> Result<Vec<(CommunityRow, i64)>> {
        let c = self.db().acquire();
        repo_my_communities(&c, user)
    }

    pub(crate) fn community_members(
        &self,
        community: &str,
        user: &str,
    ) -> Result<Vec<(String, i64)>> {
        self.require_member(community, user)?;
        let c = self.db().acquire();
        repo_community_members(&c, community)
    }
}
