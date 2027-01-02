//! 原生 PostgreSQL favorites 动作业务分发（#682 PR2.5 切片 D / §9.3④）。
//!
//! 覆盖 `FAVORITES_ACTIONS` 全部 25 个动作，真实读写 [`PgFavoritesStore`]；
//! 消息收藏经 [`MessageAuthority`] 回查（仓储故障→500，查无→404），对象收藏在本层做
//! **异步 PG 可见性闸**（viewer/关系/审核态，Err→500、明确不可见→404，fail-closed）后
//! 走 [`PgFavoritesStore::add_object_favorite`] 幂等落库；表情包媒体归属经
//! [`MediaAuthority`] 校验。JSON 形状与 SQLite 侧 `favorites::http::dispatch` 一致
//! （复用同一组 `Serialize` model）。
//!
//! 说明：`ObjectAuthority` 是同步 trait 且收藏服务以 `Arc<dyn ObjectAuthority>` 持有，
//! 而 PG 仓储为 async；为避免把 SQLite 同步收藏 HTTP 全链路改成 async（并引入 async-trait
//! 依赖），PG mount 在本异步编排层直接用 [`PgContentStore`] + 同步 [`RelationGraph`] 完成
//! 裁决。store 级同步授权钩子 [`PgFavoritesStore::add_object_favorite_authorized`] 仍保留，
//! 供同步权威实现与真 PG 集成测试复用（见 `tests/postgres_content_pg.rs`）。

use std::sync::Arc;

use serde_json::{json, Value};

use crate::favorites::{
    FavError, MediaAuthority, MessageAuthority, MessageFavoriteInput, Note, ObjectFavoriteInput,
    PgFavoritesError, PgFavoritesStore, StickerPackInput,
};
use crate::pg_store::PgContentStore;
use crate::visibility::{moment_visible, public_content_visible, status_visible};
use crate::RelationGraph;

/// PG favorites 动作编排器。
pub struct PgFavoritesDispatcher {
    pub store: PgFavoritesStore,
    pub messages: Arc<dyn MessageAuthority>,
    pub media: Arc<dyn MediaAuthority>,
    /// 对象收藏可见性闸所需的 PG 内容仓储（PG mount 必注入；缺失时对象收藏 fail-closed 500）。
    pub pg_content: Option<PgContentStore>,
    /// 关系图端口（好友/分组/双向拉黑），同步只读，复用 server 装配的同一适配器。
    pub relations: Arc<dyn RelationGraph>,
}

impl PgFavoritesDispatcher {
    pub fn new(
        store: PgFavoritesStore,
        messages: Arc<dyn MessageAuthority>,
        media: Arc<dyn MediaAuthority>,
        pg_content: Option<PgContentStore>,
        relations: Arc<dyn RelationGraph>,
    ) -> Self {
        Self {
            store,
            messages,
            media,
            pg_content,
            relations,
        }
    }

    pub async fn dispatch(
        &self,
        action: &str,
        params: &Value,
        viewer: &str,
    ) -> Result<Value, FavError> {
        if action.starts_with("favorite.") {
            self.dispatch_favorite(action, params, viewer).await
        } else if action.starts_with("note.") {
            self.dispatch_note(action, params, viewer).await
        } else if action.starts_with("sticker.") {
            self.dispatch_sticker(action, params, viewer).await
        } else {
            Err(FavError::NotImplemented(format!(
                "未注册的收藏域动作: {action}"
            )))
        }
    }

    async fn dispatch_favorite(
        &self,
        action: &str,
        p: &Value,
        viewer: &str,
    ) -> Result<Value, FavError> {
        match action {
            "favorite.message.add" => self.fav_message_add(p, viewer).await,
            "favorite.object.add" => self.fav_object_add(p, viewer).await,
            "favorite.list" => self.fav_list(p, viewer).await,
            "favorite.get" => self.fav_get(p, viewer).await,
            "favorite.update" => self.fav_update(p, viewer).await,
            "favorite.delete" => self.fav_delete(p, viewer).await,
            "favorite.search" => self.fav_search(p, viewer).await,
            "favorite.reorder" => self.fav_reorder(p, viewer).await,
            other => Err(FavError::NotImplemented(format!(
                "未注册的收藏域动作: {other}"
            ))),
        }
    }

    async fn fav_message_add(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let input: MessageFavoriteInput = serde_json::from_value(p.clone())
            .map_err(|e| FavError::BadInput(format!("参数形状错误: {e}")))?;
        // §9.3⑥：权威仓储故障 → 500；仅 Ok(None) → 404。
        let auth = self
            .messages
            .authoritative_message(viewer, &input.source_conv, &input.source_msg_id)
            .await
            .map_err(|e| FavError::Internal(format!("消息权威校验失败: {e}")))?
            .ok_or_else(|| FavError::NotFound("消息不存在或无权收藏".into()))?;
        let record = self
            .store
            .add_message_favorite(viewer, &input, &auth)
            .await
            .map_err(map_fav_err)?;
        Ok(json!(record))
    }

    async fn fav_object_add(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let input: ObjectFavoriteInput = serde_json::from_value(p.clone())
            .map_err(|e| FavError::BadInput(format!("参数形状错误: {e}")))?;
        // §9.3③：PG 落库前异步可见性裁决（Err→500，明确不可见/不存在→404，
        // 绝不把存储故障吞成 NotFound），随后幂等落库（部分唯一索引 + 撤销恢复）。
        let label = self
            .authorize_object(viewer, &input.kind, &input.id, &input.snapshot_label)
            .await?;
        let record = self
            .store
            .add_object_favorite(viewer, &input.kind, &input.id, &label)
            .await
            .map_err(map_fav_err)?;
        Ok(json!(record))
    }

    async fn fav_list(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let limit = fav_limit(p, 50, 200);
        let offset = fav_i64(p, "offset").unwrap_or(0).max(0);
        let items = self
            .store
            .list_favorites(viewer, limit, offset, None)
            .await
            .map_err(map_fav_err)?;
        Ok(json!({ "items": items }))
    }

    async fn fav_get(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let id = fav_req_str(p, "id")?;
        let record = self
            .store
            .get_favorite(viewer, &id)
            .await
            .map_err(map_fav_err)?
            .ok_or_else(|| FavError::NotFound(format!("favorite {id}")))?;
        Ok(json!(record))
    }

    async fn fav_update(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let id = fav_req_str(p, "id")?;
        let label = fav_opt_str(p, "snapshot_label").unwrap_or_default();
        let record = self
            .store
            .update_favorite_label(viewer, &id, &label)
            .await
            .map_err(map_fav_err)?;
        Ok(json!(record))
    }

    async fn fav_delete(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let id = fav_req_str(p, "id")?;
        let deleted = self
            .store
            .delete_favorite(viewer, &id)
            .await
            .map_err(map_fav_err)?;
        if !deleted {
            return Err(FavError::NotFound(format!("favorite {id}")));
        }
        Ok(json!({ "deleted": true }))
    }

    async fn fav_search(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let q = fav_req_str(p, "q")?;
        let limit = fav_limit(p, 20, 50);
        let items = self
            .store
            .search_favorites(viewer, &q, limit)
            .await
            .map_err(map_fav_err)?;
        Ok(json!({ "items": items }))
    }

    async fn fav_reorder(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let ids = fav_str_array(p, "ids")?;
        // 单事务批量重排：未知 id/越权 → NotFound 并整体回滚（对齐 SQLite Favorites::reorder）。
        self.store
            .reorder_favorites_batch(viewer, &ids)
            .await
            .map_err(map_fav_err)?;
        Ok(json!({ "reordered": ids.len() }))
    }

    /// 对象收藏 PG 落库前授权（#682 PR2.5 §9.3③，fail-closed）。
    ///
    /// 按对象类型取权威行并做审核态 + viewer/关系可见性裁决：
    /// * 行不存在 / 已删除 / 未发布且非作者 / 关系不可见 → [`FavError::NotFound`]（404 防探测）；
    /// * PG 查询故障 → [`FavError::Internal`]（500），绝不 `.unwrap_or(false)` 吞成 404；
    /// * 放行后返回快照标签：客户端显式传入非空时沿用，否则取权威行文本/标题。
    async fn authorize_object(
        &self,
        viewer: &str,
        kind: &str,
        source_id: &str,
        client_label: &str,
    ) -> Result<String, FavError> {
        let Some(content) = &self.pg_content else {
            // PG mount 必注入内容仓储；缺失属于装配错误，fail-closed 500 而非放行。
            return Err(FavError::Internal(
                "PG 对象收藏缺少内容仓储（pg_content 未装配）".into(),
            ));
        };
        let rel = &*self.relations;
        let (visible, authoritative_label) = match kind {
            "moment" => {
                let moment = content
                    .get_moment(source_id)
                    .await
                    .map_err(|e| FavError::Internal(format!("PG moment 查询失败: {e}")))?;
                let Some(moment) = moment else {
                    return Err(FavError::NotFound("对象不存在或无权收藏".into()));
                };
                if moment.state != "active" {
                    return Err(FavError::NotFound("对象不存在或无权收藏".into()));
                }
                let visible = moment_visible(
                    viewer,
                    &moment.author_id,
                    &moment.visibility,
                    &moment.audience_group,
                    rel,
                )
                .await;
                (visible, moment.text)
            }
            "video" => {
                let video = content
                    .get_video(source_id)
                    .await
                    .map_err(|e| FavError::Internal(format!("PG video 查询失败: {e}")))?;
                let Some(video) = video else {
                    return Err(FavError::NotFound("对象不存在或无权收藏".into()));
                };
                if video.state != "published" && video.author_id != viewer {
                    return Err(FavError::NotFound("对象不存在或无权收藏".into()));
                }
                let visible = public_content_visible(viewer, &video.author_id, rel).await;
                (visible, video.caption)
            }
            "article" => {
                let article = content
                    .get_article(source_id)
                    .await
                    .map_err(|e| FavError::Internal(format!("PG article 查询失败: {e}")))?;
                let Some(article) = article else {
                    return Err(FavError::NotFound("对象不存在或无权收藏".into()));
                };
                if article.state != "published" && article.author_id != viewer {
                    return Err(FavError::NotFound("对象不存在或无权收藏".into()));
                }
                let visible = public_content_visible(viewer, &article.author_id, rel).await;
                (visible, article.title)
            }
            "status" => {
                let status = content
                    .get_status(source_id)
                    .await
                    .map_err(|e| FavError::Internal(format!("PG status 查询失败: {e}")))?;
                let Some(status) = status else {
                    return Err(FavError::NotFound("对象不存在或无权收藏".into()));
                };
                if status.state != "active" {
                    return Err(FavError::NotFound("对象不存在或无权收藏".into()));
                }
                let visible = status_visible(viewer, &status.owner_id, &status.audience, rel).await;
                (visible, status.text)
            }
            other => {
                return Err(FavError::BadInput(format!("不支持的对象收藏类型: {other}")));
            }
        };
        if !visible {
            return Err(FavError::NotFound("对象不存在或无权收藏".into()));
        }
        let label = if client_label.trim().is_empty() {
            authoritative_label
        } else {
            client_label.to_string()
        };
        Ok(label)
    }

    async fn dispatch_note(
        &self,
        action: &str,
        p: &Value,
        viewer: &str,
    ) -> Result<Value, FavError> {
        match action {
            "note.create" => {
                let note_id = fav_opt_str(p, "note_id").unwrap_or_default();
                let title = fav_opt_str(p, "title").unwrap_or_default();
                let body = fav_opt_str(p, "body").unwrap_or_default();
                let note = self
                    .store
                    .create_note(viewer, &note_id, &title, &body)
                    .await
                    .map_err(map_fav_err)?;
                Ok(json!(note))
            }
            "note.list" => {
                let items = self.store.list_notes(viewer).await.map_err(map_fav_err)?;
                Ok(json!({ "items": items }))
            }
            "note.get" => {
                let id = fav_req_str(p, "id")?;
                let note = self
                    .store
                    .get_note(viewer, &id)
                    .await
                    .map_err(map_fav_err)?
                    .ok_or_else(|| FavError::NotFound(format!("note {id}")))?;
                Ok(json!(note))
            }
            "note.update" => {
                let id = fav_req_str(p, "id")?;
                let title = fav_opt_str(p, "title").unwrap_or_default();
                let body = fav_opt_str(p, "body").unwrap_or_default();
                let expected = fav_req_i64(p, "expected_version")?;
                // CAS 更新 + 历史版本在同一事务（失败整体回滚）；autosave 走 update_note。
                let note = match self
                    .store
                    .update_note_and_version(viewer, &id, expected, &title, &body)
                    .await
                    .map_err(map_fav_err)?
                {
                    Ok(note) => note,
                    Err(current) => {
                        return Err(FavError::Conflict(format!(
                            "笔记版本冲突：expected {expected}, current {current}"
                        )));
                    }
                };
                Ok(json!(note))
            }
            "note.autosave" => {
                let id = fav_req_str(p, "id")?;
                let title = fav_opt_str(p, "title").unwrap_or_default();
                let body = fav_opt_str(p, "body").unwrap_or_default();
                let expected = fav_req_i64(p, "expected_version")?;
                let note = self
                    .update_note(viewer, &id, expected, &title, &body)
                    .await?;
                Ok(json!(note))
            }
            "note.versions" => {
                let id = fav_req_str(p, "id")?;
                let versions = self
                    .store
                    .list_note_versions(viewer, &id)
                    .await
                    .map_err(map_fav_err)?;
                Ok(json!({ "versions": versions }))
            }
            "note.delete" => {
                let id = fav_req_str(p, "id")?;
                let deleted = self
                    .store
                    .delete_note(viewer, &id)
                    .await
                    .map_err(map_fav_err)?;
                if !deleted {
                    return Err(FavError::NotFound(format!("note {id}")));
                }
                Ok(json!({ "deleted": true }))
            }
            other => Err(FavError::NotImplemented(format!(
                "未注册的笔记动作: {other}"
            ))),
        }
    }

    async fn update_note(
        &self,
        viewer: &str,
        id: &str,
        expected: i64,
        title: &str,
        body: &str,
    ) -> Result<Note, FavError> {
        match self
            .store
            .update_note_optimistic(viewer, id, expected, title, body)
            .await
            .map_err(map_fav_err)?
        {
            Ok(note) => Ok(note),
            Err(current) => Err(FavError::Conflict(format!(
                "笔记版本冲突：expected {expected}, current {current}"
            ))),
        }
    }

    async fn dispatch_sticker(
        &self,
        action: &str,
        p: &Value,
        viewer: &str,
    ) -> Result<Value, FavError> {
        match action {
            "sticker.pack.create" => self.sticker_pack_create(p, viewer).await,
            "sticker.pack.list" => self.sticker_pack_list(viewer).await,
            "sticker.pack.get" => self.sticker_pack_get(p, viewer).await,
            "sticker.pack.delete" => self.sticker_pack_delete(p, viewer).await,
            "sticker.install" => self.sticker_install(p, viewer).await,
            "sticker.uninstall" => self.sticker_uninstall(p, viewer).await,
            "sticker.list" => self.sticker_list(viewer).await,
            "sticker.order" => self.sticker_order(p, viewer).await,
            "sticker.delete" => self.sticker_delete(p, viewer).await,
            "sticker.send" => self.sticker_send(p, viewer).await,
            other => Err(FavError::NotImplemented(format!(
                "未注册的表情包动作: {other}"
            ))),
        }
    }

    async fn sticker_pack_create(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let input: StickerPackInput = serde_json::from_value(p.clone())
            .map_err(|e| FavError::BadInput(format!("参数形状错误: {e}")))?;
        // 媒体归属 + 5MiB 上限（与 SQLite 服务语义一致）。
        self.validate_sticker_media(viewer, &input).await?;
        let pack = self
            .store
            .create_sticker_pack(viewer, &input)
            .await
            .map_err(map_fav_err)?;
        Ok(json!(pack))
    }

    async fn validate_sticker_media(
        &self,
        viewer: &str,
        input: &StickerPackInput,
    ) -> Result<(), FavError> {
        for s in &input.stickers {
            if !self.media.owns_image(viewer, &s.media_id).await {
                return Err(FavError::Forbidden(format!(
                    "表情包媒体 {} 非本人上传",
                    s.media_id
                )));
            }
            if let Some(size) = self.media.image_size_bytes(&s.media_id).await {
                if size > 5 * 1024 * 1024 {
                    return Err(FavError::BadInput("表情包图片超过 5MiB".into()));
                }
            }
        }
        Ok(())
    }

    async fn sticker_pack_list(&self, viewer: &str) -> Result<Value, FavError> {
        let items = self
            .store
            .list_sticker_packs(viewer)
            .await
            .map_err(map_fav_err)?;
        Ok(json!({ "items": items }))
    }

    async fn sticker_pack_get(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let id = fav_req_str(p, "id")?;
        let pack = self
            .store
            .get_sticker_pack(viewer, &id)
            .await
            .map_err(map_fav_err)?
            .ok_or_else(|| FavError::NotFound(format!("sticker pack {id}")))?;
        Ok(json!(pack))
    }

    async fn sticker_pack_delete(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let id = fav_req_str(p, "id")?;
        let deleted = self
            .store
            .delete_sticker_pack(viewer, &id)
            .await
            .map_err(map_fav_err)?;
        if !deleted {
            return Err(FavError::NotFound(format!("sticker pack {id}")));
        }
        Ok(json!({ "deleted": true }))
    }

    async fn sticker_install(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let pack_id = fav_req_str(p, "pack_id")?;
        let pack = self
            .store
            .get_sticker_pack(viewer, &pack_id)
            .await
            .map_err(map_fav_err)?
            .ok_or_else(|| FavError::NotFound(format!("sticker pack {pack_id}")))?;
        let mut added = 0i64;
        for s in &pack.stickers {
            self.store
                .install_sticker(viewer, &s.id)
                .await
                .map_err(map_fav_err)?;
            added += 1;
        }
        Ok(json!({ "added": added }))
    }

    async fn sticker_uninstall(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let pack_id = fav_req_str(p, "pack_id")?;
        let pack = self
            .store
            .get_sticker_pack(viewer, &pack_id)
            .await
            .map_err(map_fav_err)?
            .ok_or_else(|| FavError::NotFound(format!("sticker pack {pack_id}")))?;
        for s in &pack.stickers {
            self.store
                .uninstall_sticker(viewer, &s.id)
                .await
                .map_err(map_fav_err)?;
        }
        Ok(json!({ "uninstalled": true }))
    }

    async fn sticker_list(&self, viewer: &str) -> Result<Value, FavError> {
        let stickers = self
            .store
            .list_installed_stickers(viewer)
            .await
            .map_err(map_fav_err)?;
        Ok(json!({ "stickers": stickers }))
    }

    async fn sticker_order(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let sticker_id = fav_req_str(p, "sticker_id")?;
        let sort_order = fav_req_i64(p, "sort_order")?;
        let ok = self
            .store
            .reorder_installed(viewer, &sticker_id, sort_order)
            .await
            .map_err(map_fav_err)?;
        if !ok {
            return Err(FavError::NotFound(format!(
                "installed sticker {sticker_id}"
            )));
        }
        Ok(json!({ "ordered": true }))
    }

    async fn sticker_delete(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let sticker_id = fav_req_str(p, "sticker_id")?;
        let removed = self
            .store
            .uninstall_sticker(viewer, &sticker_id)
            .await
            .map_err(map_fav_err)?;
        if !removed {
            return Err(FavError::NotFound(format!(
                "installed sticker {sticker_id}"
            )));
        }
        Ok(json!({ "deleted": true }))
    }

    async fn sticker_send(&self, p: &Value, viewer: &str) -> Result<Value, FavError> {
        let sticker_id = fav_req_str(p, "sticker_id")?;
        let installed = self
            .store
            .is_sticker_installed(viewer, &sticker_id)
            .await
            .map_err(map_fav_err)?;
        if !installed {
            return Err(FavError::NotFound(format!("未安装表情包 {sticker_id}")));
        }
        // 真实消息投递走 G03 messaging.send（kind=sticker）；这里只做安装校验。
        Ok(json!({
            "sent": true,
            "sticker_id": sticker_id,
            "delivery": "via_messaging_send",
        }))
    }
}

/// PG favorites 仓储错误 → 收藏域错误：存储故障保持 500（不折叠成 404）。
fn map_fav_err(e: PgFavoritesError) -> FavError {
    match e {
        PgFavoritesError::Sql(e) => FavError::Internal(format!("PG 存储故障: {e}")),
        PgFavoritesError::NotFound(m) => FavError::NotFound(m),
        PgFavoritesError::Forbidden(m) => FavError::Forbidden(m),
        PgFavoritesError::Conflict(m) => FavError::Conflict(m),
        PgFavoritesError::BadInput(m) => FavError::BadInput(m),
        PgFavoritesError::Internal(m) => FavError::Internal(m),
    }
}

fn fav_req_str(p: &Value, key: &str) -> Result<String, FavError> {
    fav_opt_str(p, key).ok_or_else(|| FavError::BadInput(format!("缺少参数 {key}")))
}

fn fav_opt_str(p: &Value, key: &str) -> Option<String> {
    p.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn fav_req_i64(p: &Value, key: &str) -> Result<i64, FavError> {
    p.get(key)
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
        })
        .ok_or_else(|| FavError::BadInput(format!("缺少整数参数 {key}")))
}

fn fav_i64(p: &Value, key: &str) -> Option<i64> {
    p.get(key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
    })
}

fn fav_limit(p: &Value, default: i64, max: i64) -> i64 {
    p.get("limit")
        .and_then(Value::as_i64)
        .unwrap_or(default)
        .clamp(1, max)
}

fn fav_str_array(p: &Value, key: &str) -> Result<Vec<String>, FavError> {
    p.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .ok_or_else(|| FavError::BadInput(format!("{key} 必须是字符串数组")))
}
