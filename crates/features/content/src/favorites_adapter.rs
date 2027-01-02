//! 收藏域端口的内容域真实适配器（G05-03 ↔ G05-01/02/04）。
//!
//! 收藏域（#682 PR2.2 起为 `wxlike-content::favorites` 子模块）只定义
//! [`ObjectAuthority`] / [`MediaAuthority`] 端口，默认 [`crate::favorites::DenyObject`]
//! / [`crate::favorites::DenyMedia`] 诚实拒绝。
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

use crate::error::ContentError;
use crate::favorites::{MediaAuthority, ObjectAuthority};
use async_trait::async_trait;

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

#[async_trait]
impl ObjectAuthority for ContentObjectAuthority {
    async fn visible(
        &self,
        viewer: &str,
        kind: &str,
        source_id: &str,
    ) -> Result<bool, ContentError> {
        // 直接传播内容域裁决结果：`Ok(false)` 明确不可见（收藏域转 404 防探测）；
        // `Err(ContentError::Storage)` 等权威故障原样上抛（收藏域转 500），
        // 绝不在此 `.unwrap_or(false)` 把 DB 故障静默成"不可见"。
        self.content.object_visible(viewer, kind, source_id).await
    }

    async fn snapshot_label(&self, kind: &str, source_id: &str) -> Result<String, ContentError> {
        // 快照标签查询故障同样上抛，不静默吞成空串。
        self.content.object_snapshot_label(kind, source_id)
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

#[async_trait]
impl MediaAuthority for ContentMediaAuthority {
    async fn owns_image(&self, user: &str, media_id: &str) -> bool {
        self.content.media.image_owned(user, media_id).await
    }

    async fn image_size_bytes(&self, _media_id: &str) -> Option<u64> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DenyMedia, DenyRelations};
    use crate::moments::NoopFavoriteRevoke;
    use serde_json::json;

    fn content() -> Arc<Content> {
        Arc::new(
            Content::open_with_ports(
                None,
                Arc::new(DenyRelations),
                Arc::new(DenyMedia),
                Arc::new(NoopFavoriteRevoke),
            )
            .expect("in-memory content"),
        )
    }

    /// 适配器必须把内容域存储故障原样上抛（`ContentError::Storage`），
    /// 而不是 `.unwrap_or(false)` / `.unwrap_or_default()` 静默吞成"不可见/空标签"。
    #[tokio::test]
    async fn adapter_propagates_storage_error_instead_of_swallowing() {
        let c = content();
        // 确定性存储故障：删掉 moments 表，后续可见性/标签查询必报 rusqlite 错误。
        c.conn
            .lock()
            .unwrap()
            .execute_batch("DROP TABLE moments;")
            .expect("drop moments to inject fault");
        let auth = ContentObjectAuthority::new(Arc::clone(&c));

        let vis = auth.visible("bob", "moment", "m1").await;
        assert!(
            matches!(vis, Err(ContentError::Storage(_))),
            "可见性存储故障必须上抛 ContentError::Storage，不得静默 Ok(false): {vis:?}"
        );
        let label = auth.snapshot_label("moment", "m1").await;
        assert!(
            matches!(label, Err(ContentError::Storage(_))),
            "快照标签存储故障必须上抛，不得静默 Ok(空串): {label:?}"
        );
    }

    /// 健康库上的 happy path：公开可见、缺失对象明确 false、标签取正文。
    #[tokio::test]
    async fn adapter_visible_false_and_label_happy_path() {
        let c = content();
        let id = c
            .moment_publish(
                "alice",
                &json!({"text":"adapter-label","visibility":"public"}),
            )
            .await
            .unwrap()["moment_id"]
            .as_str()
            .unwrap()
            .to_string();
        let auth = ContentObjectAuthority::new(Arc::clone(&c));
        assert!(auth.visible("bob", "moment", &id).await.unwrap());
        assert!(!auth.visible("bob", "moment", "missing").await.unwrap());
        assert_eq!(
            auth.snapshot_label("moment", &id).await.unwrap(),
            "adapter-label"
        );
    }
}
