//! `wxlike-content` — G05 内容域（content-v1）：朋友圈/相册/可见性、公众号与文章、
//! 视频号创作者流、我的状态、通知收件箱。
//!
//! 独立 feature crate（G00 纯拆分波次）。当前**未加入**根 workspace members，
//! 注册动作见 `integration-requests/G05/G05-registration-round2.yaml`。
//!
//! 设计要点（契约 content-v1 / search-v1）：
//! * 可见性**读时判定**（[`visibility`]）：作者永远可见自己；好友/分组按读时刻关系，
//!   双向拉黑失效；删除后所有人不可读；
//! * 写命令幂等靠数据库唯一约束（点赞、发布、订阅、反应、通知 dedupe）；
//! * 计数（like_count/comment_count）在事务内随点赞/评论增删，不依赖前端本地 +1；
//! * 视频发布以 `media_gate.transcode_succeeded` 为唯一门禁；
//! * 状态到期由服务端时钟判定，sweep 清可见性/删索引/撤收藏/留审计；
//! * 通知与业务写同事务插入，dedupe_key 部分唯一索引去重；
//! * 无真实推送/播放器/热度源时返回明确 NOT_IMPLEMENTED，不伪造成功。
//!
//! 外部依赖（G02 关系、G04 媒体、G09 直播、G14 审核）以端口注入，未注入时默认
//! 诚实降级；服务端挂载层在 `server/src/content_mount.rs` 装配真实实现。

pub mod error;
/// #682 PR2.2：原独立 `wxlike-favorites` crate 合并为本子模块（收藏/笔记/表情包），
/// 保留 model/service/http/store/pg_store 结构与职责；稳定导出见下方 `pub use`。
pub mod favorites;
pub mod model;
pub mod pg_dispatch;
pub mod pg_store;
pub mod pg_store_comments;
pub mod pg_store_drafts;
pub mod pg_store_publishers;
pub mod pg_store_status;
pub mod pg_store_status_extra;
pub mod pg_store_video_extra;
pub mod sanitize;
pub mod store;
pub mod visibility;

mod articles;
mod external_read;
mod favorites_adapter;
mod moments;
mod notifications;
mod report_port;
mod status;
mod videos;

pub mod http;

use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::Connection;

pub use error::{ContentError, Result};
pub use pg_store::{
    PgContentError, PgContentStore, PgNotificationInput, PgResult as PgContentResult,
};
// 删帖同事务撤收藏需要与 favorites 仓储共享同一 PgConnection；再导出供 PR 2.2 mount
// 与本 crate 集成测试直接使用，避免测试目标额外声明 dev-dependency。
pub use favorites::{PgFavoritesError, PgFavoritesStore};
pub use favorites_adapter::{ContentMediaAuthority, ContentObjectAuthority};
pub use http::{dispatch, CONTENT_ACTIONS};
pub use model::{
    AuthorNamePort, Clock, DenyAuthorNames, DenyMedia, DenyRelations, EventSink, MediaGate,
    NoopEvents, NotImplementedPush, PushAdapter, RelationGraph, SystemClock, ARTICLE_REACTIONS,
    MOMENT_VISIBILITIES, STATUS_AUDIENCES, STATUS_TTL_MS, TREND_WINDOW_MS, VIDEO_FEED_MODES,
};
// 撤权端口原定义在私有 `moments` 模块；这里在 crate 根稳定导出，
// 供服务端挂载层命名并实现（删帖同事务撤收藏）。
pub use moments::{FavoriteRevokePort, NoopFavoriteRevoke};
// 举报工单端口（#682 PR2.2 parity）：server 挂载层注入 ReportDesk 适配器。
pub use report_port::{ContentReportPort, NotImplementedReport};
pub use visibility::{moment_visible, public_content_visible, status_visible};

use crate::model::{
    AuthorNamePort as AuthorNamePortTrait, Clock as ClockTrait, EventSink as EventSinkTrait,
    MediaGate as MediaGateTrait, RelationGraph as RelationGraphTrait,
};

/// 内容域组合根。
pub struct Content {
    pub(crate) conn: Mutex<Connection>,
    pub(crate) relations: Arc<dyn RelationGraphTrait>,
    pub(crate) media: Arc<dyn MediaGateTrait>,
    pub(crate) clock: Arc<dyn ClockTrait>,
    pub(crate) events: Arc<dyn EventSinkTrait>,
    /// 推送通道端口：当前默认 [`crate::articles::NotImplementedPush`]（无真实通道，仅站内通知）。
    /// 挂载层注入真实适配器后由订阅/通知写路径调用；在通道接入前允许未读。
    #[allow(dead_code)]
    pub(crate) push: Arc<dyn PushAdapter>,
    /// 对象收藏撤权端口（G05-03 favorites crate；删除内容同事务撤收藏）。
    pub(crate) favorites: Arc<dyn crate::moments::FavoriteRevokePort>,
    /// 举报工单端口（G14/report；未注入时诚实 501，不伪造工单）。
    pub(crate) reports: Arc<dyn ContentReportPort>,
    /// 作者显示名投影端口（#682 PR2.5 §9.3⑤）；未注入时评论 `author_name` 投影为空串。
    pub(crate) author_names: Arc<dyn AuthorNamePortTrait>,
}

/// [`Content::open`] 的全部入参：数据库路径与关系/媒体/时钟/事件/推送/收藏端口。
pub struct ContentOpenInput<'a> {
    pub path: Option<&'a str>,
    pub relations: Arc<dyn RelationGraphTrait>,
    pub media: Arc<dyn MediaGateTrait>,
    pub clock: Arc<dyn ClockTrait>,
    pub events: Arc<dyn EventSinkTrait>,
    pub push: Arc<dyn PushAdapter>,
    pub favorites: Arc<dyn crate::moments::FavoriteRevokePort>,
}

impl Content {
    /// 打开/创建内容库并装配端口。
    pub fn open(input: ContentOpenInput<'_>) -> Result<Self> {
        let ContentOpenInput {
            path,
            relations,
            media,
            clock,
            events,
            push,
            favorites,
        } = input;
        Ok(Self {
            conn: Mutex::new(store::open_conn(path)?),
            relations,
            media,
            clock,
            events,
            push,
            favorites,
            reports: Arc::new(NotImplementedReport),
            author_names: Arc::new(DenyAuthorNames),
        })
    }

    /// 注入举报工单端口（server 挂载层装配真实 ReportDesk 适配器后调用）。
    /// 未注入时举报动作返回诚实 501，绝不伪造成功。
    pub fn with_report_port(mut self, reports: Arc<dyn ContentReportPort>) -> Self {
        self.reports = reports;
        self
    }

    /// 注入作者显示名投影端口（#682 PR2.5 §9.3⑤；server 挂载层接平台用户目录后调用）。
    /// 未注入时视频评论 `author_name` 投影为空串，不伪造昵称。
    pub fn with_author_name_port(mut self, names: Arc<dyn AuthorNamePortTrait>) -> Self {
        self.author_names = names;
        self
    }

    /// 内存库（测试/演示；端口用默认拒绝实现，需显式注入真实/测试端口）。
    pub fn in_memory() -> Result<Self> {
        Self::open(ContentOpenInput {
            path: None,
            relations: Arc::new(DenyRelations),
            media: Arc::new(DenyMedia),
            clock: Arc::new(SystemClock),
            events: Arc::new(NoopEvents),
            push: Arc::new(NotImplementedPush),
            favorites: Arc::new(crate::moments::NoopFavoriteRevoke),
        })
    }

    /// 持久化组合根（服务端挂载层首选入口）。
    ///
    /// `path = Some(".../content.db")` 打开/创建落库 SQLite；`None` 退化为内存库。
    /// 只要求注入三个领域端口：关系图（G02 好友/分组/拉黑）、媒体闸（G04 上传/转码）、
    /// 收藏撤权端口（G05-03，删帖同事务撤收藏）。时钟/事件/推送使用诚实默认
    /// （[`SystemClock`] / [`NoopEvents`] / [`NotImplementedPush`]）；
    /// 需要自定义全部端口时用 [`Content::open`]。
    ///
    /// 旧入口 [`Content::open`] 与 [`Content::in_memory`] 保持不变。
    pub fn open_with_ports(
        path: Option<&str>,
        relations: Arc<dyn RelationGraphTrait>,
        media: Arc<dyn MediaGateTrait>,
        favorites: Arc<dyn FavoriteRevokePort>,
    ) -> Result<Self> {
        Self::open(ContentOpenInput {
            path,
            relations,
            media,
            clock: Arc::new(SystemClock),
            events: Arc::new(NoopEvents),
            push: Arc::new(NotImplementedPush),
            favorites,
        })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn now(&self) -> i64 {
        self.clock.now_ms()
    }
}

pub(crate) fn new_id(prefix: &str) -> String {
    use rand::Rng;
    let mut bytes = [0u8; 8];
    rand::thread_rng().fill(&mut bytes);
    format!("{prefix}_{}", hex::encode(bytes))
}

/// 自由函数场景（事务内通知等）使用的系统时钟；服务端挂载层可改用注入时钟。
pub(crate) fn now_ms_global() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
