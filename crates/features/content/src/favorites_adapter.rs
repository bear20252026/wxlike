//! 收藏域端口的内容域真实适配器（G05-03 ↔ G05-01/02/04）。
//!
//! 收藏域（`wxlike-favorites`）只定义 [`ObjectAuthority`] / [`MediaAuthority`] 端口，
//! 默认 [`wxlike_favorites::DenyObject`] / [`wxlike_favorites::DenyMedia`] 诚实拒绝。
//! 本模块在**内容域 crate 内**提供可注入实现，复用 content 已有的读时可见性裁决与
//! 媒体闸，不重复写一套：
//!
//! * [`ContentObjectAuthority`]：对象收藏前先查内容域权威可见性（moment/article/video/status），
//!   不可见一律 `false`（收藏域据此回 404，防探测）；`snapshot_label` 取稳定标题/正文。
//! * [`ContentMediaAuthority`]：表情包创建时的本人图片归属，委托内容域 [`crate::model::MediaGate`]。
//!
//! 服务端挂载层装配示例（server 侧接线，本 crate 不持有 server）：
//!
//! ```ignore
//! let content = Arc::new(Content::open_with_ports(
//!     Some("content.db"), Arc::new(rel), Arc::new(media_gate), Arc::new(revoke),
//! )?);
//! let favorites = Arc::new(Favorites::open(
//!     Some("favorites.db"),
//!     Arc::new(ContentMediaAuthority::new(Arc::clone(&content))),
//!     Arc::new(ContentObjectAuthority::new(Arc::clone(&content))),
//! )?);
//! ```

use std::sync::Arc;

use wxlike_favorites::{MediaAuthority, ObjectAuthority};

use crate::Content;

/// 基于内容域 SQLite + 关系端口的对象收藏权威。
///
/// 支持 `kind = moment | article | video | status`；未知 kind 由
/// [`Content::object_visible`] 判为不可见（fail-closed）。
pub struct ContentObjectAuthority {
    content: Arc<Content>,
}

impl ContentObjectAuthority {
    pub fn new(content: Arc<Content>) -> Self {
        Self { content }
    }
}

impl ObjectAuthority for ContentObjectAuthority {
    fn visible(&self, viewer: &str, kind: &str, source_id: &str) -> bool {
        // 存储错误 fail-closed：宁可拒绝收藏，也不在权威表故障时放行。
        self.content
            .object_visible(viewer, kind, source_id)
            .unwrap_or(false)
    }

    fn snapshot_label(&self, kind: &str, source_id: &str) -> String {
        self.content
            .object_snapshot_label(kind, source_id)
            .unwrap_or_default()
    }
}

/// 基于内容域媒体闸的收藏媒体权威（表情包本人图片归属）。
///
/// 归属判定委托 [`crate::model::MediaGate::image_owned`]；`image_size_bytes` 在当前
/// [`crate::model::MediaGate`] 端口下无字节数来源，返回 `None`（收藏域仅在 `Some` 时执行 5MiB
/// 上限，故此处不伪造大小；G04 挂载层可另注入带大小查询的实现补全）。
pub struct ContentMediaAuthority {
    content: Arc<Content>,
}

impl ContentMediaAuthority {
    pub fn new(content: Arc<Content>) -> Self {
        Self { content }
    }
}

impl MediaAuthority for ContentMediaAuthority {
    fn owns_image(&self, user: &str, media_id: &str) -> bool {
        self.content.media.image_owned(user, media_id)
    }

    fn image_size_bytes(&self, _media_id: &str) -> Option<u64> {
        None
    }
}
