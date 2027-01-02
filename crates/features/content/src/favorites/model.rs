//! favorites-v1 领域模型与端口。
//!
//! 三类资源共存于一张 `favorites` 表，靠 `source_kind` 区分：
//! * `message` —— 消息收藏**快照**：源消息 recall/删除后副本仍在（`source_id=''`）；
//! * `object`  —— 对象收藏**引用**：同一 (user, kind, source_id) 唯一，源删除时
//!   由 [`crate::favorites::Favorites::revoke_object`] 同事务撤权（revoked=1、正文清空）。
//!
//! 笔记走乐观锁版本；表情包走许可白名单 + 每用户安装序。

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// 收藏来源种类。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FavoriteKind {
    /// 消息快照（源删不撤）。
    Message,
    /// 内容对象引用（源删即撤权）。
    Object,
}

impl FavoriteKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FavoriteKind::Message => "message",
            FavoriteKind::Object => "object",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "message" => Some(FavoriteKind::Message),
            "object" => Some(FavoriteKind::Object),
            _ => None,
        }
    }
}

/// 一条收藏记录（对外投影；撤权对象正文为空串但仍占位，列表序不跳号）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FavoriteRecord {
    pub id: String,
    pub user_id: String,
    pub source_kind: String,
    pub source_conv: String,
    pub source_msg_id: String,
    pub source_id: String,
    pub kind: String,
    pub text: String,
    pub media_id: String,
    pub sender: String,
    pub sent_at_ms: i64,
    pub snapshot_label: String,
    pub sort_order: i64,
    pub revoked: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 消息收藏入参。`source_conv/source_msg_id` 是回查键；其余快照字段**不可信**，
/// 服务端必须经 [`MessageAuthority`] 回查权威消息后落库（#654 HIGH 8）。
#[derive(Clone, Debug, Deserialize)]
pub struct MessageFavoriteInput {
    pub source_conv: String,
    pub source_msg_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub media_id: String,
    #[serde(default)]
    pub sender: String,
    #[serde(default)]
    pub sent_at_ms: i64,
    #[serde(default)]
    pub snapshot_label: String,
}

/// 权威消息快照（由服务端消息域回查得到，绝不取自客户端请求体）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthoritativeMessage {
    pub kind: String,
    pub text: String,
    pub media_id: String,
    pub sender: String,
    pub sent_at_ms: i64,
}

/// 消息权威端口的**基础设施故障**（仓储/依赖不可用）。
///
/// 与"查无此消息 / 非会话成员 / 已撤回 / 已过期"等业务不可见（`Ok(None)` → 404）
/// 严格区分：故障必须由服务层映射为 HTTP 500，**不得**折叠成 `None` 误回 404
/// （#682 PR2.5 §9.3⑥）。枚举 object-safe（无泛型 E），可放进 `Arc<dyn MessageAuthority>`。
#[derive(Debug, Clone, Error)]
pub enum MessageAuthorityError {
    #[error("消息权威仓储故障: {0}")]
    Storage(String),
}

/// 消息收藏权威端口：校验 `viewer` 是会话成员并回查权威消息快照。
///
/// 查不到消息、或 `viewer` 不是会话成员时返回 `Ok(None)`（fail-closed，不确认存在性）；
/// 权威仓储/依赖故障返回 `Err(MessageAuthorityError::Storage)`（服务层 → 500）。
/// 真实实现由服务端挂载层注入（复用 history 消息读端口 + `Platform::may_read_conv`）；
/// 未注入时默认 [`DenyMessage`]——**拒绝**消息收藏，而不是信任客户端字段。
#[async_trait]
pub trait MessageAuthority: Send + Sync {
    async fn authoritative_message(
        &self,
        viewer: &str,
        conv: &str,
        msg_id: &str,
    ) -> Result<Option<AuthoritativeMessage>, MessageAuthorityError>;
}

/// 默认拒绝所有消息收藏（消息权威端口未接入时的诚实降级）。
pub struct DenyMessage;
#[async_trait]
impl MessageAuthority for DenyMessage {
    async fn authoritative_message(
        &self,
        _viewer: &str,
        _conv: &str,
        _msg_id: &str,
    ) -> Result<Option<AuthoritativeMessage>, MessageAuthorityError> {
        Ok(None)
    }
}

/// 测试/本地内存消息权威（仅测试与无 history 接入的并行开发，不用于最终集成验收）。
#[derive(Default)]
pub struct InMemoryMessage {
    /// 键为 `"{conv}:{msg_id}"` 的权威快照。
    pub messages: std::collections::HashMap<String, AuthoritativeMessage>,
    /// 每个会话的成员 id 列表；非成员回查一律 `None`。
    pub members: std::collections::HashMap<String, Vec<String>>,
}

impl InMemoryMessage {
    fn key(conv: &str, msg_id: &str) -> String {
        format!("{conv}:{msg_id}")
    }
}

#[async_trait]
impl MessageAuthority for InMemoryMessage {
    async fn authoritative_message(
        &self,
        viewer: &str,
        conv: &str,
        msg_id: &str,
    ) -> Result<Option<AuthoritativeMessage>, MessageAuthorityError> {
        let Some(msg) = self.messages.get(&Self::key(conv, msg_id)) else {
            return Ok(None);
        };
        let is_member = self
            .members
            .get(conv)
            .map(|m| m.iter().any(|u| u == viewer))
            .unwrap_or(false);
        if !is_member {
            return Ok(None);
        }
        Ok(Some(msg.clone()))
    }
}

/// 对象收藏入参：`{kind, id}`；服务端必须先过权威可见性表再落库。
#[derive(Clone, Debug, Deserialize)]
pub struct ObjectFavoriteInput {
    pub kind: String,
    pub id: String,
    /// 权威表回传的快照标签（如朋友圈正文摘要）；由挂载层在鉴权后填入。
    #[serde(default)]
    pub snapshot_label: String,
}

/// 笔记记录。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Note {
    pub id: String,
    pub user_id: String,
    pub title: String,
    pub body: String,
    pub version: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 笔记历史版本（仅显式保存写入；autosave 不写）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NoteVersion {
    pub version: i64,
    pub title: String,
    pub body: String,
    pub created_at: i64,
}

/// 表情包。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Sticker {
    pub id: String,
    pub pack_id: String,
    pub media_id: String,
    pub name: String,
    pub sort_order: i64,
}

/// 表情包集合（包级 license 必须在白名单）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StickerPack {
    pub id: String,
    pub creator_id: String,
    pub name: String,
    pub license: String,
    /// `public`（任何人可安装）或 `private`（仅创建者可安装）。
    #[serde(default)]
    pub visibility: String,
    pub created_at: i64,
    pub stickers: Vec<Sticker>,
}

/// 已安装表情包（含用户自己的排序）。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstalledSticker {
    pub sticker_id: String,
    pub pack_id: String,
    pub media_id: String,
    pub name: String,
    pub license: String,
    pub sort_order: i64,
}

/// 表情包创建入参。
#[derive(Clone, Debug, Deserialize)]
pub struct StickerPackInput {
    pub name: String,
    pub license: String,
    /// 缺省 `public`；仅接受 `public`/`private`。
    #[serde(default)]
    pub visibility: String,
    #[serde(default)]
    pub stickers: Vec<StickerInput>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct StickerInput {
    pub media_id: String,
    #[serde(default)]
    pub name: String,
}

/// 表情包许可白名单（仓库 AGPL-3.0-only，只收兼容许可；契约 favorites-v1 冻结）。
pub const STICKER_LICENSE_WHITELIST: &[&str] =
    &["cc0-1.0", "cc-by-4.0", "cc-by-sa-4.0", "agpl-3.0-only"];

/// 单张表情图大小上限 5 MiB（契约）。
pub const STICKER_MAX_BYTES: u64 = 5 * 1024 * 1024;
/// 每个包最多 100 张（契约）。
pub const STICKER_MAX_PER_PACK: usize = 100;

/// 媒体权威端口：表情包创建时校验「本人上传 + 图片 + 大小」。
///
/// 真实实现由 G04 媒体域在服务端挂载层注入（查 `media`/`video_refs` 表）；
/// 未注入时默认 [`DenyMedia`]——**拒绝**而非放行，避免引用他人媒体。
#[async_trait]
pub trait MediaAuthority: Send + Sync {
    /// 该 media 是否为 `user` 本人上传的图片。
    async fn owns_image(&self, user: &str, media_id: &str) -> bool;
    /// 媒体字节数（用于 5MiB 上限）；查不到返回 `None`。
    async fn image_size_bytes(&self, media_id: &str) -> Option<u64>;
}

/// 默认拒绝所有媒体引用（G04 未接入时的诚实降级）。
pub struct DenyMedia;
#[async_trait]
impl MediaAuthority for DenyMedia {
    async fn owns_image(&self, _user: &str, _media_id: &str) -> bool {
        false
    }
    async fn image_size_bytes(&self, _media_id: &str) -> Option<u64> {
        None
    }
}

/// 测试/本地内存媒体权威（仅测试与无 G04 的并行开发，不用于最终集成验收）。
#[derive(Default)]
pub struct InMemoryMedia {
    pub owned: std::collections::HashMap<String, String>,
    pub sizes: std::collections::HashMap<String, u64>,
}
#[async_trait]
impl MediaAuthority for InMemoryMedia {
    async fn owns_image(&self, user: &str, media_id: &str) -> bool {
        self.owned.get(media_id).map(String::as_str) == Some(user)
    }
    async fn image_size_bytes(&self, media_id: &str) -> Option<u64> {
        self.sizes.get(media_id).copied()
    }
}
