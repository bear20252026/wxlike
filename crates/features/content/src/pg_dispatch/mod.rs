//! 原生 PostgreSQL content action 业务分发层（#682 PR2.5 切片 D / §9.3④）。
//!
//! 与 SQLite 侧 [`crate::http::dispatch`] 同构：每个 `CONTENT_ACTIONS` 动作在此都有
//! **真实 PG 分支**，经 [`PgContentStore`] 读写原生 PG 表，保持 JSON 形状/权限/错误码/
//! 幂等/可见性语义。本模块只做编排，SQL 落在 `pg_store*` 子模块。
//!
//! 装配：server 组合根用 [`open_content_pg`] 建共享 `PgPool`，分别构造
//! [`PgContentDispatcher`]（content_mount）与 `favorites::pg_dispatch::PgFavoritesDispatcher`
//! （favorites_mount），两 mount 共享同一池。无 PG 配置时 server 仍走既有 SQLite 内存路径
//! 与 B1 fail-closed，本模块不参与。

use std::sync::Arc;

use serde_json::Value;

use crate::error::ContentError;
use crate::favorites::PgFavoritesStore;
use crate::model::{AuthorNamePort, MediaGate, RelationGraph};
use crate::pg_store::{PgContentError, PgContentStore};
use crate::report_port::ContentReportPort;

mod channel;
mod moments;
mod official;
mod status_notif;

/// PG content 动作编排器：持有原生仓储与注入端口（关系图/媒体闸/举报/作者名投影）。
pub struct PgContentDispatcher {
    pub store: PgContentStore,
    pub relations: Arc<dyn RelationGraph>,
    pub media: Arc<dyn MediaGate>,
    pub reports: Arc<dyn ContentReportPort>,
    pub author_names: Option<Arc<dyn AuthorNamePort>>,
}

impl PgContentDispatcher {
    pub fn new(
        store: PgContentStore,
        relations: Arc<dyn RelationGraph>,
        media: Arc<dyn MediaGate>,
        reports: Arc<dyn ContentReportPort>,
    ) -> Self {
        Self {
            store,
            relations,
            media,
            reports,
            author_names: None,
        }
    }

    /// 注入作者显示名投影端口（视频评论 author_name）。
    pub fn with_author_names(mut self, names: Arc<dyn AuthorNamePort>) -> Self {
        self.author_names = Some(names);
        self
    }

    /// 分发一个 content action；返回与 SQLite `dispatch` 一致的 `serde_json::Value`。
    pub async fn dispatch(
        &self,
        action: &str,
        params: &Value,
        viewer: &str,
    ) -> Result<Value, ContentError> {
        match action {
            a if a.starts_with("moment.") => moments::handle(self, a, params, viewer).await,
            a if a.starts_with("official.") => official::handle(self, a, params, viewer).await,
            a if a.starts_with("channel.") => channel::handle(self, a, params, viewer).await,
            a if a.starts_with("status.") || a.starts_with("notification.") => {
                status_notif::handle(self, a, params, viewer).await
            }
            // 未知动作：明确 501（仅当 CONTENT_ACTIONS 漏配时触发；已注册动作均被上面覆盖）。
            other => Err(ContentError::NotImplemented(format!(
                "PG content dispatch 未注册 action: {other}"
            ))),
        }
    }
}

/// 用同一 `PgPool` 打开 content + favorites 两个仓储（server 组合根共享池）。
pub async fn open_content_pg(
    url: &str,
) -> Result<(PgContentStore, PgFavoritesStore), PgContentError> {
    let content = PgContentStore::open(url).await?;
    let favorites = PgFavoritesStore::from_pool(content.pool().clone());
    Ok((content, favorites))
}

/// PG 仓储错误 → content 域错误：存储故障保持 500（不折叠成 404），业务变体一一对应。
pub(crate) fn map_pg_err(e: PgContentError) -> ContentError {
    match e {
        PgContentError::Sql(e) => ContentError::Internal(format!("PG 存储故障: {e}")),
        PgContentError::NotFound(m) => ContentError::NotFound(m),
        PgContentError::Forbidden(m) => ContentError::Forbidden(m),
        PgContentError::Conflict(m) => ContentError::Conflict(m),
        PgContentError::BadInput(m) => ContentError::BadInput(m),
        PgContentError::Internal(m) => ContentError::Internal(m),
    }
}

// ---------------------------------------------------------------------------
// 参数提取小工具（与 SQLite http.rs 同语义：缺省/空白视为 None，数字兼容字符串）。
// ---------------------------------------------------------------------------

pub(crate) fn p_str<'a>(p: &'a Value, key: &str) -> Option<&'a str> {
    p.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn req_str(p: &Value, key: &str) -> Result<String, ContentError> {
    p_str(p, key)
        .map(str::to_string)
        .ok_or_else(|| ContentError::BadInput(format!("{key} 必填")))
}

pub(crate) fn p_i64(p: &Value, key: &str) -> Option<i64> {
    p.get(key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
    })
}

pub(crate) fn req_i64(p: &Value, key: &str) -> Result<i64, ContentError> {
    p_i64(p, key).ok_or_else(|| ContentError::BadInput(format!("{key} 必须是整数")))
}

pub(crate) fn p_bool(p: &Value, key: &str) -> bool {
    p.get(key).and_then(Value::as_bool).unwrap_or(false)
}

pub(crate) fn p_arr(p: &Value, key: &str) -> Vec<Value> {
    p.get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

pub(crate) fn p_str_arr(p: &Value, key: &str) -> Vec<String> {
    p_arr(p, key)
        .iter()
        .filter_map(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn p_obj<'a>(p: &'a Value, key: &str) -> Option<&'a Value> {
    p.get(key).filter(|v| v.is_object())
}

/// 从 `params` 取分页 limit（默认 20，钳制 1..=100）。
pub(crate) fn page_limit(p: &Value) -> i64 {
    p_i64(p, "limit").unwrap_or(20).clamp(1, 100)
}

/// 从 `params` 取游标字符串（复合游标 `created_at:id` 或单 id）。
pub(crate) fn p_cursor(p: &Value) -> Option<String> {
    p_str(p, "cursor").map(str::to_string)
}
