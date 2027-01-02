//! 社区/频道、好友申请、关系判定、群成员与群禁言。

use crate::error::Result;
use crate::Platform;

/// Social 门面的社区/频道切片：建群、入群、频道角色与频道消息。
///
/// 十条方法里有九条只有验收用例在调，`send_channel_message` 是 message 面
/// 真正要走的投递路径；归一张门面，调用方不必认识 `Platform` 的其余面。
///
/// W1c 方向 2：`send_channel_message` / `create_thread` 随平台投影端口化改为
/// async（频道 append / 话题 head_seq 走 `MessageStorePort`）；其余八条仍同步。
#[async_trait::async_trait]
pub trait CommunityOps {
    async fn channel_send_allowed(&self, channel: &str, user: &str) -> Result<bool>;
    async fn effective_channel_role(
        &self,
        channel: &str,
        user: &str,
    ) -> Result<Option<crate::ChannelRole>>;
    async fn create_community(&self, owner: &str, name: &str, member_limit: i64) -> Result<String>;
    async fn join_community(&self, community: &str, user: &str) -> Result<&'static str>;
    async fn create_channel(
        &self,
        community: &str,
        actor: &str,
        name: &str,
        kind: &str,
    ) -> Result<String>;
    async fn send_channel_message(
        &self,
        channel: &str,
        actor: &str,
        type_id: &str,
        text: &str,
    ) -> Result<(u64, String)>;
    async fn channel_roles(&self, channel: &str, actor: &str)
        -> Result<Vec<crate::ChannelRoleRow>>;
    async fn set_channel_role(
        &self,
        channel: &str,
        actor: &str,
        target: &str,
        role: &str,
    ) -> Result<crate::ChannelRole>;
    async fn create_thread(
        &self,
        channel: &str,
        actor: &str,
        root_seq: i64,
        title: &str,
    ) -> Result<String>;
    async fn thread_fanout(&self, thread: &str) -> Result<Vec<String>>;
}

#[async_trait::async_trait]
impl CommunityOps for Platform {
    async fn channel_send_allowed(&self, channel: &str, user: &str) -> Result<bool> {
        Platform::channel_send_allowed(self, channel, user).await
    }

    async fn effective_channel_role(
        &self,
        channel: &str,
        user: &str,
    ) -> Result<Option<crate::ChannelRole>> {
        Platform::effective_channel_role(self, channel, user).await
    }

    async fn create_community(&self, owner: &str, name: &str, member_limit: i64) -> Result<String> {
        Platform::create_community(self, owner, name, member_limit).await
    }

    async fn join_community(&self, community: &str, user: &str) -> Result<&'static str> {
        Platform::join_community(self, community, user).await
    }

    async fn create_channel(
        &self,
        community: &str,
        actor: &str,
        name: &str,
        kind: &str,
    ) -> Result<String> {
        Platform::create_channel(self, community, actor, name, kind).await
    }

    async fn send_channel_message(
        &self,
        channel: &str,
        actor: &str,
        type_id: &str,
        text: &str,
    ) -> Result<(u64, String)> {
        Platform::send_channel_message(self, channel, actor, type_id, text).await
    }

    async fn channel_roles(
        &self,
        channel: &str,
        actor: &str,
    ) -> Result<Vec<crate::ChannelRoleRow>> {
        Platform::channel_roles(self, channel, actor).await
    }

    async fn set_channel_role(
        &self,
        channel: &str,
        actor: &str,
        target: &str,
        role: &str,
    ) -> Result<crate::ChannelRole> {
        Platform::set_channel_role(self, channel, actor, target, role).await
    }

    async fn create_thread(
        &self,
        channel: &str,
        actor: &str,
        root_seq: i64,
        title: &str,
    ) -> Result<String> {
        Platform::create_thread(self, channel, actor, root_seq, title).await
    }

    async fn thread_fanout(&self, thread: &str) -> Result<Vec<String>> {
        Platform::thread_fanout(self, thread).await
    }
}

// #682 PR2.4：旧平台收藏门面 `Favorites`（依赖已删除的 domain::favorites 旧表/旧路由）
// 已移除。收藏域的新实现位于 `wxlike_content::favorites`（action 面 `/api/v1/favorites/*`，
// PG 仓储 `PgFavoritesStore`），不再经 `wxlike_platform` 门面。
//
// #684 3B-2f：好友申请（FriendRequests）、好友/关系读写（SocialRelations）、
// 群成员（GroupMembership）、关系判定（SocialGraph）、群禁言（GroupModeration）
// 五个关系门面 trait 随关系域整体迁入 server `relations_mount::facade`，由
// `RelationsService` 实现；platform 仅保留社区/频道切片 [`CommunityOps`]。
