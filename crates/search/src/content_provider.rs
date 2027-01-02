//! G05-05 统一搜索的内容域 Provider 适配。
//!
//! [`crate::unified::SearchService`] 只认识「候选 → 授权 → 投影」三件事；本模块把
//! wxlike-content（朋友圈/文章/视频/状态）以及收藏等实体接进来。服务端挂载层
//! （`server/src/search_mount.rs`，待注册）用真实存储实现三个端口：
//!
//! * [`ContentSource`]：按查询/时间窗/游标取候选 id + 排序键（**不含正文**）；
//! * [`ContentAuthorizer`]：读时可见性裁决（复用 wxlike-content 的 visibility 或
//!   G02 关系表），搜不到无权限内容；
//! * [`ContentProjector`]：授权通过后取标题/有界摘要。
//!
//! 人/群/消息/收藏等其它实体同样可用 [`PortProvider`] 接入，由各自域提供端口实现，
//! 归并/游标/先授权后投影全部复用编排层，不重复实现。

use std::sync::Arc;

use wxlike_content::Content;

use crate::query::{NormalizedQuery, TimeRange, DEFAULT_SNIPPET_CHARS};
use crate::unified::{Candidate, Item, Provider, ProviderResult};

/// 候选来源（只返回 id 与排序键，禁止带正文）。
pub trait ContentSource: Send + Sync {
    fn candidates(
        &self,
        q: &NormalizedQuery,
        range: Option<&TimeRange>,
        before_at: i64,
        before_id: &str,
        limit: usize,
    ) -> ProviderResult<Vec<Candidate>>;
}

/// 权威授权：viewer 能否看到该 doc（不可见必须 false，且不得抛错暴露存在性）。
#[async_trait::async_trait]
pub trait ContentAuthorizer: Send + Sync {
    async fn authorize(&self, viewer: &str, doc_id: &str) -> ProviderResult<bool>;
}

/// 授权后的正文投影（内部必须再挡一次未授权访问，纵深防御）。
pub trait ContentProjector: Send + Sync {
    fn project(&self, doc_id: &str, q: &NormalizedQuery) -> ProviderResult<Option<Item>>;
}

/// 通用端口 Provider：把三个端口适配成统一 [`Provider`]。
///
/// `kind` 取 `moment`/`article`/`video`/`status`/`favorite`/`person`/`group` 等
/// 稳定小写名，同时是 `search.scopes` 的取值。
pub struct PortProvider {
    kind: String,
    source: Arc<dyn ContentSource>,
    authorizer: Arc<dyn ContentAuthorizer>,
    projector: Arc<dyn ContentProjector>,
}

impl PortProvider {
    pub fn new(
        kind: impl Into<String>,
        source: Arc<dyn ContentSource>,
        authorizer: Arc<dyn ContentAuthorizer>,
        projector: Arc<dyn ContentProjector>,
    ) -> Self {
        Self {
            kind: kind.into(),
            source,
            authorizer,
            projector,
        }
    }
}

#[async_trait::async_trait]
impl Provider for PortProvider {
    fn kind(&self) -> &str {
        &self.kind
    }

    fn candidates(
        &self,
        q: &NormalizedQuery,
        range: Option<&TimeRange>,
        before_at: i64,
        before_id: &str,
        limit: usize,
    ) -> ProviderResult<Vec<Candidate>> {
        self.source
            .candidates(q, range, before_at, before_id, limit)
    }

    async fn authorize(&self, viewer: &str, doc_id: &str) -> ProviderResult<bool> {
        self.authorizer.authorize(viewer, doc_id).await
    }

    fn project(&self, doc_id: &str, q: &NormalizedQuery) -> ProviderResult<Option<Item>> {
        self.projector.project(doc_id, q)
    }
}

/// 内容域 Provider 别名（语义化命名）。
pub type ContentProvider = PortProvider;

// ---------------------------------------------------------------------------
// 真实 wxlike-content 后端（G05-05）
// ---------------------------------------------------------------------------

/// 基于 `wxlike-content` 真实 SQLite 的内容三端口后端。
///
/// 一个实例固定一个 scope（`moment` / `article` / `video` / `status`），同时实现
/// [`ContentSource`] / [`ContentAuthorizer`] / [`ContentProjector`]，再由
/// [`PortProvider`] 适配成统一 [`Provider`]。候选只取 id+排序键；授权逐条走
/// 内容域读时可见性（[`Content::object_visible`]），先授权后投影，无权内容不泄漏。
pub struct ContentSearchBackend {
    content: Arc<Content>,
    kind: String,
}

impl ContentSearchBackend {
    pub fn new(content: Arc<Content>, kind: impl Into<String>) -> Self {
        Self {
            content,
            kind: kind.into(),
        }
    }
}

impl ContentSource for ContentSearchBackend {
    fn candidates(
        &self,
        q: &NormalizedQuery,
        range: Option<&TimeRange>,
        before_at: i64,
        before_id: &str,
        limit: usize,
    ) -> ProviderResult<Vec<Candidate>> {
        let tokens: Vec<&str> = q.tokens().iter().map(String::as_str).collect();
        let range = range.map(|r| (r.start_ms(), r.end_ms()));
        let rows = self
            .content
            .search_candidates(&self.kind, &tokens, range, before_at, before_id, limit)
            .map_err(anyhow::Error::from)?;
        Ok(rows
            .into_iter()
            .map(|(doc_id, created_at)| Candidate { doc_id, created_at })
            .collect())
    }
}

#[async_trait::async_trait]
impl ContentAuthorizer for ContentSearchBackend {
    async fn authorize(&self, viewer: &str, doc_id: &str) -> ProviderResult<bool> {
        // 不可见（含不存在/已删/过期）一律 false；存储错误上抛为 Internal，
        // 不把 DB 故障伪装成"无权"。
        self.content
            .object_visible(viewer, &self.kind, doc_id)
            .await
            .map_err(anyhow::Error::from)
    }
}

impl ContentProjector for ContentSearchBackend {
    fn project(&self, doc_id: &str, q: &NormalizedQuery) -> ProviderResult<Option<Item>> {
        let Some((title, body, created_at)) = self
            .content
            .search_project(&self.kind, doc_id)
            .map_err(anyhow::Error::from)?
        else {
            return Ok(None);
        };
        Ok(Some(Item {
            doc_id: doc_id.to_string(),
            kind: self.kind.clone(),
            title,
            snippet: q.snippet(&body, DEFAULT_SNIPPET_CHARS),
            created_at,
        }))
    }
}

/// 构造某一内容 scope 的统一 [`Provider`]（供 [`crate::SearchService::register_content`] 注册）。
///
/// `kind` 必须是 `moment` / `article` / `video` / `status` 之一；其它值会注册成
/// 一个永远查不到行的 scope（内容域 SQL 对未知 kind 返回空），不会编造结果。
pub fn content_provider_for(content: Arc<Content>, kind: &str) -> Arc<dyn Provider> {
    let backend = Arc::new(ContentSearchBackend::new(content, kind));
    Arc::new(PortProvider::new(
        kind,
        Arc::clone(&backend) as Arc<dyn ContentSource>,
        Arc::clone(&backend) as Arc<dyn ContentAuthorizer>,
        Arc::clone(&backend) as Arc<dyn ContentProjector>,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::unified::{SearchError, SearchService};
    use serde_json::json;

    async fn service_with_content() -> (Arc<Content>, SearchService) {
        let content = Arc::new(Content::in_memory().unwrap());
        content
            .moment_publish(
                "alice",
                &json!({"text":"rustlang alpha","visibility":"public"}),
            )
            .await
            .unwrap();
        content
            .moment_publish(
                "alice",
                &json!({"text":"secretterm private","visibility":"private"}),
            )
            .await
            .unwrap();
        let mut svc = SearchService::new(vec![]);
        svc.register_content(Arc::clone(&content));
        (content, svc)
    }

    #[tokio::test]
    async fn content_provider_authorizes_before_projection() {
        let (_content, svc) = service_with_content().await;
        assert!(svc.content_available());
        assert!(svc.has_scope("moment"));

        // 陌生人搜公开朋友圈：命中。
        let page = svc.search("bob", "rustlang", &[], None, 10).await.unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].kind, "moment");
        assert!(page.items[0].snippet.contains("rustlang"));

        // 私密朋友圈对陌生人不可见：候选被 authorize 挡掉，不泄漏。
        let private_page = svc
            .search("bob", "secretterm", &[], None, 10)
            .await
            .unwrap();
        assert!(private_page.items.is_empty());

        // 作者本人可见自己的私密内容。
        let own = svc
            .search("alice", "secretterm", &[], None, 10)
            .await
            .unwrap();
        assert_eq!(own.items.len(), 1);

        // scope 过滤与未知 scope 拒绝。
        let scoped = svc
            .search("bob", "rustlang", &["moment".to_string()], None, 10)
            .await
            .unwrap();
        assert_eq!(scoped.items.len(), 1);
        assert!(matches!(
            svc.search("bob", "rustlang", &["wallet".to_string()], None, 10)
                .await,
            Err(SearchError::UnknownScope(_))
        ));
    }

    #[tokio::test]
    async fn empty_content_returns_empty_page_not_fabrication() {
        let content = Arc::new(Content::in_memory().unwrap());
        let mut svc = SearchService::new(vec![]);
        svc.register_content(content);
        let page = svc.search("bob", "anything", &[], None, 10).await.unwrap();
        assert!(page.items.is_empty());
        assert!(!page.has_more);
        assert_eq!(page.next_cursor, "");
    }
}
