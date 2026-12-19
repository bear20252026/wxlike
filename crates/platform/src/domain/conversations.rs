//! 会话级个人偏好（P0 会话归档）。
//!
//! 归档是**按用户维度**存储的：底层 `conversation_pref` 以 `(user_id, conv_id)`
//! 为主键，同一会话的不同成员各自归档、互不影响。归档只改变会话列表的默认
//! 可见性（默认列表排除、`?archived=1` 只看归档、`?include_archived=1` 全量），
//! **不**触碰 `read_cursor` / 未读计数语义——归档不是已读，也不是删除。
//!
//! 存储复用 `wxlike-message` 已有的 per-user 会话偏好表（`conversation_pref`
//! 的 `archived` 列），本模块只负责鉴权与平台层响应形状，不新增表、不写 SQL。

use serde::Serialize;
use wxlike_message::MessageStorePortError;

use crate::error::{PlatformError, Result};
use crate::Platform;

/// `POST /api/conv/{conv}/archive` 的成功响应。只回显客户端需要的最小字段，
/// 不把底层 `ConvPrefs` 的 pinned/muted/hidden 一并透出。
#[derive(Debug, Clone, Serialize)]
pub struct ArchiveReply {
    pub conv_id: String,
    pub archived: bool,
    /// 偏好版本号：重复写相同值不递增，供客户端做跨设备同步去重。
    pub version: u64,
}

impl Platform {
    /// 设置当前用户在某个会话上的归档标记。
    ///
    /// 鉴权：调用者必须是会话成员（[`Platform::assert_conv_participant`]，
    /// fail-closed），非成员一律 403，且不区分"会话不存在"与"无权访问"，
    /// 避免把 conv_id 当成存在性探针。
    ///
    /// 存储层在会话投影缺失（会话从未产生过消息/镜像）时返回
    /// `MailError::BadOwner`，这里映射为 404：对调用者而言"该会话在服务端
    /// 没有可归档的投影"与"不存在"同形，不泄露底层存储细节。
    pub(crate) async fn set_conv_archived(
        &self,
        user_id: &str,
        conv_id: &str,
        archived: bool,
    ) -> Result<ArchiveReply> {
        // ADR-28：鉴权读库走 blocking pool，不在 tokio worker 上同步 acquire。
        self.assert_conv_participant_async(user_id, conv_id).await?;
        let port = self
            .message_port()
            .ok_or_else(|| PlatformError::Unavailable("message store"))?;
        let prefs = port
            .set_conversation_archived(user_id, conv_id, archived)
            .await
            .map_err(|e| match e {
                // `BadOwner(String)` 是元组变体（见 crates/message/src/model.rs），
                // 投影缺失/属主不符统一映射为 404，不回传内部 conv 串。
                MessageStorePortError::Sqlite(wxlike_message::MailError::BadOwner(_))
                | MessageStorePortError::Postgres(wxlike_message::PgMessageError::BadOwner(_)) => {
                    PlatformError::NotFound
                }
                other => PlatformError::from(other),
            })?;
        Ok(ArchiveReply {
            conv_id: conv_id.to_string(),
            archived: prefs.archived,
            version: prefs.version,
        })
    }
}
