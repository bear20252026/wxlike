//! 服务端运行期的消息信箱后端端口（issue #571 方向 2 后续阶段，第一小步）。
//!
//! # 为什么需要这个端口
//!
//! SQLite 实现 [`crate::MessageStore`] 是同步具体类型（rusqlite），原生 PG 实现
//! [`crate::PgMessageStore`] 是 sqlx 异步类型；`server` 装配层需要按部署环境
//! （`WXLIKE_STORAGE` / `WXLIKE_PG_URL`）在两者间选择，并让 history 读路径只依赖
//! 一个对象安全的 trait。本模块只收口**两端都已实现的读 / 游标核心**
//! （`fetch` / `fetch_before` / `head_seq` / `seq_of` / `ack` / `unread`）。
//! 写入（`append` / `withdraw` / `changes` / 成员同步等）随 PG 仓储补齐与方向 1 的
//! `crates/net` hub 端口化在后续 PR 扩展，本 PR 不提前承诺签名。
//!
//! # 错误归一
//!
//! 统一为 [`MessageStorePortError`]：SQLite 的 [`crate::MailError`] 与 PG 的
//! [`crate::PgMessageError`] 都归一到它，服务端装配 / handler 不必区分具体后端错误。
//!
//! # 异步与对象安全（不新增依赖）
//!
//! 端口方法返回 [`std::pin::Pin`] 包裹的 `Box<dyn Future + Send>`，因此
//! `Arc<dyn MessageStorePort>` 对象安全，且**不依赖 `async-trait` 宏**：
//! `crates/message/Cargo.toml` 不新增直接依赖，避免共享 crate 的 manifest 变更连带
//! 要求同步 `ui/src-tauri/Cargo.lock`（方向 1 禁区，其独立 lock 经 `wxlike-server`
//! path 依赖本 crate）。PG 实现是原生 async sqlx，**不包 `spawn_blocking`**；
//! SQLite 适配器在 async 块内直接调用同步 rusqlite（与既有 server handler 在 async
//! 上下文同步调用的口径一致，`MessageStore` 内部用 `Mutex<Connection>` 串行化，调用不跨
//! `.await` 持锁）。

use std::future::Future;
use std::pin::Pin;

use crate::model::{MailMessage, OwnerType};
use crate::{MailError, MessageStore, PgMessageError, PgMessageStore};

/// 跨后端统一的信箱端口错误。
#[derive(Debug, thiserror::Error)]
pub enum MessageStorePortError {
    /// SQLite 信箱错误（`wxlike-message` 既有 [`MailError`]）。
    #[error("sqlite message store: {0}")]
    Sqlite(#[from] MailError),
    /// 原生 PostgreSQL 信箱错误（sqlx / 通道校验 / 属主缺失）。
    #[error("postgres message store: {0}")]
    Postgres(#[from] PgMessageError),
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
}

/// SQLite 后端适配：把端口方法委托给同步 [`MessageStore`]。
impl MessageStorePort for MessageStore {
    fn fetch<'a>(
        &'a self,
        owner: (OwnerType, &str),
        after_seq: u64,
        limit: usize,
    ) -> MessageStorePortFuture<'a, (Vec<MailMessage>, Option<u64>)> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            MessageStore::fetch(self, (owner_type, &owner_id), after_seq, limit).map_err(Into::into)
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
            MessageStore::fetch_before(self, (owner_type, &owner_id), before_seq, limit)
                .map_err(Into::into)
        })
    }

    fn head_seq<'a>(&'a self, owner: (OwnerType, &str)) -> MessageStorePortFuture<'a, u64> {
        let owner_type = owner.0;
        let owner_id = owner.1.to_owned();
        Box::pin(async move {
            MessageStore::head_seq(self, (owner_type, &owner_id)).map_err(Into::into)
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
            MessageStore::seq_of(self, (owner_type, &owner_id), &msg_id).map_err(Into::into)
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
            MessageStore::ack(self, (owner_type, &owner_id), &user, seq).map_err(Into::into)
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
            MessageStore::unread(self, (owner_type, &owner_id), &user).map_err(Into::into)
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
}
