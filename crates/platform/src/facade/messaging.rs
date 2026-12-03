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
pub trait MailboxRead {
    fn conv_unread(&self, user_id: &str, conv: &str) -> Result<crate::UnreadView>;
    fn conv_sync(&self, user_id: &str, conv: &str, client_version: u64) -> Result<crate::SyncView>;
    fn mark_conv_read(
        &self,
        user_id: &str,
        conv: &str,
        upto: Option<u64>,
    ) -> Result<crate::UnreadView>;
    fn owner_kind_of(&self, conv: &str) -> Result<wxlike_message::OwnerType>;
}

impl MailboxRead for Platform {
    fn conv_unread(&self, user_id: &str, conv: &str) -> Result<crate::UnreadView> {
        Platform::conv_unread(self, user_id, conv)
    }

    fn conv_sync(&self, user_id: &str, conv: &str, client_version: u64) -> Result<crate::SyncView> {
        Platform::conv_sync(self, user_id, conv, client_version)
    }

    fn mark_conv_read(
        &self,
        user_id: &str,
        conv: &str,
        upto: Option<u64>,
    ) -> Result<crate::UnreadView> {
        Platform::mark_conv_read(self, user_id, conv, upto)
    }

    fn owner_kind_of(&self, conv: &str) -> Result<wxlike_message::OwnerType> {
        Platform::owner_kind_of(self, conv)
    }
}
