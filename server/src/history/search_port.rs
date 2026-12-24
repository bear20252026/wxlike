//! 全局消息搜索的后端中立端口（#684 Stage 3B-3g）。
//!
//! `GET /api/search/messages` 只依赖本端口产出的候选 `(conv_id, seq, sender)`；
//! 权威正文、撤回、TTL 与可见性复核仍在 handler 经 [`crate::history::HistoryArchivePort`]
//! 完成，搜索索引/投影永远不是真相。两个后端实现显式隔离：
//!
//! * SQLite：[`TantivyMessageSearch`] 包节点本地 Tantivy `SearchIndex`（写侧
//!   `SearchIndexer` 挂在 SQLite `wxlike_core::Store` 的 AppendListener），候选再由
//!   handler 做撤回/TTL/可见性裁决——既有 SQLite 路径零回归；
//! * PostgreSQL：[`PgArchiveMessageSearch`] 走 M039 `history_archive_messages.search_text`
//!   原生 ILIKE 投影（[`wxlike_message::PgHistoryArchive::search_messages`]），跨实例共享，
//!   不依赖节点本地 `wxlike_core::Store`，也不建立/挂载节点本地 Tantivy 索引冒充跨实例搜索。
//!
//! 组合根（`crate::stack`）按 `MessageBackend` 显式选择实现；PG 模式不会静默回退到
//! 本地 Tantivy。

use std::sync::Arc;

use async_trait::async_trait;
use wxlike_message::PgHistoryArchive;
use wxlike_search::SearchIndex;

/// 搜索候选（与 `wxlike_search::SearchHit` 同形，后端中立）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageSearchCandidate {
    /// 会话 id（handler 会再次校验该会话在授权集合内）。
    pub conv_id: String,
    /// 会话内 seq（用于 `message_at` 权威取正文）。
    pub seq: i64,
    /// 发送者 id。
    pub sender: String,
}

/// 全局消息搜索端口：只产出候选，不做最终渲染/裁决。
#[async_trait]
pub trait MessageSearchPort: Send + Sync {
    /// 在授权会话集合 `conv_ids` 内搜索 `needle`，最多返回 `limit` 条候选。
    ///
    /// 实现必须 fail-closed：空 `conv_ids` / 空 `needle` 返回空集，不得做全库扫描。
    async fn search_candidates(
        &self,
        needle: &str,
        conv_ids: &[String],
        limit: usize,
    ) -> anyhow::Result<Vec<MessageSearchCandidate>>;
}

/// SQLite 后端：节点本地 Tantivy 索引（既有行为，零回归）。
///
/// 仅在 `MessageBackend::Sqlite` 下由组合根构造；PG 模式不得实例化本类型作为
/// 消息搜索必需路径。
pub struct TantivyMessageSearch {
    index: Arc<SearchIndex>,
}

impl TantivyMessageSearch {
    /// 用已打开的 Tantivy 搜索索引构造。
    pub fn new(index: Arc<SearchIndex>) -> Self {
        Self { index }
    }
}

#[async_trait]
impl MessageSearchPort for TantivyMessageSearch {
    async fn search_candidates(
        &self,
        needle: &str,
        conv_ids: &[String],
        limit: usize,
    ) -> anyhow::Result<Vec<MessageSearchCandidate>> {
        // SearchIndex::search 是同步 Tantivy 查询；与改造前 handler 内直接调用一致，
        // 不额外引入 block_on/独立 runtime。
        let hits = self.index.search(needle, conv_ids, limit)?;
        Ok(hits
            .into_iter()
            .map(|hit| MessageSearchCandidate {
                conv_id: hit.conv_id,
                seq: hit.seq,
                sender: hit.sender,
            })
            .collect())
    }
}

/// PostgreSQL 后端：M039 归档表原生 ILIKE 投影（跨实例，无本地 Tantivy）。
pub struct PgArchiveMessageSearch {
    archive: Arc<PgHistoryArchive>,
}

impl PgArchiveMessageSearch {
    /// 用共享的 PG 归档仓储构造（与 `PgHistoryArchiveAdapter` 共用同一连接池）。
    pub fn new(archive: Arc<PgHistoryArchive>) -> Self {
        Self { archive }
    }
}

#[async_trait]
impl MessageSearchPort for PgArchiveMessageSearch {
    async fn search_candidates(
        &self,
        needle: &str,
        conv_ids: &[String],
        limit: usize,
    ) -> anyhow::Result<Vec<MessageSearchCandidate>> {
        let hits = self
            .archive
            .search_messages(needle, conv_ids, limit)
            .await?;
        Ok(hits
            .into_iter()
            .map(|hit| MessageSearchCandidate {
                conv_id: hit.conv_id,
                seq: hit.seq,
                sender: hit.sender,
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SQLite/Tantivy 适配层在空授权集下必须 fail-closed 返回空（静态保证既有路径
    /// 仍可构造、契约不变；真实 Tantivy 命中由既有 server/core 测试覆盖）。
    #[tokio::test]
    async fn tantivy_search_empty_conv_filter_is_empty() {
        let index = SearchIndex::in_memory().expect("in-memory tantivy index");
        let search = TantivyMessageSearch::new(Arc::new(index));
        let hits = search
            .search_candidates("needle", &[], 10)
            .await
            .expect("empty filter short-circuits");
        assert!(hits.is_empty());
    }
}
