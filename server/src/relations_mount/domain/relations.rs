//! P3 关系增强（合同 §3.2 / ADR-24）：拉黑、陌生人消息请求箱、星标/标签/分组。
//!
//! 不变式 9：**陌生人单聊必经 message_requests 流程**——非好友首条消息不产生
//! 会话，落请求箱；接受后发送方获得直发许可；拒绝即封该请求。是否允许陌生
//! 人发起是用户配置（`user_settings.allow_strangers`，默认允许），但流程本身
//! 必须存在、不可绕过。
//!
//! 拉黑是前置闸门：被拉黑者的好友申请与陌生人请求都直接拒绝（hub 侧的投递
//! 收件过滤随 P3-8 信箱接线落地，那里复用 `is_blocked`）。
//!
//! **领域层**：本模块只含业务规则与类型，SQL 一律走 [`crate::relations_mount::repo::relations`]。

use crate::relations_mount::repo::relations::{
    accepted_request, allow_strangers, blocked, blocked_ids, decide_request, delete_block,
    insert_block, message_gate, patch_friend_meta, requests_in, requests_out, set_allow_strangers,
    shared_group_ids, upsert_request, user_exists,
};
use serde::{Deserialize, Serialize};
use wxlike_platform::error::{PlatformError, Result};
use wxlike_platform::validate;

// 注：`From<wxlike_relations::RelError> for PlatformError` 定义在 platform
// crate（`crates/platform/src/error.rs`），因为 `PlatformError` 是 platform 类型，
// 不能在 server crate 为外 crate 类型实现 orphan trait。server 侧 `?` 转换
// 经该 impl 全局生效。

// ---------------------------------------------------------------------------
// blocklist
// ---------------------------------------------------------------------------

impl crate::relations_mount::RelationsService {
    pub(crate) async fn block_user(&self, user: &str, target: &str) -> Result<()> {
        let (user, target) = (validate::id(user)?, validate::id(target)?);
        if user == target {
            return Err(PlatformError::BadInput("cannot block yourself"));
        }
        let exists = {
            let c = self.db().acquire();
            user_exists(&c, target).await?
        };
        if !exists {
            return Err(PlatformError::NotFound);
        }
        let c = self.db().acquire();
        insert_block(&c, user, target, wxlike_core::types::now_ms() as i64).await?;
        Ok(())
    }

    pub(crate) async fn unblock_user(&self, user: &str, target: &str) -> Result<()> {
        let (user, target) = (validate::id(user)?, validate::id(target)?);
        let changed = {
            let c = self.db().acquire();
            delete_block(&c, user, target).await?
        };
        wxlike_platform::db::ensure_updated(changed)?;
        Ok(())
    }

    pub(crate) async fn blocked_list(&self, user: &str) -> Result<Vec<String>> {
        let c = self.db().acquire();
        blocked_ids(&c, user).await
    }

    /// 拉黑判定（好友申请闸门 + 陌生人请求闸门 + P3-8 hub 收件过滤复用）。
    pub(crate) async fn is_blocked(&self, user: &str, by: &str) -> Result<bool> {
        let c = self.db().acquire();
        blocked(&c, user, by).await
    }
}

// ---------------------------------------------------------------------------
// 陌生人消息请求箱（ADR-24 / 不变式 9）
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StrangerRequest {
    pub id: String,
    pub from_uid: String,
    pub to_uid: String,
    pub text: String,
    pub status: String,
    pub created_at: i64,
}

const MAX_STRANGER_TEXT: usize = 500;

// #684 3B-2f：免打扰级别白名单 `MUTE_LEVELS` 的唯一消费方是 platform 通知偏好
// 校验，已移至 `wxlike_platform::domain::notification::MUTE_LEVELS` 单一来源。

impl crate::relations_mount::RelationsService {
    /// 陌生人首条消息：非好友、未拉黑、对方允许 → 请求箱。已好友直接放行
    /// （调用方返回 Accepted 语义）；重复 pending 请求幂等更新文本。
    pub(crate) async fn send_stranger_message(
        &self,
        from: &str,
        to: &str,
        text: &str,
    ) -> std::result::Result<StrangerState, PlatformError> {
        let (from, to) = (validate::id(from)?, validate::id(to)?);
        if from == to {
            return Err(PlatformError::BadInput("cannot message yourself"));
        }
        if text.len() > MAX_STRANGER_TEXT {
            return Err(PlatformError::BadInput("text too long"));
        }
        if self.are_friends(from, to).await? {
            return Ok(StrangerState::AlreadyFriends);
        }
        if self.is_blocked(from, to).await? {
            return Err(PlatformError::Forbidden);
        }
        if !self.allow_strangers(to).await? {
            return Err(PlatformError::Forbidden);
        }
        let c = self.db().acquire();
        // 幂等：同 from→to 已有 pending 则更新文本与时间
        upsert_request(
            &c,
            &wxlike_platform::auth::random_hex(8),
            from,
            to,
            text,
            wxlike_core::types::now_ms() as i64,
        )
        .await?;
        Ok(StrangerState::Queued)
    }

    pub(crate) async fn stranger_requests_in(&self, user: &str) -> Result<Vec<StrangerRequest>> {
        let c = self.db().acquire();
        requests_in(&c, user).await
    }

    pub(crate) async fn stranger_requests_out(&self, user: &str) -> Result<Vec<StrangerRequest>> {
        let c = self.db().acquire();
        requests_out(&c, user).await
    }

    /// 接受：状态置 accepted，发送方从此可直发（会话许可，不是好友）。
    pub(crate) async fn accept_stranger_request(&self, user: &str, id: &str) -> Result<()> {
        self.decide_stranger_request(user, id, "accepted").await
    }

    /// 拒绝：状态置 declined（该请求关闭；不等于拉黑，可再申请新请求）。
    pub(crate) async fn decline_stranger_request(&self, user: &str, id: &str) -> Result<()> {
        self.decide_stranger_request(user, id, "declined").await
    }

    async fn decide_stranger_request(&self, user: &str, id: &str, status: &str) -> Result<()> {
        let id = validate::id(id)?;
        let changed = {
            let c = self.db().acquire();
            decide_request(&c, user, id, status).await?
        };
        wxlike_platform::db::ensure_updated(changed)?;
        Ok(())
    }

    /// 直发许可：好友，或曾接受过来自 `from` 的请求（接受→正常会话语义）。
    pub(crate) async fn stranger_accepted(&self, from: &str, to: &str) -> Result<bool> {
        let c = self.db().acquire();
        accepted_request(&c, from, to).await
    }

    // ---- 用户设置（是否允许陌生人发起） ----

    pub(crate) async fn allow_strangers(&self, user: &str) -> Result<bool> {
        let c = self.db().acquire();
        Ok(allow_strangers(&c, user)
            .await?
            .map(|v| v != 0)
            .unwrap_or(true))
    }

    pub(crate) async fn set_allow_strangers(&self, user: &str, allow: bool) -> Result<()> {
        let c = self.db().acquire();
        set_allow_strangers(&c, user, allow).await
    }

    // ---- 星标 / 标签 / 分组（friends 表的成员私有元数据） ----

    pub(crate) async fn patch_friend_meta(
        &self,
        user: &str,
        friend: &str,
        starred: Option<bool>,
        tags: Option<Vec<String>>,
        group: Option<String>,
    ) -> Result<()> {
        let friend = validate::id(friend)?;
        if tags.as_ref().is_some_and(|t| t.len() > 16) {
            return Err(PlatformError::BadInput("too many tags"));
        }
        if group.as_ref().is_some_and(|g| g.chars().count() > 32) {
            return Err(PlatformError::BadInput("group name too long"));
        }
        let tags_json = tags.as_ref().map(serde_json::to_string).transpose()?;
        let c = self.db().acquire();
        let changed = patch_friend_meta(
            &c,
            user,
            friend,
            starred.map(|s| s as i64),
            tags_json,
            group,
        )
        .await?;
        wxlike_platform::db::ensure_updated(changed)?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StrangerState {
    Queued,
    AlreadyFriends,
}

// ---------------------------------------------------------------------------
// HTTP handlers
// ---------------------------------------------------------------------------
// ---------------------------------------------------------------------------
// 跨域只读闸门（G02-02）：聊天/搜索不许自己查 friends / blocks / group_members
// ---------------------------------------------------------------------------

impl crate::relations_mount::RelationsService {
    /// 这条消息能不能发。`Blocked` 不告诉调用方是哪一侧拉黑的。
    pub(crate) async fn may_message(
        &self,
        from: &str,
        to: &str,
    ) -> Result<wxlike_relations::port::MessageGate> {
        let c = self.db().acquire();
        message_gate(&c, from, to).await
    }

    /// 两人共同的群 id（交集查询，非成员拿不到任何行）。
    pub(crate) async fn shared_group_ids(&self, a: &str, b: &str) -> Result<Vec<String>> {
        let c = self.db().acquire();
        shared_group_ids(&c, a, b).await
    }
}
