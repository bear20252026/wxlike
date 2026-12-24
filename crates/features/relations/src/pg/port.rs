//! 关系域原生异步 PG 端口（#684 3B-5）。
//!
//! 用 [`async_trait`] 表达仓储端口：server 组合根从共享 PG 后端构造
//! `PgRelationsRepo`，以 `Arc<dyn RelationsPgRepo>` 注入关系挂载。端口只做
//! 数据访问与单事务原语；鉴权、校验、风险闸门、资料富化、邮箱投影、审计事件
//! 等跨域编排仍由 server 挂载层经既有跨域端口完成。
//!
//! 端口方法与 SQLite 直连 / 平台双后端旧路径的 SQL 谓词、方向、排序、0 行语义
//! 逐字对齐；这里只把执行通道换成共享 `PgPool` 上的原生异步 `$1/$2` 查询，
//! 不做方言改写、不包 `spawn_blocking`、不持独立 runtime。

use async_trait::async_trait;

use crate::friend_read::FriendRequestRow;
use crate::group::{GroupHeaderRow, GroupMemberRow, GroupMetaRow, GroupSummaryRow};
use crate::port::MessageGate;
use crate::stranger::MessageRequest;

use super::error::PgRelResult;

/// 关系域原生异步 PG 仓储端口。
#[async_trait]
pub trait RelationsPgRepo: Send + Sync + 'static {
    // ── 拉黑 ──────────────────────────────────────────────────────────────

    /// 单方向拉黑判定：`by` 是否拉黑了 `target`（方向敏感，不做双向合并）。
    async fn is_blocked(&self, by: &str, target: &str) -> PgRelResult<bool>;

    /// 任一侧拉黑：两个方向任一命中即可（不告诉调用方是哪一侧）。
    async fn blocked_either(&self, a: &str, b: &str) -> PgRelResult<bool>;

    /// 列出 `user` 拉黑的全部 id（按拉黑时间升序）。
    async fn blocked_ids(&self, user: &str) -> PgRelResult<Vec<String>>;

    /// 幂等写入一条拉黑关系（主键冲突忽略），返回受影响行数（重复为 0）。
    async fn insert_block(&self, user: &str, target: &str, now: i64) -> PgRelResult<usize>;

    /// 按方向删除一条拉黑关系，返回受影响行数（未拉黑为 0）。
    async fn delete_block(&self, user: &str, target: &str) -> PgRelResult<usize>;

    // ── 好友申请 ───────────────────────────────────────────────────────────

    /// 按方向查一对申请，返回 `(id, status)`；无行返回 `None`。
    async fn friend_request_by_pair(
        &self,
        from_uid: &str,
        to_uid: &str,
    ) -> PgRelResult<Option<(String, String)>>;

    /// 按 id 取整条申请；无行返回 `None`。
    async fn friend_request_by_id(&self, req_id: &str) -> PgRelResult<Option<FriendRequestRow>>;

    /// 列出 `me` 收到的 pending 好友申请（`created_at DESC`，无上限）。
    async fn incoming_friend_requests(&self, me: &str) -> PgRelResult<Vec<FriendRequestRow>>;

    /// 列出 `me` 发出的全部状态好友申请（`created_at DESC`，全状态、无上限）。
    async fn outgoing_friend_requests(&self, me: &str) -> PgRelResult<Vec<FriendRequestRow>>;

    /// 新建一条 pending 好友申请，返回受影响行数（正常为 1）。
    async fn insert_friend_request(
        &self,
        id: &str,
        from_uid: &str,
        to_uid: &str,
        message: &str,
        now: i64,
    ) -> PgRelResult<usize>;

    /// 无条件把申请重开为 pending 并更新附言 / 时间，返回受影响行数。
    async fn reopen_friend_request(&self, id: &str, message: &str, now: i64) -> PgRelResult<usize>;

    /// 条件接受：仅 pending 行置 accepted，返回命中行数（0 = 已被决定）。
    async fn accept_friend_request(&self, req_id: &str) -> PgRelResult<usize>;

    /// 条件拒绝：仅 pending 行置 declined，返回命中行数（0 = 已被决定）。
    async fn decline_friend_request(&self, req_id: &str) -> PgRelResult<usize>;

    // ── 好友关系 ───────────────────────────────────────────────────────────

    /// 单方向好友行存在判断（命中一行即 true）。
    async fn friend_exists(&self, user_id: &str, friend_id: &str) -> PgRelResult<bool>;

    /// 互为好友：两个方向好友行都在（COUNT == 2）。
    async fn mutual_friends(&self, a: &str, b: &str) -> PgRelResult<bool>;

    /// 幂等写入一条好友关系行（单向，ON CONFLICT DO NOTHING），返回受影响行数。
    async fn ensure_friend(
        &self,
        user_id: &str,
        friend_id: &str,
        source: &str,
        now: i64,
    ) -> PgRelResult<usize>;

    /// 更新某方向好友备注，返回受影响行数（0 = 好友关系不存在）。
    async fn set_friend_remark(
        &self,
        remark: &str,
        me: &str,
        friend_id: &str,
    ) -> PgRelResult<usize>;

    /// 按方向删除一条好友关系，返回受影响行数（未命中为 0）。
    async fn delete_friend(&self, user_id: &str, friend_id: &str) -> PgRelResult<usize>;

    // ── 陌生人请求箱 ────────────────────────────────────────────────────────

    /// 幂等写入 / 覆盖一条 pending 陌生人请求，返回受影响行数。
    async fn upsert_message_request(
        &self,
        id: &str,
        from_uid: &str,
        to_uid: &str,
        text: &str,
        now: i64,
    ) -> PgRelResult<usize>;

    /// 列出发给 `to` 的 pending 陌生人请求（`created_at DESC`）。
    async fn incoming_message_requests(&self, to: &str) -> PgRelResult<Vec<MessageRequest>>;

    /// 列出 `from` 发出的全部陌生人请求（全状态、`created_at DESC LIMIT 50`）。
    async fn outgoing_message_requests(&self, from: &str) -> PgRelResult<Vec<MessageRequest>>;

    /// 条件决定一条请求状态，返回命中行数（0 = 已被决定 / 越权）。
    async fn decide_message_request(
        &self,
        status: &str,
        id: &str,
        user: &str,
    ) -> PgRelResult<usize>;

    /// 直发许可：存在 `from → to` 的 accepted 请求（单向，不做双向合并）。
    async fn accepted_message_request(&self, from_uid: &str, to_uid: &str) -> PgRelResult<bool>;

    /// 读取 `user` 的 `allow_strangers`；无设置行返回 `None`。
    async fn allow_strangers(&self, user: &str) -> PgRelResult<Option<i64>>;

    /// UPSERT 用户陌生人开关，返回受影响行数（正常为 1）。
    async fn set_allow_strangers(&self, user: &str, allow: bool) -> PgRelResult<usize>;

    // ── 消息闸门 / 共同群 ────────────────────────────────────────────────────

    /// 消息发送闸门（与 `port::message_gate_via` 同判定顺序：拉黑 → 自己/互友 → 陌生人）。
    async fn message_gate(&self, from: &str, to: &str) -> PgRelResult<MessageGate>;

    /// 两人共同的**活跃**群 id：两边都在成员行、`group_meta.dissolved_at IS NULL`
    /// （无 meta 行的老群按未解散兼容），`groups.created_at ASC`。
    async fn shared_group_ids(&self, a: &str, b: &str) -> PgRelResult<Vec<String>>;

    // ── 群读模型 ────────────────────────────────────────────────────────────

    /// 群表头；群不存在返回 `None`。
    async fn group_header(&self, group_id: &str) -> PgRelResult<Option<GroupHeaderRow>>;

    /// 群是否存在（不看解散状态——解散是软删，`groups` 行保留）。
    async fn group_exists(&self, group_id: &str) -> PgRelResult<bool>;

    /// 群成员名单当前 DB 版本；群不存在返回 `None`。
    async fn group_members_version(&self, group_id: &str) -> PgRelResult<Option<i64>>;

    /// 群主 id；群不存在返回 `None`。
    async fn group_owner(&self, group_id: &str) -> PgRelResult<Option<String>>;

    /// 群元数据 `(visibility, dissolved_at)`；无 `group_meta` 行返回 `None`。
    async fn group_meta(&self, group_id: &str) -> PgRelResult<Option<GroupMetaRow>>;

    /// 群内某用户角色原文；非成员返回 `None`。
    async fn group_member_role(&self, group_id: &str, user_id: &str)
        -> PgRelResult<Option<String>>;

    /// 群成员全量名单（`ORDER BY joined_at, user_id`）。
    async fn group_members(&self, group_id: &str) -> PgRelResult<Vec<GroupMemberRow>>;

    /// 群成员 id 列表（`ORDER BY joined_at`）。
    async fn group_member_ids(&self, group_id: &str) -> PgRelResult<Vec<String>>;

    /// 群成员总数。
    async fn group_member_count(&self, group_id: &str) -> PgRelResult<i64>;

    /// 群内 admin 数量（不含 owner）。
    async fn group_admin_count(&self, group_id: &str) -> PgRelResult<i64>;

    /// 某用户是否为群成员。
    async fn group_has_member(&self, group_id: &str, user_id: &str) -> PgRelResult<bool>;

    /// 某用户加入的全部群 id（`ORDER BY group_id`）。
    async fn group_ids_of_user(&self, user_id: &str) -> PgRelResult<Vec<String>>;

    /// 我加入的群汇总（JOIN 成员行 + 成员数相关子查询，`g.created_at DESC`）。
    async fn group_summary(&self, me: &str) -> PgRelResult<Vec<GroupSummaryRow>>;
}
