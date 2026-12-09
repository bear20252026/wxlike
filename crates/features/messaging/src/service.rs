//! G03 桌面聊天编排门面（features 层）。
//!
//! 组合 [`wxlike_message::MessageStore`]（本地历史库 + 会话投影/偏好 + 本机删除
//! 墓碑 + 手动未读）与 [`wxlike_message::SecretChatService`]（协商 adapter +
//! 阅后即焚内存状态机）。桥碎片 `domains/chat.inc` 在 R1 登记本 crate 依赖后可直接
//! 调用这些方法；在此之前碎片按 G09 范式自包含实现，未接通的能力显式
//! `NOT_IMPLEMENTED`，不伪造成功。
//!
//! 安全口径：`user_id`/`device_id` 由桥从认证会话注入，本门面不接受前端伪造身份。

use std::path::Path;

use wxlike_message::{
    BatchReport, ConversationCursor, ConversationFilter, ConversationPage, ConversationScope,
    EphemeralSecretStore, HistorySearchPage, JumpWindow, LocalDeleteState, LocalHistoryPage,
    LocalHistoryRow, MergeReport, MessageStore, PrefField, PurgeReport, RetentionPolicy,
    SecretChatService, SecretError, SecretPolicy, SecretSessionStatus,
};

/// features 层错误：域错误透传，参数/未接入在本层归类。
#[derive(Debug, thiserror::Error)]
pub enum FeatureError {
    #[error(transparent)]
    Message(#[from] wxlike_message::MailError),
    #[error(transparent)]
    Secret(#[from] SecretError),
    #[error("参数错误：{0}")]
    Invalid(String),
    #[error("尚未接入：{0}")]
    NotImplemented(String),
}

pub type FeatureResult<T> = Result<T, FeatureError>;

/// 桌面聊天服务：一个本地 SQLite 库 + 一个秘密聊天内存服务。
pub struct ChatService {
    store: MessageStore,
    pub secret: SecretChatService,
}

impl ChatService {
    /// 打开/创建桌面本地库（`path` 为 None 时使用内存库，仅测试用）。
    pub fn open(path: Option<&Path>) -> FeatureResult<Self> {
        let store = MessageStore::open(path.and_then(|p| p.to_str()))?;
        Ok(Self {
            store,
            secret: SecretChatService::default(),
        })
    }

    // ---- 本地历史 ----------------------------------------------------------

    pub fn history_merge(&self, rows: &[LocalHistoryRow]) -> FeatureResult<MergeReport> {
        Ok(self.store.local_history_merge(rows)?)
    }

    pub fn history_page(
        &self,
        conv_id: &str,
        before_seq: u64,
        limit: usize,
    ) -> FeatureResult<LocalHistoryPage> {
        Ok(self.store.local_history_page(conv_id, before_seq, limit)?)
    }

    pub fn history_search(
        &self,
        conv_id: Option<&str>,
        query: &str,
        after_id: Option<i64>,
        limit: usize,
    ) -> FeatureResult<HistorySearchPage> {
        Ok(self
            .store
            .local_history_search(conv_id, query, after_id, limit)?)
    }

    pub fn history_jump(
        &self,
        conv_id: &str,
        target_seq: u64,
        before: usize,
        after: usize,
    ) -> FeatureResult<JumpWindow> {
        Ok(self
            .store
            .local_history_jump(conv_id, target_seq, before, after)?)
    }

    pub fn history_retention_get(&self, conv_id: &str) -> FeatureResult<RetentionPolicy> {
        Ok(self.store.local_history_retention_get(conv_id)?)
    }

    pub fn history_retention_set(
        &self,
        conv_id: &str,
        retention_days: u64,
        max_messages: u64,
    ) -> FeatureResult<RetentionPolicy> {
        Ok(self
            .store
            .local_history_retention_set(conv_id, retention_days, max_messages)?)
    }

    pub fn history_purge(&self, now_ms: u64) -> FeatureResult<PurgeReport> {
        Ok(self.store.local_history_purge(now_ms)?)
    }

    pub fn history_clear(&self, conv_id: &str) -> FeatureResult<u64> {
        Ok(self.store.local_history_clear(conv_id)?)
    }

    pub fn history_stats(&self, conv_id: &str) -> FeatureResult<(u64, u64, u64)> {
        Ok(self.store.local_history_stats(conv_id)?)
    }

    // ---- 会话管理 ----------------------------------------------------------

    /// 会话列表（置顶→时间排序、未读派生 + 手动未读叠加、本机删除过滤）。
    /// `scope_conv_ids=None` 为审计/全量路径；桌面客户端应传其所属会话 id 集合。
    pub fn session_list(
        &self,
        user_id: &str,
        scope_conv_ids: Option<&[String]>,
        filter: ConversationFilter,
        after: Option<&ConversationCursor>,
        limit: usize,
        include_deleted: bool,
    ) -> FeatureResult<ConversationPage> {
        let scope = match scope_conv_ids {
            Some(ids) => ConversationScope::Only(ids),
            None => ConversationScope::All,
        };
        Ok(self.store.conversations_managed(
            user_id,
            scope,
            filter,
            after,
            limit,
            include_deleted,
        )?)
    }

    pub fn session_set_pref(
        &self,
        user_id: &str,
        conv_id: &str,
        field: PrefField,
        value: bool,
    ) -> FeatureResult<()> {
        self.store
            .set_conversation_pref(user_id, conv_id, field, value)?;
        Ok(())
    }

    pub fn session_mark_unread(&self, user_id: &str, conv_id: &str) -> FeatureResult<u64> {
        Ok(self.store.session_mark_unread(user_id, conv_id)?)
    }

    pub fn session_mark_read(
        &self,
        user_id: &str,
        device_id: &str,
        conv_id: &str,
        seq: u64,
    ) -> FeatureResult<bool> {
        Ok(self
            .store
            .session_mark_read(user_id, device_id, conv_id, seq)?)
    }

    pub fn session_delete_local(
        &self,
        user_id: &str,
        conv_id: &str,
    ) -> FeatureResult<LocalDeleteState> {
        Ok(self.store.session_delete_local(user_id, conv_id)?)
    }

    pub fn session_restore_local(&self, user_id: &str, conv_id: &str) -> FeatureResult<bool> {
        Ok(self.store.session_restore_local(user_id, conv_id)?)
    }

    pub fn session_list_deleted(
        &self,
        user_id: &str,
        now_ms: u64,
    ) -> FeatureResult<Vec<LocalDeleteState>> {
        Ok(self.store.session_list_deleted(user_id, now_ms)?)
    }

    pub fn session_purge_expired_deletes(&self, now_ms: u64) -> FeatureResult<u64> {
        Ok(self.store.session_purge_expired_local_deletes(now_ms)?)
    }

    pub fn session_batch_pref(
        &self,
        user_id: &str,
        conv_ids: &[String],
        field: PrefField,
        value: bool,
    ) -> FeatureResult<BatchReport> {
        Ok(self
            .store
            .session_batch_pref(user_id, conv_ids, field, value)?)
    }

    pub fn session_batch_mark_read(
        &self,
        user_id: &str,
        device_id: &str,
        conv_ids: &[String],
        seq: u64,
    ) -> FeatureResult<BatchReport> {
        Ok(self
            .store
            .session_batch_mark_read(user_id, device_id, conv_ids, seq)?)
    }

    pub fn session_batch_delete_local(
        &self,
        user_id: &str,
        conv_ids: &[String],
    ) -> FeatureResult<BatchReport> {
        Ok(self.store.session_batch_delete_local(user_id, conv_ids)?)
    }

    pub fn session_batch_restore_local(
        &self,
        user_id: &str,
        conv_ids: &[String],
    ) -> FeatureResult<BatchReport> {
        Ok(self.store.session_batch_restore_local(user_id, conv_ids)?)
    }

    // ---- 秘密聊天 ----------------------------------------------------------

    /// 启用秘密聊天：协商通道未接入时 fail-closed 返回 NotImplemented。
    pub fn secret_enable(
        &self,
        conv_id: &str,
        peer_user_id: &str,
    ) -> FeatureResult<SecretSessionStatus> {
        Ok(self.secret.enable(conv_id, peer_user_id)?)
    }

    pub fn secret_status(&self, conv_id: &str) -> FeatureResult<SecretSessionStatus> {
        Ok(self.secret.status(conv_id)?)
    }

    pub fn secret_policy(&self) -> SecretPolicy {
        SecretPolicy::default()
    }

    pub fn secret_disable(&self, conv_id: &str) -> FeatureResult<u64> {
        Ok(self.secret.disable_conv(conv_id)?)
    }

    pub fn secret_exit_clear(&self) -> u64 {
        self.secret.exit_clear()
    }

    pub fn secret_arm_burn(
        &self,
        conv_id: &str,
        msg_id: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> FeatureResult<wxlike_message::BurnEntry> {
        Ok(self.secret.burns.arm(conv_id, msg_id, ttl_ms, now_ms)?)
    }

    pub fn secret_tick(&self, now_ms: u64) -> Vec<String> {
        self.secret.tick(now_ms)
    }

    pub fn secret_ephemeral(&self) -> &EphemeralSecretStore {
        &self.secret.ephemeral
    }
}
