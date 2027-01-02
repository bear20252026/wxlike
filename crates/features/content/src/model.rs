//! content-v1 领域模型、常量与外部端口。
//!
//! 可见性裁决在**读时**进行（不发快照）：作者永远可见自己的；好友/分组按读时刻
//! 的关系与双向拉黑判定。关系/媒体/时钟/事件/推送均为端口，由服务端挂载层注入
//! G02/G04/G09 的真实实现；未注入时默认实现诚实降级（拒绝/未实现），不伪造。

use async_trait::async_trait;
use serde_json::Value;

/// 朋友圈可见性枚举（契约 content-v1）。
pub const MOMENT_VISIBILITIES: &[&str] = &["public", "friends", "groups", "private"];
/// 状态受众枚举。
pub const STATUS_AUDIENCES: &[&str] = &["friends", "public", "private"];
/// 文章反应种类（在看/分享/收藏，三元组唯一）。
pub const ARTICLE_REACTIONS: &[&str] = &["wow", "share", "favorite"];
/// 视频信息流模式（follow/hot/recommend 是不同可解释查询，首版规则排序不伪造 AI）。
pub const VIDEO_FEED_MODES: &[&str] = &["follow", "hot", "recommend"];

/// 状态 TTL：24h（服务端时钟判定，客户端时间不能决定到期）。
pub const STATUS_TTL_MS: i64 = 24 * 60 * 60 * 1000;
/// 评论层级上限：顶层 0 / 直接回复 1 / 更深拒绝。
pub const COMMENT_MAX_DEPTH: i64 = 2;
/// 朋友圈图片上限 9 张。
pub const MOMENT_MAX_MEDIA: usize = 9;
/// 热搜固定窗口 7 天（不可调）。
pub const TREND_WINDOW_MS: i64 = 7 * 24 * 60 * 60 * 1000;
/// 热搜单作者单词条上限 3 篇（防刷榜）。
pub const TREND_MAX_PER_AUTHOR: usize = 3;

/// 关系图端口（G02 好友/分组/拉黑）。
#[async_trait]
pub trait RelationGraph: Send + Sync {
    /// 双向好友（不含自己）。
    async fn is_friend(&self, a: &str, b: &str) -> bool;
    /// 作者好友分组名（friends.friend_group）；非好友返回 None。
    async fn friend_group(&self, owner: &str, friend: &str) -> Option<String>;
    /// 双向拉黑：任一方向拉黑即 true（拉黑后内容立即不可见）。
    async fn blocked_either(&self, a: &str, b: &str) -> bool;
}

/// 媒体/转码端口（G04 上传与 video_refs 转码状态）。
#[async_trait]
pub trait MediaGate: Send + Sync {
    /// 媒体是否本人上传（防引用他人对象）。
    async fn owns_uploaded(&self, user: &str, media_id: &str) -> bool;
    /// 视频媒体是否转码 succeeded（视频发布唯一门禁）。
    async fn transcode_succeeded(&self, media_id: &str) -> bool;
    /// 图片媒体是否本人上传（状态背景/朋友圈相册）。
    async fn image_owned(&self, user: &str, media_id: &str) -> bool;
}

/// 服务端时钟（到期/窗口一律以它为准）。
pub trait Clock: Send + Sync {
    fn now_ms(&self) -> i64;
}

/// 领域事件出口（StatusChanged / 通知事务事件）。
pub trait EventSink: Send + Sync {
    fn emit(&self, event_type: &str, payload: Value);
}

/// 真实推送通道端口（无供应商时默认 NOT_IMPLEMENTED，不伪造送达）。
pub trait PushAdapter: Send + Sync {
    fn push(&self, user: &str, title: &str, body: &str) -> Result<(), crate::error::ContentError>;
}

/// 作者显示名投影端口（#682 PR2.5 §9.3⑤）。
///
/// content 域只持久化 `author_id`，昵称/显示名由平台用户目录（G02 profile）持有；
/// 视频评论列表等读模型经本端口做 `author_name` 投影，避免在 content 库冗余用户表。
/// 未注入时默认 [`DenyAuthorNames`] 返回 `None`（投影为空串），不伪造昵称。
/// 显示名属于装饰性读模型：实现方在目录查询故障时可返回 `None`（调用方投影空串，
/// 不因此让整页评论 500）；但**不得**把存储故障伪装成某个具体作者名。
pub trait AuthorNamePort: Send + Sync {
    /// 解析作者显示名；未知/未接入/查询失败返回 `None`（调用方投影为空串）。
    fn author_name(&self, author_id: &str) -> Option<String>;
}

/// 默认作者名端口：不投影任何昵称（content 库无用户目录时的诚实降级）。
pub struct DenyAuthorNames;
impl AuthorNamePort for DenyAuthorNames {
    fn author_name(&self, _author_id: &str) -> Option<String> {
        None
    }
}

/// 默认关系图：全部拒绝（G02 未接入时不放行任何好友可见内容）。
pub struct DenyRelations;
#[async_trait]
impl RelationGraph for DenyRelations {
    async fn is_friend(&self, _a: &str, _b: &str) -> bool {
        false
    }
    async fn friend_group(&self, _owner: &str, _friend: &str) -> Option<String> {
        None
    }
    async fn blocked_either(&self, _a: &str, _b: &str) -> bool {
        false
    }
}

/// 默认媒体闸：全部拒绝（G04 未接入时发布/背景一律不放行）。
pub struct DenyMedia;
#[async_trait]
impl MediaGate for DenyMedia {
    async fn owns_uploaded(&self, _user: &str, _media_id: &str) -> bool {
        false
    }
    async fn transcode_succeeded(&self, _media_id: &str) -> bool {
        false
    }
    async fn image_owned(&self, _user: &str, _media_id: &str) -> bool {
        false
    }
}

/// 系统时钟。
pub struct SystemClock;
impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        use std::time::{SystemTime, UNIX_EPOCH};
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0)
    }
}

/// 空事件出口（挂载层可替换为 hub 广播）。
pub struct NoopEvents;
impl EventSink for NoopEvents {
    fn emit(&self, _event_type: &str, _payload: Value) {}
}

/// 无真实推送通道：明确 NOT_IMPLEMENTED（adapter + 错误，不假装推送成功）。
pub struct NotImplementedPush;
impl PushAdapter for NotImplementedPush {
    fn push(
        &self,
        _user: &str,
        _title: &str,
        _body: &str,
    ) -> Result<(), crate::error::ContentError> {
        Err(crate::error::ContentError::NotImplemented(
            "无真实推送通道（G05 仅提供 adapter 端口）：订阅未读/点赞通知只落站内收件箱，不做系统推送".into(),
        ))
    }
}
