//! 历史归档读取的后端无关端口（#684 Stage 3B-3a）。
//!
//! `server/src/history/` 与 `server/src/history_archive.rs` 此前直接依赖节点本地
//! SQLite [`wxlike_core::Store`]；PG 模式下多实例各自持有本地库，跨实例读不到归档
//! 正文。本模块把 history 实际用到的归档能力收敛为 [`HistoryArchivePort`]：
//!
//! * SQLite 后端：[`SqliteHistoryArchive`] 包一层 `Arc<Store>`，同步 rusqlite 调用经
//!   `tokio::task::spawn_blocking` 卸到阻塞池（与 `wxlike_message` SQLite 端口适配器
//!   同款），SQLite 既有测试/路径零回归；
//! * PG 后端：[`PgHistoryArchiveAdapter`] 委托 `wxlike_message::PgHistoryArchive`
//!   （纯 async sqlx，无 block_on / 独立 runtime / spawn_blocking）。
//!
//! 端口只覆盖 history 读路径需要的能力；hub 写侧、搜索索引、收藏等仍直接使用
//! `wxlike_core::Store`，不在本切片扩大范围删除 `core::Store`。

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use wxlike_core::store::{Conversation, Store, StoredMessage};
use wxlike_core::Envelope;
use wxlike_message::PgHistoryArchive;
use wxlike_net::ArchiveWritePort;

/// history 读路径需要的归档正文/会话查询能力（后端无关）。
#[async_trait]
pub trait HistoryArchivePort: Send + Sync {
    /// 按 msg_id 批量取归档正文（键为原始 16 字节 msg_id）。
    async fn bodies_by_msg_ids(
        &self,
        ids: &[Vec<u8>],
    ) -> anyhow::Result<HashMap<Vec<u8>, StoredMessage>>;

    /// 会话内 keyset 分页：`seq < before_seq`（0=无界），升序返回 + 下一页最老 seq。
    async fn page_messages(
        &self,
        conv_id: &str,
        before_seq: i64,
        limit: usize,
    ) -> anyhow::Result<(Vec<StoredMessage>, Option<i64>)>;

    /// 按 msg_id 取单条归档消息（回放/撤回鉴权用）。
    async fn message_by_id(&self, msg_id: &[u8]) -> anyhow::Result<Option<StoredMessage>>;

    /// 按 `(conv_id, seq)` 取单条消息（搜索命中回查权威正文）。
    async fn message_at(&self, conv_id: &str, seq: i64) -> anyhow::Result<Option<StoredMessage>>;

    /// 撤回状态查询（搜索可见性裁决以归档为准，不信索引）。
    async fn is_withdrawn_by_seq(&self, conv_id: &str, seq: i64) -> anyhow::Result<bool>;

    /// 列出全部归档会话（`allowed_convs` 直聊可见性用）。
    async fn list_conversations(&self) -> anyhow::Result<Vec<Conversation>>;
}

/// SQLite 后端适配器：把 `wxlike_core::Store` 的同步调用卸到阻塞池。
pub struct SqliteHistoryArchive {
    store: Arc<Store>,
}

impl SqliteHistoryArchive {
    pub fn new(store: Arc<Store>) -> Self {
        Self { store }
    }
}

#[async_trait]
impl HistoryArchivePort for SqliteHistoryArchive {
    async fn bodies_by_msg_ids(
        &self,
        ids: &[Vec<u8>],
    ) -> anyhow::Result<HashMap<Vec<u8>, StoredMessage>> {
        let store = self.store.clone();
        let ids = ids.to_vec();
        tokio::task::spawn_blocking(move || store.by_msg_ids(&ids))
            .await
            .map_err(|e| anyhow::anyhow!("history archive blocking task panicked: {e}"))?
    }

    async fn page_messages(
        &self,
        conv_id: &str,
        before_seq: i64,
        limit: usize,
    ) -> anyhow::Result<(Vec<StoredMessage>, Option<i64>)> {
        let store = self.store.clone();
        let conv_id = conv_id.to_string();
        tokio::task::spawn_blocking(move || store.page_messages(&conv_id, before_seq, limit))
            .await
            .map_err(|e| anyhow::anyhow!("history archive blocking task panicked: {e}"))?
    }

    async fn message_by_id(&self, msg_id: &[u8]) -> anyhow::Result<Option<StoredMessage>> {
        let store = self.store.clone();
        let id: [u8; 16] = msg_id
            .try_into()
            .map_err(|_| anyhow::anyhow!("invalid msg_id length: expected 16 bytes"))?;
        tokio::task::spawn_blocking(move || store.message_by_id(&id))
            .await
            .map_err(|e| anyhow::anyhow!("history archive blocking task panicked: {e}"))?
    }

    async fn message_at(&self, conv_id: &str, seq: i64) -> anyhow::Result<Option<StoredMessage>> {
        let store = self.store.clone();
        let conv_id = conv_id.to_string();
        tokio::task::spawn_blocking(move || store.message_at(&conv_id, seq))
            .await
            .map_err(|e| anyhow::anyhow!("history archive blocking task panicked: {e}"))?
    }

    async fn is_withdrawn_by_seq(&self, conv_id: &str, seq: i64) -> anyhow::Result<bool> {
        let store = self.store.clone();
        let conv_id = conv_id.to_string();
        tokio::task::spawn_blocking(move || store.is_withdrawn_by_seq(&conv_id, seq))
            .await
            .map_err(|e| anyhow::anyhow!("history archive blocking task panicked: {e}"))?
    }

    async fn list_conversations(&self) -> anyhow::Result<Vec<Conversation>> {
        let store = self.store.clone();
        tokio::task::spawn_blocking(move || store.list_conversations())
            .await
            .map_err(|e| anyhow::anyhow!("history archive blocking task panicked: {e}"))?
    }
}

/// PG 后端适配器：委托纯 async sqlx 的 [`PgHistoryArchive`]。
pub struct PgHistoryArchiveAdapter {
    inner: Arc<PgHistoryArchive>,
}

impl PgHistoryArchiveAdapter {
    pub fn new(inner: Arc<PgHistoryArchive>) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl HistoryArchivePort for PgHistoryArchiveAdapter {
    async fn bodies_by_msg_ids(
        &self,
        ids: &[Vec<u8>],
    ) -> anyhow::Result<HashMap<Vec<u8>, StoredMessage>> {
        Ok(self.inner.bodies_by_msg_ids(ids).await?)
    }

    async fn page_messages(
        &self,
        conv_id: &str,
        before_seq: i64,
        limit: usize,
    ) -> anyhow::Result<(Vec<StoredMessage>, Option<i64>)> {
        Ok(self.inner.page_messages(conv_id, before_seq, limit).await?)
    }

    async fn message_by_id(&self, msg_id: &[u8]) -> anyhow::Result<Option<StoredMessage>> {
        Ok(self.inner.message_by_id(msg_id).await?)
    }

    async fn message_at(&self, conv_id: &str, seq: i64) -> anyhow::Result<Option<StoredMessage>> {
        Ok(self.inner.message_at(conv_id, seq).await?)
    }

    async fn is_withdrawn_by_seq(&self, conv_id: &str, seq: i64) -> anyhow::Result<bool> {
        Ok(self.inner.is_withdrawn_by_seq(conv_id, seq).await?)
    }

    async fn list_conversations(&self) -> anyhow::Result<Vec<Conversation>> {
        Ok(self.inner.list_conversations().await?)
    }
}

/// hub 写侧端口（#684 3B-3a 写侧闭环）：与 [`HistoryArchivePort`] 读适配器
/// 共用同一个 `Arc<PgHistoryArchive>` / PG 连接池，保证 hub 写入与 history 读取
/// 落在同一 M037 表与同一后端口径。PG 模式下 `server::stack::build_hub` 把本适配器
/// 作为 `Arc<dyn ArchiveWritePort>` 注入 `MqHubOptions.archive_writer`，hub 内容帧
/// 写/撤回/重放/回执不再写节点本地 SQLite。
#[async_trait]
impl ArchiveWritePort for PgHistoryArchiveAdapter {
    async fn append_archive(&self, env: &Envelope, sealed: bool) -> anyhow::Result<Option<i64>> {
        Ok(self.inner.append(env, sealed).await?)
    }

    async fn archive_message_by_id(&self, msg_id: &[u8]) -> anyhow::Result<Option<Envelope>> {
        Ok(self
            .inner
            .message_by_id(msg_id)
            .await?
            .map(|stored| stored.envelope))
    }

    async fn withdraw_archive(
        &self,
        msg_id: &[u8],
        conv_id: &str,
        by_sender: &str,
    ) -> anyhow::Result<bool> {
        Ok(self.inner.withdraw(msg_id, conv_id, by_sender).await?)
    }
}
