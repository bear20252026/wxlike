//! 社区/频道、收藏、好友申请、关系判定、群成员与群禁言。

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
    fn channel_send_allowed(&self, channel: &str, user: &str) -> Result<bool>;
    fn effective_channel_role(
        &self,
        channel: &str,
        user: &str,
    ) -> Result<Option<crate::ChannelRole>>;
    fn create_community(&self, owner: &str, name: &str, member_limit: i64) -> Result<String>;
    fn join_community(&self, community: &str, user: &str) -> Result<&'static str>;
    fn create_channel(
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
    fn channel_roles(&self, channel: &str, actor: &str) -> Result<Vec<crate::ChannelRoleRow>>;
    fn set_channel_role(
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
    fn thread_fanout(&self, thread: &str) -> Result<Vec<String>>;
}

#[async_trait::async_trait]
impl CommunityOps for Platform {
    fn channel_send_allowed(&self, channel: &str, user: &str) -> Result<bool> {
        Platform::channel_send_allowed(self, channel, user)
    }

    fn effective_channel_role(
        &self,
        channel: &str,
        user: &str,
    ) -> Result<Option<crate::ChannelRole>> {
        Platform::effective_channel_role(self, channel, user)
    }

    fn create_community(&self, owner: &str, name: &str, member_limit: i64) -> Result<String> {
        Platform::create_community(self, owner, name, member_limit)
    }

    fn join_community(&self, community: &str, user: &str) -> Result<&'static str> {
        Platform::join_community(self, community, user)
    }

    fn create_channel(
        &self,
        community: &str,
        actor: &str,
        name: &str,
        kind: &str,
    ) -> Result<String> {
        Platform::create_channel(self, community, actor, name, kind)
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

    fn channel_roles(&self, channel: &str, actor: &str) -> Result<Vec<crate::ChannelRoleRow>> {
        Platform::channel_roles(self, channel, actor)
    }

    fn set_channel_role(
        &self,
        channel: &str,
        actor: &str,
        target: &str,
        role: &str,
    ) -> Result<crate::ChannelRole> {
        Platform::set_channel_role(self, channel, actor, target, role)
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

    fn thread_fanout(&self, thread: &str) -> Result<Vec<String>> {
        Platform::thread_fanout(self, thread)
    }
}

/// Social 门面的收藏切片。
pub trait Favorites {
    fn add_favorite(&self, user_id: &str, input: &crate::FavoriteInput) -> Result<crate::Favorite>;
    fn list_favorites(
        &self,
        user_id: &str,
        before_created: Option<i64>,
        limit: usize,
    ) -> Result<Vec<crate::Favorite>>;
    fn favorite(&self, user_id: &str, id: &str) -> Result<crate::Favorite>;
    fn remove_favorite(&self, user_id: &str, id: &str) -> Result<()>;
}

impl Favorites for Platform {
    fn add_favorite(&self, user_id: &str, input: &crate::FavoriteInput) -> Result<crate::Favorite> {
        Platform::add_favorite(self, user_id, input)
    }

    fn list_favorites(
        &self,
        user_id: &str,
        before_created: Option<i64>,
        limit: usize,
    ) -> Result<Vec<crate::Favorite>> {
        Platform::list_favorites(self, user_id, before_created, limit)
    }

    fn favorite(&self, user_id: &str, id: &str) -> Result<crate::Favorite> {
        Platform::favorite(self, user_id, id)
    }

    fn remove_favorite(&self, user_id: &str, id: &str) -> Result<()> {
        Platform::remove_favorite(self, user_id, id)
    }
}

/// Social 门面的好友申请切片：收发申请、接受/拒绝、两端列表。
pub trait FriendRequests {
    fn send_friend_request(
        &self,
        from_uid: &str,
        to_uid: &str,
        message: &str,
    ) -> Result<(String, String)>;
    fn accept_request(&self, me: &str, req_id: &str) -> Result<crate::RequestRow>;
    fn decline_request(&self, me: &str, req_id: &str) -> Result<crate::RequestRow>;
    fn incoming_requests(&self, me: &str) -> Result<Vec<crate::RequestRow>>;
    fn outgoing_requests(&self, me: &str) -> Result<Vec<crate::RequestRow>>;
}

impl FriendRequests for Platform {
    fn send_friend_request(
        &self,
        from_uid: &str,
        to_uid: &str,
        message: &str,
    ) -> Result<(String, String)> {
        Platform::send_friend_request(self, from_uid, to_uid, message)
    }

    fn accept_request(&self, me: &str, req_id: &str) -> Result<crate::RequestRow> {
        Platform::accept_request(self, me, req_id)
    }

    fn decline_request(&self, me: &str, req_id: &str) -> Result<crate::RequestRow> {
        Platform::decline_request(self, me, req_id)
    }

    fn incoming_requests(&self, me: &str) -> Result<Vec<crate::RequestRow>> {
        Platform::incoming_requests(self, me)
    }

    fn outgoing_requests(&self, me: &str) -> Result<Vec<crate::RequestRow>> {
        Platform::outgoing_requests(self, me)
    }
}

/// Social 门面的好友/关系读写切片。
///
/// `may_message` 是 relations 端口（`features/relations`）唯一需要的判定；
/// `friends` / `changes` 是客户端资料页与增量同步的真实入口。
pub trait SocialRelations {
    fn friends(&self, me: &str) -> Result<Vec<crate::FriendRow>>;
    fn changes(&self, me: &str, since: i64, limit: i64) -> Result<Vec<crate::ChangeRow>>;
    fn changes_head(&self, me: &str) -> Result<i64>;
    fn may_message(&self, from: &str, to: &str) -> Result<wxlike_relations::port::MessageGate>;
    fn shared_group_ids(&self, a: &str, b: &str) -> Result<Vec<String>>;
}

impl SocialRelations for Platform {
    fn friends(&self, me: &str) -> Result<Vec<crate::FriendRow>> {
        Platform::friends(self, me)
    }

    fn changes(&self, me: &str, since: i64, limit: i64) -> Result<Vec<crate::ChangeRow>> {
        Platform::changes(self, me, since, limit)
    }

    fn changes_head(&self, me: &str) -> Result<i64> {
        Platform::changes_head(self, me)
    }

    fn may_message(&self, from: &str, to: &str) -> Result<wxlike_relations::port::MessageGate> {
        Platform::may_message(self, from, to)
    }

    fn shared_group_ids(&self, a: &str, b: &str) -> Result<Vec<String>> {
        Platform::shared_group_ids(self, a, b)
    }
}

/// Social 门面的群成员切片：给媒体面做"我属于哪些群"的事实查询，
/// 以及二维码/邀请入群的权威判定（集成测试与扫码侧经此公开面调用）。
pub trait GroupMembership {
    fn groups_of_user(&self, user_id: &str) -> Result<Vec<String>>;
    fn group_qr_joinability(
        &self,
        group_id: &str,
        user_id: &str,
    ) -> Result<crate::GroupQrJoinability>;
    fn may_join_by_qr(&self, group_id: &str, user_id: &str) -> Result<bool>;
}

impl GroupMembership for Platform {
    fn groups_of_user(&self, user_id: &str) -> Result<Vec<String>> {
        Platform::groups_of_user(self, user_id)
    }

    fn group_qr_joinability(
        &self,
        group_id: &str,
        user_id: &str,
    ) -> Result<crate::GroupQrJoinability> {
        Platform::group_qr_joinability(self, group_id, user_id)
    }

    fn may_join_by_qr(&self, group_id: &str, user_id: &str) -> Result<bool> {
        Platform::may_join_by_qr(self, group_id, user_id)
    }
}

/// Social 门面的关系判定切片：投递策略问"这两个人能不能直发"。
pub trait SocialGraph {
    fn are_friends(&self, a: &str, b: &str) -> Result<bool>;
    fn stranger_accepted(&self, from: &str, to: &str) -> Result<bool>;
    fn is_blocked(&self, user: &str, by: &str) -> Result<bool>;
}

impl SocialGraph for Platform {
    fn are_friends(&self, a: &str, b: &str) -> Result<bool> {
        Platform::are_friends(self, a, b)
    }

    fn stranger_accepted(&self, from: &str, to: &str) -> Result<bool> {
        Platform::stranger_accepted(self, from, to)
    }

    fn is_blocked(&self, user: &str, by: &str) -> Result<bool> {
        Platform::is_blocked(self, user, by)
    }
}

/// Social 门面的群禁言切片：投递策略问"这个人在群里被禁言了吗"。
pub trait GroupModeration {
    fn is_muted(&self, group: &str, user: &str) -> Result<bool>;

    /// 管理员设置群成员禁言到 `until_ms`；`0` 表示解除。
    fn set_member_mute(&self, group: &str, actor: &str, target: &str, until_ms: u64) -> Result<()>;
}

impl GroupModeration for Platform {
    fn is_muted(&self, group: &str, user: &str) -> Result<bool> {
        Platform::is_muted(self, group, user)
    }

    fn set_member_mute(&self, group: &str, actor: &str, target: &str, until_ms: u64) -> Result<()> {
        Platform::set_member_mute(self, group, actor, target, until_ms)
    }
}
