//! 关系事实端口（#684 3B-2f）。
//!
//! 关系域的 HTTP 编排、同步领域方法与 SQL 适配已整体迁入 server
//! `relations_mount`（`RelationsService`）。但 platform 内仍有**存活**的跨域
//! 消费方需要关系事实：
//!
//! * `domain::keys`：密钥认领的好友/拉黑/同群闸门；
//! * `domain::status`：动态 `friends` 受众与双向拉黑可见性；
//! * `domain::profile_visibility`：资料页好友/同群富化；
//! * `domain::call`：群通话成员判定（进程内群成员缓存）；
//! * `domain::read`：会话参与者快速判定（群成员）。
//!
//! 这些消费方不能反向依赖 server，故在 platform 定义窄端口 [`RelationFacts`]，
//! 由 server `RelationsService` 实现并经 [`crate::Platform::set_relation_facts`]
//! 注入（与 `EventSink` / `MediaAssetPort` / `AccountFundsGate` 同一装配模式）。
//! 端口只暴露存活域真正需要的只读事实，不把关系写编排重新拉回 platform。

use crate::error::Result;
use async_trait::async_trait;

/// 关系只读事实端口。实现方（server 关系挂载）负责复用 `wxlike-relations`
/// 规则与 `StorageConnection` 双后端路径，platform 不重写 SQL。
#[async_trait]
pub trait RelationFacts: Send + Sync + 'static {
    /// `a` 与 `b` 是否互为好友（双向好友行）。
    async fn are_friends(&self, a: &str, b: &str) -> Result<bool>;

    /// `user` 是否被 `by` 拉黑（单向 blocks 行；调用方按需查双向）。
    async fn is_blocked(&self, user: &str, by: &str) -> Result<bool>;

    /// 两人共同所在的未解散群 id 列表（资料页"同群"富化）。
    async fn shared_group_ids(&self, a: &str, b: &str) -> Result<Vec<String>>;

    /// 群成员缓存快照（带 DB 版本校验）；群不存在 / 非群会话返回 `None`，
    /// 与旧 `Platform::cached_members` 语义一致。
    async fn cached_group_members(&self, group_id: &str) -> Result<Option<Vec<String>>>;

    /// `user_id` 是否为 `group_id` 的有效成员（含角色行）。
    async fn is_group_member(&self, group_id: &str, user_id: &str) -> Result<bool>;

    /// 用户所在的全部群 id（媒体/历史面"我属于哪些群"）。
    async fn groups_of_user(&self, user_id: &str) -> Result<Vec<String>>;

    /// 群成员角色（owner/admin/member）；非成员返回 `Forbidden`。
    async fn role_of(&self, group_id: &str, user_id: &str) -> Result<String>;

    /// 群是否存在（未解散）。
    async fn group_exists(&self, group_id: &str) -> Result<bool>;

    /// 群内禁言判定（hub 投递策略）。
    async fn is_muted(&self, group_id: &str, user_id: &str) -> Result<bool>;

    /// 陌生人首条消息是否已被对方接受（hub 投递策略）。
    async fn stranger_accepted(&self, from: &str, to: &str) -> Result<bool>;

    /// 好友分组标签（content 可见性按 friend_group 过滤）；无分组返回 `None`。
    async fn friend_group(&self, owner: &str, friend: &str) -> Result<Option<String>>;
}

/// `Platform` 自身也实现关系事实端口：委托给其内部 `rel_*` 适配方法，
/// 供 server 组合根（content / discover / hub 等跨域消费方）经公开 trait
/// 读取关系事实，而不把 `rel_*` 固有方法提升为公开 API（平台方法面守卫）。
#[async_trait]
impl RelationFacts for crate::Platform {
    async fn are_friends(&self, a: &str, b: &str) -> Result<bool> {
        self.rel_are_friends(a, b).await
    }

    async fn is_blocked(&self, user: &str, by: &str) -> Result<bool> {
        self.rel_is_blocked(user, by).await
    }

    async fn shared_group_ids(&self, a: &str, b: &str) -> Result<Vec<String>> {
        self.rel_shared_group_ids(a, b).await
    }

    async fn cached_group_members(&self, group_id: &str) -> Result<Option<Vec<String>>> {
        self.rel_cached_group_members(group_id).await
    }

    async fn is_group_member(&self, group_id: &str, user_id: &str) -> Result<bool> {
        self.rel_is_group_member(group_id, user_id).await
    }

    async fn groups_of_user(&self, user_id: &str) -> Result<Vec<String>> {
        self.rel_groups_of_user(user_id).await
    }

    async fn role_of(&self, group_id: &str, user_id: &str) -> Result<String> {
        self.rel_role_of(group_id, user_id).await
    }

    async fn group_exists(&self, group_id: &str) -> Result<bool> {
        self.rel_group_exists(group_id).await
    }

    async fn is_muted(&self, group_id: &str, user_id: &str) -> Result<bool> {
        self.rel_is_muted(group_id, user_id).await
    }

    async fn stranger_accepted(&self, from: &str, to: &str) -> Result<bool> {
        self.rel_stranger_accepted(from, to).await
    }

    async fn friend_group(&self, owner: &str, friend: &str) -> Result<Option<String>> {
        self.rel_friend_group(owner, friend).await
    }
}
