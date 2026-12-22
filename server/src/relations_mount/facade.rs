//! 关系域跨切面门面（#684 3B-2f）。
//!
//! 这 5 个 trait 原定义在 `wxlike_platform::facade::social` 并由 `Platform`
//! 实现；关系编排迁入 server `relations_mount` 后，trait 与实现一并收敛到
//! 本挂载，由 [`super::RelationsService`] 实现。server 内其它挂载（content /
//! history / media / discover / stack hub）经这些窄 trait 访问关系事实，
//! 不直接依赖具体服务类型。

use wxlike_platform::Result;

use super::domain::friends::{ChangeRow, FriendRow, RequestRow};
use super::domain::groups::GroupQrJoinability;
use super::RelationsService;

/// 好友申请切片：收发申请、接受/拒绝、两端列表。
pub trait FriendRequests {
    fn send_friend_request(
        &self,
        from_uid: &str,
        to_uid: &str,
        message: &str,
    ) -> Result<(String, String)>;
    fn accept_request(&self, me: &str, req_id: &str) -> Result<RequestRow>;
    fn decline_request(&self, me: &str, req_id: &str) -> Result<RequestRow>;
    fn incoming_requests(&self, me: &str) -> Result<Vec<RequestRow>>;
    fn outgoing_requests(&self, me: &str) -> Result<Vec<RequestRow>>;
}

impl FriendRequests for RelationsService {
    fn send_friend_request(
        &self,
        from_uid: &str,
        to_uid: &str,
        message: &str,
    ) -> Result<(String, String)> {
        self.send_friend_request(from_uid, to_uid, message)
    }

    fn accept_request(&self, me: &str, req_id: &str) -> Result<RequestRow> {
        self.accept_request(me, req_id)
    }

    fn decline_request(&self, me: &str, req_id: &str) -> Result<RequestRow> {
        self.decline_request(me, req_id)
    }

    fn incoming_requests(&self, me: &str) -> Result<Vec<RequestRow>> {
        self.incoming_requests(me)
    }

    fn outgoing_requests(&self, me: &str) -> Result<Vec<RequestRow>> {
        self.outgoing_requests(me)
    }
}

/// 好友/关系读写切片。`may_message` 是 relations 端口唯一需要的判定。
pub trait SocialRelations {
    fn friends(&self, me: &str) -> Result<Vec<FriendRow>>;
    fn changes(&self, me: &str, since: i64, limit: i64) -> Result<Vec<ChangeRow>>;
    fn changes_head(&self, me: &str) -> Result<i64>;
    fn may_message(&self, from: &str, to: &str) -> Result<wxlike_relations::port::MessageGate>;
    fn shared_group_ids(&self, a: &str, b: &str) -> Result<Vec<String>>;
}

impl SocialRelations for RelationsService {
    fn friends(&self, me: &str) -> Result<Vec<FriendRow>> {
        self.friends(me)
    }

    fn changes(&self, me: &str, since: i64, limit: i64) -> Result<Vec<ChangeRow>> {
        self.changes(me, since, limit)
    }

    fn changes_head(&self, me: &str) -> Result<i64> {
        self.changes_head(me)
    }

    fn may_message(&self, from: &str, to: &str) -> Result<wxlike_relations::port::MessageGate> {
        self.may_message(from, to)
    }

    fn shared_group_ids(&self, a: &str, b: &str) -> Result<Vec<String>> {
        self.shared_group_ids(a, b)
    }
}

/// 群成员切片：媒体面"我属于哪些群"与二维码/邀请入群权威判定。
pub trait GroupMembership {
    fn groups_of_user(&self, user_id: &str) -> Result<Vec<String>>;
    fn group_qr_joinability(&self, group_id: &str, user_id: &str) -> Result<GroupQrJoinability>;
    fn may_join_by_qr(&self, group_id: &str, user_id: &str) -> Result<bool>;
}

impl GroupMembership for RelationsService {
    fn groups_of_user(&self, user_id: &str) -> Result<Vec<String>> {
        self.groups_of_user(user_id)
    }

    fn group_qr_joinability(&self, group_id: &str, user_id: &str) -> Result<GroupQrJoinability> {
        self.group_qr_joinability(group_id, user_id)
    }

    fn may_join_by_qr(&self, group_id: &str, user_id: &str) -> Result<bool> {
        self.may_join_by_qr(group_id, user_id)
    }
}

/// 关系判定切片：投递策略问"这两个人能不能直发"。
pub trait SocialGraph {
    fn are_friends(&self, a: &str, b: &str) -> Result<bool>;
    fn stranger_accepted(&self, from: &str, to: &str) -> Result<bool>;
    fn is_blocked(&self, user: &str, by: &str) -> Result<bool>;
}

impl SocialGraph for RelationsService {
    fn are_friends(&self, a: &str, b: &str) -> Result<bool> {
        self.are_friends(a, b)
    }

    fn stranger_accepted(&self, from: &str, to: &str) -> Result<bool> {
        self.stranger_accepted(from, to)
    }

    fn is_blocked(&self, user: &str, by: &str) -> Result<bool> {
        self.is_blocked(user, by)
    }
}

/// 群禁言切片：投递策略问"这个人在群里被禁言了吗"。
pub trait GroupModeration {
    fn is_muted(&self, group: &str, user: &str) -> Result<bool>;

    /// 管理员设置群成员禁言到 `until_ms`；`0` 表示解除。
    fn set_member_mute(&self, group: &str, actor: &str, target: &str, until_ms: u64) -> Result<()>;
}

impl GroupModeration for RelationsService {
    fn is_muted(&self, group: &str, user: &str) -> Result<bool> {
        self.is_muted(group, user)
    }

    fn set_member_mute(&self, group: &str, actor: &str, target: &str, until_ms: u64) -> Result<()> {
        self.set_member_mute(group, actor, target, until_ms)
    }
}

/// 适配 platform 存活域（keys/status/profile_visibility/call/read）的只读关系
/// 事实端口。方法体直接转调本服务已有的搬迁方法，规则与 SQL 不重写。
impl wxlike_platform::RelationFacts for RelationsService {
    fn are_friends(&self, a: &str, b: &str) -> Result<bool> {
        self.are_friends(a, b)
    }

    fn is_blocked(&self, user: &str, by: &str) -> Result<bool> {
        self.is_blocked(user, by)
    }

    fn shared_group_ids(&self, a: &str, b: &str) -> Result<Vec<String>> {
        self.shared_group_ids(a, b)
    }

    fn cached_group_members(&self, group_id: &str) -> Result<Option<Vec<String>>> {
        self.cached_members(group_id)
    }

    fn is_group_member(&self, group_id: &str, user_id: &str) -> Result<bool> {
        self.is_member(group_id, user_id)
    }

    fn groups_of_user(&self, user_id: &str) -> Result<Vec<String>> {
        self.groups_of_user(user_id)
    }

    fn role_of(&self, group_id: &str, user_id: &str) -> Result<String> {
        self.role_of(group_id, user_id)
    }

    fn group_exists(&self, group_id: &str) -> Result<bool> {
        self.group_exists(group_id)
    }

    fn is_muted(&self, group_id: &str, user_id: &str) -> Result<bool> {
        self.is_muted(group_id, user_id)
    }

    fn stranger_accepted(&self, from: &str, to: &str) -> Result<bool> {
        self.stranger_accepted(from, to)
    }

    fn friend_group(&self, owner: &str, friend: &str) -> Result<Option<String>> {
        // 复用好友列表（含 friend_group 标签），不重写 SQL。
        Ok(self
            .friends(owner)?
            .into_iter()
            .find(|f| f.friend_id == friend)
            .map(|f| f.friend_group)
            .filter(|g| !g.is_empty()))
    }
}
