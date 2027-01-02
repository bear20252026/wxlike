//! `official.publisher.*` / `official.article.*` 动作的原生 PG 分发（#682 PR2.5 §9.3④）。

use serde_json::{json, Value};

use crate::error::ContentError;
use crate::model::ARTICLE_REACTIONS;
use crate::pg_store::PgArticle;
use crate::pg_store_publishers::PgPublisher;
use crate::visibility::public_content_visible;

use super::{map_pg_err, p_i64, p_str, page_limit, req_str, PgContentDispatcher};

pub(crate) async fn handle(
    d: &PgContentDispatcher,
    action: &str,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    match action {
        "official.publisher.create" => publisher_create(d, p, viewer).await,
        "official.publisher.list" => publisher_list(d, p, viewer).await,
        "official.publisher.get" => publisher_get(d, p, viewer).await,
        "official.publisher.follow" => publisher_follow(d, p, viewer).await,
        "official.publisher.unfollow" => publisher_unfollow(d, p, viewer).await,
        "official.publisher.articles" => publisher_articles(d, p, viewer).await,
        "official.publisher.unread" => publisher_unread(d, p, viewer).await,
        "official.article.create" => article_create(d, p, viewer).await,
        "official.article.update" => article_update(d, p, viewer).await,
        "official.article.get" => article_get(d, p, viewer).await,
        "official.article.read" => article_read(d, p, viewer).await,
        "official.article.react" => article_react(d, p, viewer).await,
        "official.article.delete" => article_delete(d, p, viewer).await,
        other => Err(ContentError::NotImplemented(format!(
            "PG official action 未注册: {other}"
        ))),
    }
}

fn publisher_json(x: &PgPublisher) -> Value {
    json!({
        "id": x.id, "owner_id": x.owner_id, "name": x.name, "bio": x.bio,
        "created_at": x.created_at,
    })
}

fn article_json(a: &PgArticle) -> Value {
    let doc = serde_json::from_str::<Value>(&a.doc_json).unwrap_or_else(|_| json!({}));
    json!({
        "id": a.id,
        "publisher_id": a.publisher_id,
        "author_id": a.author_id,
        "title": a.title,
        "doc": doc,
        "body_html": a.body_html,
        "state": a.state,
        "version": a.version,
        "seq": a.seq,
        "created_at": a.created_at,
        "updated_at": a.updated_at,
        "published_at": a.published_at,
    })
}

/// 文章读/互动可见性闸：存在 + (`published` 或作者本人) + 未被作者拉黑；
/// 不存在/草稿越权/被拉黑统一 404 防探测（与视频 `assert_video_visible` 同思路）。
async fn assert_article_visible(
    d: &PgContentDispatcher,
    viewer: &str,
    article_id: &str,
) -> Result<PgArticle, ContentError> {
    let a = d
        .store
        .get_article(article_id)
        .await
        .map_err(map_pg_err)?
        .ok_or_else(|| ContentError::NotFound(format!("article {article_id}")))?;
    if a.state != "published" && a.author_id != viewer {
        return Err(ContentError::NotFound(format!("article {article_id}")));
    }
    if !public_content_visible(viewer, &a.author_id, &*d.relations).await {
        return Err(ContentError::NotFound(format!("article {article_id}")));
    }
    Ok(a)
}

async fn publisher_create(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let name = req_str(p, "name")?;
    let bio = p_str(p, "bio").unwrap_or("").to_string();
    let pub_row = d
        .store
        .create_publisher(viewer, &name, &bio)
        .await
        .map_err(map_pg_err)?;
    Ok(publisher_json(&pub_row))
}

async fn publisher_list(
    d: &PgContentDispatcher,
    p: &Value,
    _viewer: &str,
) -> Result<Value, ContentError> {
    let q = p_str(p, "q").unwrap_or("");
    let limit = page_limit(p);
    let rows = d
        .store
        .list_publishers(q, limit)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "items": rows.iter().map(publisher_json).collect::<Vec<_>>() }))
}

async fn publisher_get(
    d: &PgContentDispatcher,
    p: &Value,
    _viewer: &str,
) -> Result<Value, ContentError> {
    let publisher_id = req_str(p, "publisher_id")?;
    let row = d
        .store
        .get_publisher(&publisher_id)
        .await
        .map_err(map_pg_err)?
        .ok_or_else(|| ContentError::NotFound(format!("publisher {publisher_id}")))?;
    Ok(publisher_json(&row))
}

async fn publisher_follow(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let publisher_id = req_str(p, "publisher_id")?;
    d.store
        .follow_publisher(viewer, &publisher_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "followed": true, "publisher_id": publisher_id }))
}

async fn publisher_unfollow(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let publisher_id = req_str(p, "publisher_id")?;
    let removed = d
        .store
        .unfollow_publisher(viewer, &publisher_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "unfollowed": removed, "publisher_id": publisher_id }))
}

async fn publisher_articles(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let publisher_id = req_str(p, "publisher_id")?;
    let state = p_str(p, "state");
    let limit = page_limit(p);
    let offset = p_i64(p, "offset").unwrap_or(0).max(0);
    // B2 修复：viewer 传入仓储，SQL 强制 (published OR author=viewer)，非属主 state=draft 不泄漏。
    let rows = d
        .store
        .list_articles_by_publisher(&publisher_id, viewer, state, limit, offset)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({
        "publisher_id": publisher_id,
        "items": rows.iter().map(article_json).collect::<Vec<_>>(),
        "limit": limit, "offset": offset,
    }))
}

async fn publisher_unread(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let publisher_id = req_str(p, "publisher_id")?;
    let n = d
        .store
        .publisher_unread_count(viewer, &publisher_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "publisher_id": publisher_id, "unread": n }))
}

async fn article_create(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let title = req_str(p, "title")?;
    let doc_json = p
        .get("doc")
        .map(|v| v.to_string())
        .unwrap_or_else(|| "{}".to_string());
    let body_html = p_str(p, "body_html").unwrap_or("").to_string();
    let publish = super::p_bool(p, "publish");
    // 未显式指定公众号时，为当前用户幂等创建/复用一个主体。
    let publisher_id = match p_str(p, "publisher_id") {
        Some(id) => id.to_string(),
        None => {
            let pub_row = d
                .store
                .create_publisher(viewer, &format!("{viewer} 的公众号"), "")
                .await
                .map_err(map_pg_err)?;
            pub_row.id
        }
    };
    // 写 IDOR 防护：无论客户端显式传入还是自动创建，都校验公众号归属
    // （自动创建的主体 owner 必为 viewer；显式传入他人 publisher_id → 403，不存在 → 404）。
    let publisher = d
        .store
        .get_publisher(&publisher_id)
        .await
        .map_err(map_pg_err)?
        .ok_or_else(|| ContentError::NotFound(format!("publisher {publisher_id}")))?;
    if publisher.owner_id != viewer {
        return Err(ContentError::Forbidden("只能在自己的发布者下发文".into()));
    }
    // 统一 5 参 draft 创建（列与迁移对齐）；需要直接发布时再走 publish_article 状态机。
    let mut article = d
        .store
        .create_article(&publisher_id, viewer, &title, &doc_json, &body_html)
        .await
        .map_err(map_pg_err)?;
    if publish {
        d.store
            .publish_article(&article.id, &publisher_id)
            .await
            .map_err(map_pg_err)?;
        article = d
            .store
            .get_article(&article.id)
            .await
            .map_err(map_pg_err)?
            .ok_or_else(|| ContentError::NotFound("文章发布后缺失".into()))?;
    }
    Ok(article_json(&article))
}

async fn article_update(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let article_id = req_str(p, "article_id")?;
    let title = req_str(p, "title")?;
    let doc_json = p
        .get("doc")
        .map(|v| v.to_string())
        .unwrap_or_else(|| "{}".to_string());
    let expected_version = p_i64(p, "expected_version").unwrap_or(1);
    let publish = super::p_bool(p, "publish");
    let article = d
        .store
        .update_article(
            &article_id,
            viewer,
            &title,
            &doc_json,
            expected_version,
            publish,
        )
        .await
        .map_err(map_pg_err)?;
    Ok(article_json(&article))
}

async fn article_get(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let article_id = req_str(p, "article_id")?;
    let a = assert_article_visible(d, viewer, &article_id).await?;
    Ok(article_json(&a))
}

async fn article_read(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let article_id = req_str(p, "article_id")?;
    assert_article_visible(d, viewer, &article_id).await?;
    d.store
        .mark_article_read(viewer, &article_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "read": true, "article_id": article_id }))
}

async fn article_react(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let article_id = req_str(p, "article_id")?;
    let kind = req_str(p, "kind")?;
    if !ARTICLE_REACTIONS.contains(&kind.as_str()) {
        return Err(ContentError::BadInput(format!("非法 reaction: {kind}")));
    }
    assert_article_visible(d, viewer, &article_id).await?;
    d.store
        .react_article(viewer, &article_id, &kind)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "reacted": true, "article_id": article_id, "kind": kind }))
}

async fn article_delete(
    d: &PgContentDispatcher,
    p: &Value,
    viewer: &str,
) -> Result<Value, ContentError> {
    let article_id = req_str(p, "article_id")?;
    d.store
        .delete_article(viewer, &article_id)
        .await
        .map_err(map_pg_err)?;
    Ok(json!({ "deleted": true, "article_id": article_id }))
}
