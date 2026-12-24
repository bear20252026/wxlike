//! 会话通知偏好与信箱未读/增量同步/已读回执。

use crate::error::Result;
use crate::Platform;

/// Messaging 门面的免打扰切片：hub 决策层查会话级通知规则。
pub trait MessagingPrefs {
    fn notification_rule(&self, user: &str, conv: &str) -> Result<Option<crate::NotificationRule>>;
}

impl MessagingPrefs for Platform {
    fn notification_rule(&self, user: &str, conv: &str) -> Result<Option<crate::NotificationRule>> {
        Platform::notification_rule(self, user, conv)
    }
}

/// Messaging 门面的信箱读切片：未读数、增量同步、已读回执与归属类型。
///
/// 四条都围绕"这个会话的信箱现在读到哪了"，调用方是 client、message、ui
/// 与 server；不需要认识平台其余面。
///
/// W1c 方向 2：`conv_unread` / `mark_conv_read` 已随平台投影端口化改为 async
/// （内部走 `MessageStorePort`）；`conv_sync` 因五层 `sync_plan` 尚未进端口，
/// 仍为同步具体句柄路径。
#[async_trait::async_trait]
pub trait MailboxRead {
    async fn conv_unread(&self, user_id: &str, conv: &str) -> Result<crate::UnreadView>;
    fn conv_sync(&self, user_id: &str, conv: &str, client_version: u64) -> Result<crate::SyncView>;
    async fn mark_conv_read(
        &self,
        user_id: &str,
        conv: &str,
        upto: Option<u64>,
    ) -> Result<crate::UnreadView>;
    fn owner_kind_of(&self, conv: &str) -> Result<wxlike_message::OwnerType>;

    /// 设置会话归属类型（server 关系挂载在群创建后回填 owner_kind）。
    fn set_owner_kind(&self, conv: &str, kind: wxlike_message::OwnerType) -> Result<()>;
}

#[async_trait::async_trait]
impl MailboxRead for Platform {
    async fn conv_unread(&self, user_id: &str, conv: &str) -> Result<crate::UnreadView> {
        Platform::conv_unread(self, user_id, conv).await
    }

    fn conv_sync(&self, user_id: &str, conv: &str, client_version: u64) -> Result<crate::SyncView> {
        Platform::conv_sync(self, user_id, conv, client_version)
    }

    async fn mark_conv_read(
        &self,
        user_id: &str,
        conv: &str,
        upto: Option<u64>,
    ) -> Result<crate::UnreadView> {
        Platform::mark_conv_read(self, user_id, conv, upto).await
    }

    fn owner_kind_of(&self, conv: &str) -> Result<wxlike_message::OwnerType> {
        Platform::owner_kind_of(self, conv)
    }

    fn set_owner_kind(&self, conv: &str, kind: wxlike_message::OwnerType) -> Result<()> {
        Platform::set_owner_kind(self, conv, kind)
    }
}
