//! hub 归档写端口（#684 Stage 3B-3a 写侧闭环）。
//!
//! 内容帧归档正文、撤回裁决、重放冲突校验与回执归属校验所需的归档操作后端中立化。
//!
//! * SQLite 部署：`MqHubOptions.archive_writer = None`，hub 继续走
//!   [`super::model::MqHubOptions::storage`] 的具体 `wxlike_core::Store` 同步路径，
//!   既有测试与行为零回归；
//! * PostgreSQL 部署：server 组合根注入 `PgHistoryArchive` 适配器（M037
//!   `history_archive_*` 表，多实例共享同一连接池），hub 归档写/撤回/重放/回执
//!   全部经本端口，不再把节点本地 SQLite 当作归档正文真相。
//!
//! 端口只覆盖 hub 归档正文链路。`delivery_outbox`（`ensure_deliveries` /
//! `pending_deliveries` / `mark_delivered` 与后台 patrol）仍由 legacy `storage`
//! 承担；PG 模式下 hub 不注入 `storage`（`None`），这些节点本地 outbox 操作优雅
//! 停用，持久投递由 `mailbox` 端口（`MessageStorePort`）负责。

use async_trait::async_trait;
use wxlike_core::Envelope;

/// hub 归档正文写/裁决端口（后端无关，`Send + Sync` 以便放进 `Arc` 跨任务共享）。
#[async_trait]
pub trait ArchiveWritePort: Send + Sync + 'static {
    /// 归档一帧。`Ok(None)` 表示 `msg_id` 已存在（部分唯一索引胜者，重复投递），
    /// 调用方应随后做重放冲突校验。
    async fn append_archive(&self, env: &Envelope, sealed: bool) -> anyhow::Result<Option<i64>>;

    /// 按 `msg_id` 取归档信封（重放冲突完整比较 / 回执归属与作者校验）。
    async fn archive_message_by_id(&self, msg_id: &[u8]) -> anyhow::Result<Option<Envelope>>;

    /// 撤回归档：仅当 `by_sender` 是该 `conv_id` 内消息作者且该行尚未撤回时命中，
    /// 返回是否实际撤回（对齐 `wxlike_core::Store::withdraw` 的 WHERE 绑定）。
    async fn withdraw_archive(
        &self,
        msg_id: &[u8],
        conv_id: &str,
        by_sender: &str,
    ) -> anyhow::Result<bool>;
}
