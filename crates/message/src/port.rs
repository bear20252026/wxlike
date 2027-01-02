//! 服务端运行期的消息信箱后端端口（issue #571 方向 2 后续阶段，第一小步）。
//!
//! # 为什么需要这个端口
//!
//! SQLite 实现 [`crate::MessageStore`] 是同步具体类型（rusqlite），原生 PG 实现
//! [`crate::PgMessageStore`] 是 sqlx 异步类型；`server` 装配层需要按部署环境
//! （`WXLIKE_STORAGE` / `WXLIKE_PG_URL`）在两者间选择，并让 history 读路径只依赖
//! 一个对象安全的 trait。本模块收口两端都已实现的读 / 游标核心
//! （`fetch` / `fetch_before` / `head_seq` / `seq_of` / `ack` / `unread`）、
//! 会话列表 `conversations`（SQLite 委托既有投影查询；PG 走账号级安全子集），
//! 以及方向 2（#571 RFC）写路径安全子集 `append` / `withdraw` / `members` /
//! `stored_ack`（PG 侧均由 M019/M020 既有表支撑，不新增迁移），以及余项
//! `changes` 变更事件流读取、`withdraw_as` / `withdraw_within` 时间窗撤回、
//! `append_member_change` / `member_head_version` / `member_changes_since`
//! 成员变更入账、`clear_local_history` 清空水位（PG 侧复用 M019/M020 的
//! `mailbox_change` / `member_log` / `conversation_clear` / `conversation_event`）。
//! 服务端 / W1d（crates/net mq_hub）/ W1c（platform 会话投影）的实际接线在后续批次。
//!
//! # 错误归一
//!
//! 统一为 [`MessageStorePortError`]：SQLite 的 [`crate::MailError`] 与 PG 的
//! [`crate::PgMessageError`] 都归一到它，服务端装配 / handler 不必区分具体后端错误。
//!
//! # 异步与对象安全
//!
//! 端口方法返回 [`std::pin::Pin`] 包裹的 `Box<dyn Future + Send>`，因此
//! `Arc<dyn MessageStorePort>` 对象安全，且**不依赖 `async-trait` 宏**。
//!
//! * PG 实现是原生 async sqlx，**不包 `spawn_blocking`**。
//! * SQLite 适配器的 rusqlite 调用是同步阻塞的；#636 P2 起统一经
//!   [`tokio::task::spawn_blocking`] 卸到阻塞线程池，避免在 async executor 上
//!   直接跑同步 DB 调用。`MessageStore` 内部连接是 `Arc<Mutex<Connection>>`，
//!   适配器先 `self.clone()` 拿到 owned 句柄（廉价 Arc 克隆），并把 `&str` 键
//!   克隆成 `String`，再 move 进 `'static` 闭包；返回的 future 不借用 `self`，
//!   因而满足 `Send + 'a`，可被 `Arc<dyn MessageStorePort>` 共享、可 `tokio::spawn`。
//!   锁只在阻塞闭包内获取/释放，不跨 `.await` 持有。

use std::future::Future;
use std::pin::Pin;

use crate::model::{MailChange, MailMessage, MemberChange, OwnerType, SyncDirective};
use crate::{
    ConvPrefs, ConversationCursor, ConversationFilter, ConversationPage, ConversationScope,
    MailError, MessageStore, PgMessageError, PgMessageStore, PrefField,
};

/// 跨后端统一的信箱端口错误。
#[derive(Debug, thiserror::Error)]
pub enum MessageStorePortError {
    /// SQLite 信箱错误（`wxlike-message` 既有 [`MailError`]）。
    #[error("sqlite message store: {0}")]
    Sqlite(#[from] MailError),
    /// 原生 PostgreSQL 信箱错误（sqlx / 通道校验 / 属主缺失）。
    #[error("postgres message store: {0}")]
    Postgres(#[from] PgMessageError),
    /// 阻塞线程池任务未能正常返回（任务 panic 或 runtime 关闭）。
    /// 正常的 SQLite 业务错误走 [`MessageStorePortError::Sqlite`]。
    #[error("sqlite blocking task failed: {0}")]
    BlockingTask(String),
}

/// 把同步 SQLite 调用卸到 tokio 阻塞线程池执行，并把 `JoinError` 归一到端口错误。
///
/// `store` 与闭包都要求 `Send + 'static`：调用方负责克隆 owned [`MessageStore`]
/// 与所需键。闭包在阻塞线程内拿到 `&MessageStore`，其内部 `Mutex` 串行化访问。
async fn run_sqlite_blocking<T, F>(store: MessageStore, op: F) -> Result<T, MessageStorePortError>
where
    T: Send + 'static,
    F: FnOnce(&MessageStore) -> Result<T, MailError> + Send + 'static,
{
    let join = tokio::task::spawn_blocking(move || op(&store)).await;
    match join {
        Ok(Ok(value)) => Ok(value),
        Ok(Err(err)) => Err(MessageStorePortError::Sqlite(err)),
        Err(join_err) => Err(MessageStorePortError::BlockingTask(join_err.to_string())),
    }
}

/// 端口方法返回的对象安全异步 future：`Send`，可跨 `.await` 在线程间移动。
pub type MessageStorePortFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, MessageStorePortError>> + Send + 'a>>;

/// 服务端运行期消息信箱的后端中立端口。
///
/// 仅包含 SQLite 与 PG 两端当前都实现、且 history / 游标读路径需要的方法；
/// 所有方法异步，便于 `Arc<dyn MessageStorePort>` 共享与未来 PG 原生 async。
pub trait MessageStorePort: Send + Sync {
    /// 增量拉取：`after_seq` 之后升序返回；满页时返回下一页游标，`None` 表示到头。
    fn fetch<'a>(
        &'a self,
        owner: (OwnerType, &str),
        after_seq: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailMessage>, Option<u64>)>;

    /// 历史翻页：`before_seq` 之前降序取页后反转为升序；满页返回本页最老 seq 作游标。
    fn fetch_before<'a>(
        &'a self,
        owner: (OwnerType, &str),
        before_seq: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailMessage>, Option<u64>)>;

    /// 属主当前最大 seq（无消息返回 0）。
    fn head_seq<'a>(&'a self, owner: (OwnerType, &str)) -> MessageStorePortFuture<'a, u64>;

    /// 某条消息在属主内的 seq（不存在返回 `None`）。
    fn seq_of<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
    ) -> MessageStorePortFuture<'a, Option<u64>>;

    /// 已读确认：游标只进不退；首次写入或单调前进返回 `true`，陈旧拒绝返回 `false`。
    fn ack<'a>(
        &'a self,
        owner: (OwnerType, &str),
        user: &str,
        seq: u64,
    ) -> MessageStorePortFuture<'a, bool>;

    /// 未读数 = 属主最新 seq − 个人已读游标（饱和减法）。
    fn unread<'a>(
        &'a self,
        owner: (OwnerType, &str),
        user: &str,
    ) -> MessageStorePortFuture<'a, u64>;

    /// 会话列表：keyset 分页 + 归档/置顶/免打扰过滤 + 调用者成员范围。
    ///
    /// SQLite 适配器委托同步 [`MessageStore::conversations`]（默认路径行为不变）；
    /// PG 适配器走原生 SQL 账号级安全子集（投影 + 跨端偏好 + 清空水位 + 已读游标；
    /// 设备本地手动未读 / 本机删除墓碑在 PG 暂缺，返回默认值）。
    fn conversations<'a>(
        &'a self,
        user: &str,
        scope: ConversationScope<'a>,
        filter: ConversationFilter,
        after: Option<&'a ConversationCursor>,
        limit: usize,
    ) -> MessageStorePortFuture<'a, ConversationPage>;

    /// 读取会话偏好（置顶/免打扰/归档/隐藏与版本）；无记录返回默认值。
    /// 对齐 SQLite [`MessageStore::conversation_prefs`] 与 PG 同名方法。
    fn conversation_prefs<'a>(
        &'a self,
        user: &str,
        conv_id: &str,
    ) -> MessageStorePortFuture<'a, ConvPrefs>;

    /// 设置会话归档偏好（仅 `archived` 字段）：会话投影缺失时返回底层 `BadOwner`；
    /// 重复写同值不递增 version。对齐 SQLite `MessageStore::set_conversation_pref`
    /// 与 PG `PgMessageStore::set_archived`。
    fn set_conversation_archived<'a>(
        &'a self,
        user: &str,
        conv_id: &str,
        archived: bool,
    ) -> MessageStorePortFuture<'a, ConvPrefs>;

    /// normal 通道追加：注册表校验 → 事务内分配 seq 并写时间线与会话投影。
    ///
    /// 重复 `msg_id`（at-least-once 重投）返回 `Ok(None)` 且事务回滚、不烧 seq；
    /// 成功返回分配到的 `Some(seq)`。语义与 SQLite [`MessageStore::append`] /
    /// PG [`PgMessageStore::append`] 一致。
    fn append<'a>(
        &'a self,
        owner: (OwnerType, &str),
        sender: &str,
        type_id: &str,
        msg_id: &str,
        payload: &str,
    ) -> MessageStorePortFuture<'a, Option<u64>>;

    /// 作者本人撤回（逻辑删除 + 变更事件 + 最新消息投影刷新）。
    ///
    /// 消息不存在、`actor` 非作者或消息已撤回时返回端口错误
    /// （底层 `MailError::WithdrawRefused`）；撤回是「拒绝」而非幂等成功，
    /// 与 SQLite [`MessageStore::withdraw`]（无时间窗的 legacy 入口）对齐。
    fn withdraw<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
    ) -> MessageStorePortFuture<'a, ()>;

    /// 属主全部成员 `user_id`，按 `user_id` 升序（服务端扇出完整名单，不分页）。
    ///
    /// 空成员表返回空 `Vec`；对齐 SQLite [`MessageStore::members`] 读
    /// `member_snapshot` 的 `ORDER BY user_id`。
    fn members<'a>(&'a self, owner: (OwnerType, &str)) -> MessageStorePortFuture<'a, Vec<String>>;

    /// 设备持久化确认：`(device_id, conv_id)` 的 stored 游标单调前进。
    ///
    /// 首次写入或前进返回 `true`；重复 / 陈旧（低 seq）返回 `false`；`seq=0`
    /// 恒返回 `false` 且不落库。前进时顺带把该用户、该设备（含通配 `'*'`）尚未
    /// stored 的投递任务推进到 `stored`，对齐 SQLite [`MessageStore::stored_ack`]。
    fn stored_ack<'a>(
        &'a self,
        user: &str,
        device_id: &str,
        conv_id: &str,
        seq: u64,
    ) -> MessageStorePortFuture<'a, bool>;

    /// 断线重连缺口提示：返回 `(下一条 seq, 当前 head, 是否超过一页)`。
    ///
    /// 未知会话（无属主）或设备已在头部（`head <= cursor`）返回 `None`；
    /// 否则 `Some((cursor + 1, head, head - cursor > ResumePolicy::default().batch))`。
    /// 对齐 SQLite [`MessageStore::sync_hint`] 与 PG [`PgMessageStore::sync_hint`]。
    /// 这是范围提示而非授权判定，实际可读范围仍由投递任务与 HTTP 成员校验决定。
    fn sync_hint<'a>(
        &'a self,
        conv_id: &str,
        user: &str,
        device_id: &str,
        cursor: u64,
    ) -> MessageStorePortFuture<'a, Option<(u64, u64, bool)>>;

    /// 信箱变更事件流：`since_version` 之后按 version 升序返回；满页返回末条
    /// version 作下一页游标，`None` 表示到头。对齐 SQLite [`MessageStore::changes`]。
    fn changes<'a>(
        &'a self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailChange>, Option<u64>)>;

    /// 管理员代撤（不校验作者，权限归调用方）；变更事件 actor 记录实际动手者。
    /// 对齐 SQLite [`MessageStore::withdraw_as`]。
    fn withdraw_as<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
    ) -> MessageStorePortFuture<'a, ()>;

    /// 作者撤回 + 可选服务端时间窗；超窗返回端口错误包裹的
    /// [`MailError::RecallWindowElapsed`]（携带实际年龄）。`None` 为无限窗 legacy。
    /// 对齐 SQLite [`MessageStore::withdraw_within`]。
    fn withdraw_within<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
        window_ms: Option<u64>,
    ) -> MessageStorePortFuture<'a, ()>;

    /// 成员变更入账：复用 `#change` version 序列写 `mailbox_change` + `member_log`，
    /// 返回分配到的 version。对齐 SQLite [`MessageStore::append_member_change`]。
    fn append_member_change<'a>(
        &'a self,
        owner: (OwnerType, &str),
        kind: &str,
        user_id: &str,
        payload: &str,
    ) -> MessageStorePortFuture<'a, u64>;

    /// 成员日志头版本（无记录为 0）。对齐 SQLite [`MessageStore::member_head_version`]。
    fn member_head_version<'a>(
        &'a self,
        owner: (OwnerType, &str),
    ) -> MessageStorePortFuture<'a, u64>;

    /// 成员变更增量（按 version 升序，不返回游标；调用方按末条 version 续拉）。
    /// 对齐 SQLite [`MessageStore::member_changes_since`]。
    fn member_changes_since<'a>(
        &'a self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, Vec<MemberChange>>;

    /// 清空本人会话历史水位（单调、仅影响本人视图），返回写入后的水位。
    /// 对齐 SQLite [`MessageStore::clear_local_history`]。
    fn clear_local_history<'a>(
        &'a self,
        user: &str,
        conv_id: &str,
        before_seq: u64,
    ) -> MessageStorePortFuture<'a, u64>;

    /// 某条消息的作者（不存在返回 `None`）；管理员撤回据此区分本人/代撤。
    /// 对齐 SQLite [`MessageStore::sender_of`] 与 PG [`PgMessageStore::sender_of`]。
    fn sender_of<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
    ) -> MessageStorePortFuture<'a, Option<String>>;

    /// 全量重建成员快照（频道/群成员变更后的权威名单）。
    /// 对齐 SQLite [`MessageStore::reset_member_snapshot`] 与 PG 同名方法。
    fn reset_member_snapshot<'a>(
        &'a self,
        owner: (OwnerType, &str),
        members: &[String],
    ) -> MessageStorePortFuture<'a, ()>;

    /// 五层成员同步决策：客户端摘要版本 → 下一步（全量/增量/批量收口/已最新）。
    /// 对齐 SQLite [`MessageStore::sync_plan`] 与 PG [`PgMessageStore::sync_plan`]。
    fn sync_plan<'a>(
        &'a self,
        owner: (OwnerType, &str),
        client_version: u64,
    ) -> MessageStorePortFuture<'a, SyncDirective>;
}

/// SQLite 后端适配：把端口方法委托给同步 [`MessageStore`]，并经
/// `run_sqlite_blocking` 卸到 tokio 阻塞线程池（#636 P2）。
///
/// 每个方法先克隆 owned [`MessageStore`]（内部 `Arc<Mutex<Connection>>`，廉价）
/// 与 `&str` 键，再把闭包 move 进 `spawn_blocking`；返回 future 不借用 `self`，
/// 因此仍是 `Send + 'a`，满足 `Arc<dyn MessageStorePort>` 与 `tokio::spawn`。
impl MessageStorePort for MessageStore {
    fn fetch<'a>(
        &'a self,
        owner: (OwnerType, &str),
        after_seq: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailMessage>, Option<u64>)> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::fetch(s, (owner_type, &owner_id), after_seq, limit)
            })
            .await
        })
    }

    fn fetch_before<'a>(
        &'a self,
        owner: (OwnerType, &str),
        before_seq: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailMessage>, Option<u64>)> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::fetch_before(s, (owner_type, &owner_id), before_seq, limit)
            })
            .await
        })
    }

    fn head_seq<'a>(&'a self, owner: (OwnerType, &str)) -> MessageStorePortFuture<'a, u64> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::head_seq(s, (owner_type, &owner_id))
            })
            .await
        })
    }

    fn seq_of<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
    ) -> MessageStorePortFuture<'a, Option<u64>> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::seq_of(s, (owner_type, &owner_id), &msg_id)
            })
            .await
        })
    }

    fn ack<'a>(
        &'a self,
        owner: (OwnerType, &str),
        user: &str,
        seq: u64,
    ) -> MessageStorePortFuture<'a, bool> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let user = user.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::ack(s, (owner_type, &owner_id), &user, seq)
            })
            .await
        })
    }

    fn unread<'a>(
        &'a self,
        owner: (OwnerType, &str),
        user: &str,
    ) -> MessageStorePortFuture<'a, u64> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let user = user.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::unread(s, (owner_type, &owner_id), &user)
            })
            .await
        })
    }

    fn conversations<'a>(
        &'a self,
        user: &str,
        scope: ConversationScope<'a>,
        filter: ConversationFilter,
        after: Option<&'a ConversationCursor>,
        limit: usize,
    ) -> MessageStorePortFuture<'a, ConversationPage> {
        let store = self.clone();
        let user = user.to_owned();
        let scope_owned = match scope {
            ConversationScope::All => None,
            ConversationScope::Only(ids) => Some(ids.to_vec()),
        };
        let after = after.cloned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                let scope = match scope_owned.as_deref() {
                    None => ConversationScope::All,
                    Some(ids) => ConversationScope::Only(ids),
                };
                MessageStore::conversations(s, &user, scope, filter, after.as_ref(), limit)
            })
            .await
        })
    }

    fn conversation_prefs<'a>(
        &'a self,
        user: &str,
        conv_id: &str,
    ) -> MessageStorePortFuture<'a, ConvPrefs> {
        let store = self.clone();
        let user = user.to_owned();
        let conv_id = conv_id.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::conversation_prefs(s, &user, &conv_id)
            })
            .await
        })
    }

    fn set_conversation_archived<'a>(
        &'a self,
        user: &str,
        conv_id: &str,
        archived: bool,
    ) -> MessageStorePortFuture<'a, ConvPrefs> {
        let store = self.clone();
        let user = user.to_owned();
        let conv_id = conv_id.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::set_conversation_pref(
                    s,
                    &user,
                    &conv_id,
                    PrefField::Archived,
                    archived,
                )
            })
            .await
        })
    }

    fn append<'a>(
        &'a self,
        owner: (OwnerType, &str),
        sender: &str,
        type_id: &str,
        msg_id: &str,
        payload: &str,
    ) -> MessageStorePortFuture<'a, Option<u64>> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let sender = sender.to_owned();
        let type_id = type_id.to_owned();
        let msg_id = msg_id.to_owned();
        let payload = payload.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::append(
                    s,
                    (owner_type, &owner_id),
                    &sender,
                    &type_id,
                    &msg_id,
                    &payload,
                )
            })
            .await
        })
    }

    fn withdraw<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
    ) -> MessageStorePortFuture<'a, ()> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        let actor = actor.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::withdraw(s, (owner_type, &owner_id), &msg_id, &actor)
            })
            .await
        })
    }

    fn members<'a>(&'a self, owner: (OwnerType, &str)) -> MessageStorePortFuture<'a, Vec<String>> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::members(s, (owner_type, &owner_id))
            })
            .await
        })
    }

    fn stored_ack<'a>(
        &'a self,
        user: &str,
        device_id: &str,
        conv_id: &str,
        seq: u64,
    ) -> MessageStorePortFuture<'a, bool> {
        let store = self.clone();
        let user = user.to_owned();
        let device_id = device_id.to_owned();
        let conv_id = conv_id.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::stored_ack(s, &user, &device_id, &conv_id, seq)
            })
            .await
        })
    }

    fn sync_hint<'a>(
        &'a self,
        conv_id: &str,
        user: &str,
        device_id: &str,
        cursor: u64,
    ) -> MessageStorePortFuture<'a, Option<(u64, u64, bool)>> {
        let store = self.clone();
        let conv_id = conv_id.to_owned();
        let user = user.to_owned();
        let device_id = device_id.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::sync_hint(s, &conv_id, &user, &device_id, cursor)
            })
            .await
        })
    }

    fn changes<'a>(
        &'a self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailChange>, Option<u64>)> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::changes(s, (owner_type, &owner_id), since_version, limit)
            })
            .await
        })
    }

    fn withdraw_as<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
    ) -> MessageStorePortFuture<'a, ()> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        let actor = actor.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::withdraw_as(s, (owner_type, &owner_id), &msg_id, &actor)
            })
            .await
        })
    }

    fn withdraw_within<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
        window_ms: Option<u64>,
    ) -> MessageStorePortFuture<'a, ()> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        let actor = actor.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::withdraw_within(
                    s,
                    (owner_type, &owner_id),
                    &msg_id,
                    &actor,
                    window_ms,
                )
            })
            .await
        })
    }

    fn append_member_change<'a>(
        &'a self,
        owner: (OwnerType, &str),
        kind: &str,
        user_id: &str,
        payload: &str,
    ) -> MessageStorePortFuture<'a, u64> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let kind = kind.to_owned();
        let user_id = user_id.to_owned();
        let payload = payload.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::append_member_change(
                    s,
                    (owner_type, &owner_id),
                    &kind,
                    &user_id,
                    &payload,
                )
            })
            .await
        })
    }

    fn member_head_version<'a>(
        &'a self,
        owner: (OwnerType, &str),
    ) -> MessageStorePortFuture<'a, u64> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::member_head_version(s, (owner_type, &owner_id))
            })
            .await
        })
    }

    fn member_changes_since<'a>(
        &'a self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, Vec<MemberChange>> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::member_changes_since(s, (owner_type, &owner_id), since_version, limit)
            })
            .await
        })
    }

    fn clear_local_history<'a>(
        &'a self,
        user: &str,
        conv_id: &str,
        before_seq: u64,
    ) -> MessageStorePortFuture<'a, u64> {
        let store = self.clone();
        let user = user.to_owned();
        let conv_id = conv_id.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::clear_local_history(s, &user, &conv_id, before_seq)
            })
            .await
        })
    }

    fn sender_of<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
    ) -> MessageStorePortFuture<'a, Option<String>> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::sender_of(s, (owner_type, &owner_id), &msg_id)
            })
            .await
        })
    }

    fn reset_member_snapshot<'a>(
        &'a self,
        owner: (OwnerType, &str),
        members: &[String],
    ) -> MessageStorePortFuture<'a, ()> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let members = members.to_vec();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::reset_member_snapshot(s, (owner_type, &owner_id), &members)
            })
            .await
        })
    }

    fn sync_plan<'a>(
        &'a self,
        owner: (OwnerType, &str),
        client_version: u64,
    ) -> MessageStorePortFuture<'a, SyncDirective> {
        let store = self.clone();
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            run_sqlite_blocking(store, move |s| {
                MessageStore::sync_plan(s, (owner_type, &owner_id), client_version)
            })
            .await
        })
    }
}

/// 原生 PostgreSQL 后端适配：委托给 [`PgMessageStore`] 的原生 async 方法。
impl MessageStorePort for PgMessageStore {
    fn fetch<'a>(
        &'a self,
        owner: (OwnerType, &str),
        after_seq: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailMessage>, Option<u64>)> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            PgMessageStore::fetch(self, (owner_type, &owner_id), after_seq, limit)
                .await
                .map_err(Into::into)
        })
    }

    fn fetch_before<'a>(
        &'a self,
        owner: (OwnerType, &str),
        before_seq: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailMessage>, Option<u64>)> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            PgMessageStore::fetch_before(self, (owner_type, &owner_id), before_seq, limit)
                .await
                .map_err(Into::into)
        })
    }

    fn head_seq<'a>(&'a self, owner: (OwnerType, &str)) -> MessageStorePortFuture<'a, u64> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            PgMessageStore::head_seq(self, (owner_type, &owner_id))
                .await
                .map_err(Into::into)
        })
    }

    fn seq_of<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
    ) -> MessageStorePortFuture<'a, Option<u64>> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        Box::pin(async move {
            PgMessageStore::seq_of(self, (owner_type, &owner_id), &msg_id)
                .await
                .map_err(Into::into)
        })
    }

    fn ack<'a>(
        &'a self,
        owner: (OwnerType, &str),
        user: &str,
        seq: u64,
    ) -> MessageStorePortFuture<'a, bool> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let user = user.to_owned();
        Box::pin(async move {
            PgMessageStore::ack(self, (owner_type, &owner_id), &user, seq)
                .await
                .map_err(Into::into)
        })
    }

    fn unread<'a>(
        &'a self,
        owner: (OwnerType, &str),
        user: &str,
    ) -> MessageStorePortFuture<'a, u64> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let user = user.to_owned();
        Box::pin(async move {
            PgMessageStore::unread(self, (owner_type, &owner_id), &user)
                .await
                .map_err(Into::into)
        })
    }

    fn conversations<'a>(
        &'a self,
        user: &str,
        scope: ConversationScope<'a>,
        filter: ConversationFilter,
        after: Option<&'a ConversationCursor>,
        limit: usize,
    ) -> MessageStorePortFuture<'a, ConversationPage> {
        let user = user.to_owned();
        let after = after.cloned();
        Box::pin(async move {
            PgMessageStore::conversations(self, &user, scope, filter, after.as_ref(), limit)
                .await
                .map_err(Into::into)
        })
    }

    fn conversation_prefs<'a>(
        &'a self,
        user: &str,
        conv_id: &str,
    ) -> MessageStorePortFuture<'a, ConvPrefs> {
        let user = user.to_owned();
        let conv_id = conv_id.to_owned();
        Box::pin(async move {
            PgMessageStore::conversation_prefs(self, &user, &conv_id)
                .await
                .map_err(Into::into)
        })
    }

    fn set_conversation_archived<'a>(
        &'a self,
        user: &str,
        conv_id: &str,
        archived: bool,
    ) -> MessageStorePortFuture<'a, ConvPrefs> {
        let user = user.to_owned();
        let conv_id = conv_id.to_owned();
        Box::pin(async move {
            PgMessageStore::set_archived(self, &user, &conv_id, archived)
                .await
                .map_err(Into::into)
        })
    }

    fn append<'a>(
        &'a self,
        owner: (OwnerType, &str),
        sender: &str,
        type_id: &str,
        msg_id: &str,
        payload: &str,
    ) -> MessageStorePortFuture<'a, Option<u64>> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let sender = sender.to_owned();
        let type_id = type_id.to_owned();
        let msg_id = msg_id.to_owned();
        let payload = payload.to_owned();
        Box::pin(async move {
            PgMessageStore::append(
                self,
                (owner_type, &owner_id),
                &sender,
                &type_id,
                &msg_id,
                &payload,
            )
            .await
            .map_err(Into::into)
        })
    }

    fn withdraw<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
    ) -> MessageStorePortFuture<'a, ()> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        let actor = actor.to_owned();
        Box::pin(async move {
            PgMessageStore::withdraw(self, (owner_type, &owner_id), &msg_id, &actor)
                .await
                .map_err(Into::into)
        })
    }

    fn members<'a>(&'a self, owner: (OwnerType, &str)) -> MessageStorePortFuture<'a, Vec<String>> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            PgMessageStore::members(self, (owner_type, &owner_id))
                .await
                .map_err(Into::into)
        })
    }

    fn stored_ack<'a>(
        &'a self,
        user: &str,
        device_id: &str,
        conv_id: &str,
        seq: u64,
    ) -> MessageStorePortFuture<'a, bool> {
        let user = user.to_owned();
        let device_id = device_id.to_owned();
        let conv_id = conv_id.to_owned();
        Box::pin(async move {
            PgMessageStore::stored_ack(self, &user, &device_id, &conv_id, seq)
                .await
                .map_err(Into::into)
        })
    }

    fn sync_hint<'a>(
        &'a self,
        conv_id: &str,
        user: &str,
        device_id: &str,
        cursor: u64,
    ) -> MessageStorePortFuture<'a, Option<(u64, u64, bool)>> {
        let conv_id = conv_id.to_owned();
        let user = user.to_owned();
        let device_id = device_id.to_owned();
        Box::pin(async move {
            PgMessageStore::sync_hint(self, &conv_id, &user, &device_id, cursor)
                .await
                .map_err(Into::into)
        })
    }

    fn changes<'a>(
        &'a self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailChange>, Option<u64>)> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            PgMessageStore::changes(self, (owner_type, &owner_id), since_version, limit)
                .await
                .map_err(Into::into)
        })
    }

    fn withdraw_as<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
    ) -> MessageStorePortFuture<'a, ()> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        let actor = actor.to_owned();
        Box::pin(async move {
            PgMessageStore::withdraw_as(self, (owner_type, &owner_id), &msg_id, &actor)
                .await
                .map_err(Into::into)
        })
    }

    fn withdraw_within<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
        actor: &str,
        window_ms: Option<u64>,
    ) -> MessageStorePortFuture<'a, ()> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        let actor = actor.to_owned();
        Box::pin(async move {
            PgMessageStore::withdraw_within(
                self,
                (owner_type, &owner_id),
                &msg_id,
                &actor,
                window_ms,
            )
            .await
            .map_err(Into::into)
        })
    }

    fn append_member_change<'a>(
        &'a self,
        owner: (OwnerType, &str),
        kind: &str,
        user_id: &str,
        payload: &str,
    ) -> MessageStorePortFuture<'a, u64> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let kind = kind.to_owned();
        let user_id = user_id.to_owned();
        let payload = payload.to_owned();
        Box::pin(async move {
            PgMessageStore::append_member_change(
                self,
                (owner_type, &owner_id),
                &kind,
                &user_id,
                &payload,
            )
            .await
            .map_err(Into::into)
        })
    }

    fn member_head_version<'a>(
        &'a self,
        owner: (OwnerType, &str),
    ) -> MessageStorePortFuture<'a, u64> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            PgMessageStore::member_head_version(self, (owner_type, &owner_id))
                .await
                .map_err(Into::into)
        })
    }

    fn member_changes_since<'a>(
        &'a self,
        owner: (OwnerType, &str),
        since_version: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, Vec<MemberChange>> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            PgMessageStore::member_changes_since(
                self,
                (owner_type, &owner_id),
                since_version,
                limit,
            )
            .await
            .map_err(Into::into)
        })
    }

    fn clear_local_history<'a>(
        &'a self,
        user: &str,
        conv_id: &str,
        before_seq: u64,
    ) -> MessageStorePortFuture<'a, u64> {
        let user = user.to_owned();
        let conv_id = conv_id.to_owned();
        Box::pin(async move {
            PgMessageStore::clear_local_history(self, &user, &conv_id, before_seq)
                .await
                .map_err(Into::into)
        })
    }

    fn sender_of<'a>(
        &'a self,
        owner: (OwnerType, &str),
        msg_id: &str,
    ) -> MessageStorePortFuture<'a, Option<String>> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let msg_id = msg_id.to_owned();
        Box::pin(async move {
            PgMessageStore::sender_of(self, (owner_type, &owner_id), &msg_id)
                .await
                .map_err(Into::into)
        })
    }

    fn reset_member_snapshot<'a>(
        &'a self,
        owner: (OwnerType, &str),
        members: &[String],
    ) -> MessageStorePortFuture<'a, ()> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        let members = members.to_vec();
        Box::pin(async move {
            PgMessageStore::reset_member_snapshot(self, (owner_type, &owner_id), &members)
                .await
                .map_err(Into::into)
        })
    }

    fn sync_plan<'a>(
        &'a self,
        owner: (OwnerType, &str),
        client_version: u64,
    ) -> MessageStorePortFuture<'a, SyncDirective> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            PgMessageStore::sync_plan(self, (owner_type, &owner_id), client_version)
                .await
                .map_err(Into::into)
        })
    }
}
