//! G05-04 视频号创作者内容流。
//!
//! * 发布唯一门禁：`media_gate.transcode_succeeded(media_id)`（G04 video_refs.state），
//!   且媒体本人上传；同 (author, media_id) 幂等；
//! * 三种可解释信息流：follow（已关注创作者）/ hot（点赞评论热度）/ recommend
//!   （首版规则排序：未被拉黑 + 发布时间倒序，**不伪造 AI 个性化**）；
//! * 游标分页 `published_at:id`，播放前做可见性/播放权裁决；
//! * 桌面播放器缺失：[`Content::video_play`] 在授权后返回 NOT_IMPLEMENTED，
//!   不返回假播放地址。

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::error::{ContentError, Result};
use crate::model::VIDEO_FEED_MODES;
use crate::visibility::public_content_visible;
use crate::Content;

impl Content {
    /// 发布视频（转码门禁 + 幂等）。
    pub async fn video_publish(
        &self,
        viewer: &str,
        media_id: &str,
        caption: &str,
        duration_ms: i64,
    ) -> Result<Value> {
        if media_id.trim().is_empty() {
            return Err(ContentError::BadInput("media_id 必填".into()));
        }
        if !self.media.owns_uploaded(viewer, media_id).await {
            return Err(ContentError::Forbidden("视频媒体必须是本人上传".into()));
        }
        if !self.media.transcode_succeeded(media_id).await {
            return Err(ContentError::Forbidden(
                "视频尚未转码成功（video_refs.state != succeeded），禁止发布".into(),
            ));
        }
        if caption.chars().count() > 2000 {
            return Err(ContentError::BadInput("文案 ≤2000 字".into()));
        }
        let now = self.now();
        let conn = self.lock();
        // 幂等：同作者同媒体的活跃视频返回第一次结果。
        if let Some(existing) = conn
            .query_row(
                "SELECT id FROM video_posts WHERE author_id=?1 AND media_id=?2 AND state='published'",
                params![viewer, media_id], |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(json!({ "video_id": existing, "id": existing, "idempotent": true }));
        }
        let id = crate::new_id("vid");
        conn.execute(
            "INSERT INTO video_posts(id,author_id,media_id,caption,state,play_url,duration_ms,like_count,comment_count,created_at,published_at)
             VALUES(?1,?2,?3,?4,'published','',?5,0,0,?6,?6)",
            params![id, viewer, media_id, caption, duration_ms, now],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO content_index(id,kind,doc_id,author_id,audience,text,created_at)
             VALUES(?1,'video',?2,?3,'public',?4,?5)",
            params![crate::new_id("ci"), id, viewer, caption, now],
        )?;
        Ok(
            json!({ "video_id": id, "id": id, "published_at": now, "like_count": 0, "comment_count": 0 }),
        )
    }

    /// 创作者信息流（游标分页）。
    pub async fn video_feed(
        &self,
        viewer: &str,
        mode: &str,
        cursor: Option<&str>,
        limit: i64,
    ) -> Result<Value> {
        if !VIDEO_FEED_MODES.contains(&mode) {
            return Err(ContentError::BadInput(format!(
                "非法 feed mode: {mode}（follow/hot/recommend）"
            )));
        }
        let limit = limit.clamp(1, 30);
        let (cur_ts, cur_id) = parse_cursor(cursor);
        let rows: Vec<Value> = {
            let conn = self.lock();
            if mode == "follow" {
                let mut stmt = conn.prepare(
                    "SELECT v.id,v.author_id,v.media_id,v.caption,v.duration_ms,v.like_count,v.comment_count,v.published_at
                     FROM video_posts v JOIN video_follows f ON f.creator_id=v.author_id AND f.user_id=?1
                     WHERE v.state='published' AND (?2 IS NULL OR v.published_at < ?2 OR (v.published_at=?2 AND v.id < ?3))
                     ORDER BY v.published_at DESC, v.id DESC LIMIT ?4",
                )?;
                let mapped = stmt.query_map(params![viewer, cur_ts, cur_id, limit], map_video)?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()?
            } else {
                let batch = (limit * 4).min(120);
                let mut stmt = conn.prepare(
                    "SELECT id,author_id,media_id,caption,duration_ms,like_count,comment_count,published_at
                     FROM video_posts WHERE state='published'
                     AND (?1 IS NULL OR published_at < ?1 OR (published_at=?1 AND id < ?2))
                     ORDER BY published_at DESC, id DESC LIMIT ?3",
                )?;
                let mapped = stmt.query_map(params![cur_ts, cur_id, batch], map_video)?;
                mapped.collect::<rusqlite::Result<Vec<_>>>()?
            }
        };
        let mut candidates = Vec::new();
        for v in rows {
            if self.visible(viewer, &v).await {
                candidates.push(v);
            }
        }
        if mode == "hot" {
            candidates.sort_by(|a, b| {
                let sa = a["like_count"].as_i64().unwrap_or(0)
                    + a["comment_count"].as_i64().unwrap_or(0);
                let sb = b["like_count"].as_i64().unwrap_or(0)
                    + b["comment_count"].as_i64().unwrap_or(0);
                sb.cmp(&sa).then_with(|| {
                    b["published_at"]
                        .as_i64()
                        .unwrap_or(0)
                        .cmp(&a["published_at"].as_i64().unwrap_or(0))
                })
            });
        }
        let items: Vec<Value> = candidates.into_iter().take(limit as usize).collect();
        let next_cursor = next_cursor_from_items(&items);
        Ok(json!({
            "mode": mode,
            "items": items,
            "next_cursor": next_cursor,
            "has_more": items.len() as i64 == limit,
            "ranking": if mode == "recommend" { "rule_time_desc_v1" } else { mode },
        }))
    }

    pub async fn video_detail(&self, viewer: &str, video_id: &str) -> Result<Value> {
        let v = {
            let conn = self.lock();
            conn.query_row(
                "SELECT id,author_id,media_id,caption,duration_ms,like_count,comment_count,published_at FROM video_posts WHERE id=?1 AND state='published'",
                params![video_id], map_video,
            ).optional()?.ok_or_else(|| ContentError::NotFound("视频不存在".into()))?
        };
        if !self.visible(viewer, &v).await {
            return Err(ContentError::NotFound("视频不存在".into()));
        }
        let conn = self.lock();
        let liked = conn
            .query_row(
                "SELECT 1 FROM video_likes WHERE video_id=?1 AND user_id=?2",
                params![video_id, viewer],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        let following = conn
            .query_row(
                "SELECT 1 FROM video_follows WHERE creator_id=?1 AND user_id=?2",
                params![v["author_id"].as_str().unwrap_or(""), viewer],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        let mut out = v;
        out["my_liked"] = json!(liked);
        out["my_following_creator"] = json!(following);
        Ok(out)
    }

    /// 播放权裁决 + 播放器缺失明确 NOT_IMPLEMENTED（不返回假地址）。
    pub async fn video_play(&self, viewer: &str, video_id: &str) -> Result<Value> {
        let v = {
            let conn = self.lock();
            conn.query_row(
                "SELECT id,author_id,media_id,state FROM video_posts WHERE id=?1",
                params![video_id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("视频不存在".into()))?
        };
        if v.3 != "published" || !public_content_visible(viewer, &v.1, &*self.relations).await {
            return Err(ContentError::NotFound("视频不存在或无权播放".into()));
        }
        // 播放权已通过；桌面播放器/转码流由 G04 播放器承担，当前未接入。
        Err(ContentError::NotImplemented(
            "视频播放权已校验，但桌面播放器/转码流播放未接入（G05-04 仅提供创作者流与播放权裁决）；请在 G04 播放器注册后启用 channel.play".into(),
        ))
    }

    pub async fn video_like(&self, viewer: &str, video_id: &str) -> Result<Value> {
        self.assert_video_visible(viewer, video_id).await?;
        self.video_like_tx(viewer, video_id)
    }

    fn video_like_tx(&self, viewer: &str, video_id: &str) -> Result<Value> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO video_likes(video_id,user_id,created_at) VALUES(?1,?2,?3)",
            params![video_id, viewer, self.now()],
        )?;
        let count = recompute_video_likes(&tx, video_id)?;
        tx.commit()?;
        Ok(json!({ "liked": true, "like_count": count }))
    }

    pub async fn video_unlike(&self, viewer: &str, video_id: &str) -> Result<Value> {
        self.assert_video_visible(viewer, video_id).await?;
        self.video_unlike_tx(viewer, video_id)
    }

    fn video_unlike_tx(&self, viewer: &str, video_id: &str) -> Result<Value> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM video_likes WHERE video_id=?1 AND user_id=?2",
            params![video_id, viewer],
        )?;
        let count = recompute_video_likes(&tx, video_id)?;
        tx.commit()?;
        Ok(json!({ "liked": false, "like_count": count }))
    }

    pub async fn video_comment(
        &self,
        viewer: &str,
        video_id: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<Value> {
        let text = text.trim();
        if text.is_empty() || text.chars().count() > 1000 {
            return Err(ContentError::BadInput("评论长度需在 1..=1000".into()));
        }
        self.assert_video_visible(viewer, video_id).await?;
        self.video_comment_tx(viewer, video_id, text, reply_to)
    }

    fn video_comment_tx(
        &self,
        viewer: &str,
        video_id: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<Value> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let (parent_id, depth) = match reply_to {
            Some(pid) if !pid.is_empty() => {
                let (pvid, pdepth): (String, i64) = tx
                    .query_row(
                        "SELECT video_id,depth FROM video_comments WHERE id=?1 AND state='active'",
                        params![pid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| ContentError::BadInput("回复目标评论不存在".into()))?;
                if pvid != video_id {
                    return Err(ContentError::BadInput("reply 必须属于同一条视频".into()));
                }
                if pdepth + 1 > crate::model::COMMENT_MAX_DEPTH {
                    return Err(ContentError::BadInput("评论层级超过上限".into()));
                }
                (pid.to_string(), pdepth + 1)
            }
            _ => (String::new(), 0),
        };
        let cid = crate::new_id("vcmt");
        tx.execute(
            "INSERT INTO video_comments(id,video_id,author_id,parent_id,depth,text,state,created_at) VALUES(?1,?2,?3,?4,?5,?6,'active',?7)",
            params![cid, video_id, viewer, parent_id, depth, text, self.now()],
        )?;
        let count = recompute_video_comments(&tx, video_id)?;
        tx.commit()?;
        Ok(json!({ "comment_id": cid, "id": cid, "depth": depth, "comment_count": count }))
    }

    /// 视频评论列表（旧 `GET /api/videos/{id}/comments` parity）。
    ///
    /// 先做视频可见性裁决（不可见/不存在 → 404 防探测），再按
    /// `(created_at DESC, id DESC)` **复合 keyset** 分页：`cursor` 为上一页最后一条评论
    /// 的 `created_at:id`（可还原，同毫秒跨页不丢/不重），空页返回 `next_cursor=null`。
    /// 每条评论投影 `author_name`（经注入的 [`crate::AuthorNamePort`]，未注入为空串）。
    /// 存储错误经 `?` 上抛为 500，不折叠成空页/404。
    pub async fn video_comments_list(
        &self,
        viewer: &str,
        video_id: &str,
        cursor: Option<&str>,
        limit: i64,
    ) -> Result<Value> {
        self.assert_video_visible(viewer, video_id).await?;
        let conn = self.lock();
        let limit = limit.clamp(1, 100);
        let (cur_ts, cur_id) = parse_cursor(cursor);
        let names = &self.author_names;
        let mut stmt = conn.prepare(
            "SELECT id,video_id,author_id,parent_id,depth,text,created_at
             FROM video_comments
             WHERE video_id=?1 AND state='active'
               AND (?2 IS NULL OR created_at < ?2 OR (created_at = ?2 AND id < ?3))
             ORDER BY created_at DESC, id DESC LIMIT ?4",
        )?;
        let rows = stmt.query_map(params![video_id, cur_ts, cur_id, limit], |r| {
            let author_id = r.get::<_, String>(2)?;
            let author_name = names.author_name(&author_id).unwrap_or_default();
            Ok(json!({
                "id": r.get::<_, String>(0)?,
                "video_id": r.get::<_, String>(1)?,
                "author_id": author_id,
                "author_name": author_name,
                "parent_id": r.get::<_, String>(3)?,
                "depth": r.get::<_, i64>(4)?,
                "text": r.get::<_, String>(5)?,
                "created_at": r.get::<_, i64>(6)?,
            }))
        })?;
        let items = rows.collect::<rusqlite::Result<Vec<_>>>()?;
        // 游标必须可还原 (created_at,id)：取本页最后一条（排序最末）编码，下一页用它
        // 做严格小于的复合 keyset；同毫秒多条评论靠 id 决胜，不会跨页丢失或重复。
        let next_cursor = items.last().and_then(|v| {
            let ts = v["created_at"].as_i64()?;
            let id = v["id"].as_str()?;
            Some(format!("{ts}:{id}"))
        });
        Ok(json!({ "items": items, "next_cursor": next_cursor }))
    }

    /// 删除视频评论（旧 `DELETE /api/videos/{id}/comments/{comment_id}` parity）。
    ///
    /// 视频作者或评论作者可删；软删除（`state='deleted'`）保留分页/计数稳定，
    /// 随后在同一事务内重算 `comment_count`。评论/视频不存在或无权 → 404/403。
    pub fn video_comment_delete(
        &self,
        viewer: &str,
        video_id: &str,
        comment_id: &str,
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let (video_author, comment_author): (String, String) = tx
            .query_row(
                "SELECT v.author_id, c.author_id
                 FROM video_posts v
                 JOIN video_comments c ON c.video_id = v.id
                 WHERE v.id=?1 AND c.id=?2 AND c.state='active'",
                params![video_id, comment_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("评论不存在".into()))?;
        if video_author != viewer && comment_author != viewer {
            return Err(ContentError::Forbidden(
                "只能删除自己的评论或自己视频下的评论".into(),
            ));
        }
        let affected = tx.execute(
            "UPDATE video_comments SET state='deleted'
             WHERE id=?1 AND video_id=?2 AND state='active'",
            params![comment_id, video_id],
        )?;
        if affected == 0 {
            return Err(ContentError::NotFound("评论不存在".into()));
        }
        recompute_video_comments(&tx, video_id)?;
        tx.commit()?;
        Ok(())
    }

    pub fn video_follow(&self, viewer: &str, creator_id: &str) -> Result<Value> {
        if viewer == creator_id {
            return Err(ContentError::BadInput("不能关注自己".into()));
        }
        let conn = self.lock();
        let exists = conn
            .query_row(
                "SELECT 1 FROM video_posts WHERE author_id=?1 LIMIT 1",
                params![creator_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            return Err(ContentError::NotFound("创作者不存在".into()));
        }
        conn.execute(
            "INSERT OR IGNORE INTO video_follows(creator_id,user_id,created_at) VALUES(?1,?2,?3)",
            params![creator_id, viewer, self.now()],
        )?;
        Ok(json!({ "following": true, "creator_id": creator_id }))
    }

    pub fn video_unfollow(&self, viewer: &str, creator_id: &str) -> Result<Value> {
        let conn = self.lock();
        conn.execute(
            "DELETE FROM video_follows WHERE creator_id=?1 AND user_id=?2",
            params![creator_id, viewer],
        )?;
        Ok(json!({ "following": false, "creator_id": creator_id }))
    }

    pub fn video_delete(&self, viewer: &str, video_id: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let author: String = tx
            .query_row(
                "SELECT author_id FROM video_posts WHERE id=?1",
                params![video_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("视频不存在".into()))?;
        if author != viewer {
            return Err(ContentError::Forbidden("只能删除自己的视频".into()));
        }
        tx.execute(
            "UPDATE video_posts SET state='deleted' WHERE id=?1",
            params![video_id],
        )?;
        tx.execute(
            "DELETE FROM content_index WHERE kind='video' AND doc_id=?1",
            params![video_id],
        )?;
        tx.execute(
            "DELETE FROM content_media_refs WHERE kind='video' AND ref_id=?1",
            params![video_id],
        )?;
        self.favorites.revoke_object(&tx, "video", video_id)?;
        tx.commit()?;
        Ok(())
    }

    async fn visible(&self, viewer: &str, v: &Value) -> bool {
        public_content_visible(
            viewer,
            v["author_id"].as_str().unwrap_or_default(),
            &*self.relations,
        )
        .await
    }

    async fn assert_video_visible(&self, viewer: &str, video_id: &str) -> Result<()> {
        let row = {
            let conn = self.lock();
            conn.query_row(
                "SELECT author_id,state FROM video_posts WHERE id=?1",
                params![video_id],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        };
        let Some((author, state)) = row else {
            return Err(ContentError::NotFound("视频不存在".into()));
        };
        if state != "published" || !public_content_visible(viewer, &author, &*self.relations).await
        {
            return Err(ContentError::NotFound("视频不存在".into()));
        }
        Ok(())
    }
}

/// 由本页最后一条视频生成 keyset 游标 `published_at:id`；空页返回 None。
fn next_cursor_from_items(items: &[Value]) -> Option<String> {
    items.last().map(|v| {
        let ts = v["published_at"].as_i64().unwrap_or(0);
        let id = v["id"].as_str().unwrap_or_default();
        format!("{ts}:{id}")
    })
}

fn parse_cursor(cursor: Option<&str>) -> (Option<i64>, Option<String>) {
    match cursor {
        Some(c) if c.contains(':') => {
            let mut it = c.rsplitn(2, ':');
            let id = it.next().map(str::to_string);
            let ts = it.next().and_then(|s| s.parse::<i64>().ok());
            (ts, id)
        }
        _ => (None, None),
    }
}

fn map_video(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "video_id": r.get::<_, String>(0)?, "id": r.get::<_, String>(0)?,
        "author_id": r.get::<_, String>(1)?, "media_id": r.get::<_, String>(2)?,
        "caption": r.get::<_, String>(3)?, "duration_ms": r.get::<_, i64>(4)?,
        "like_count": r.get::<_, i64>(5)?, "comment_count": r.get::<_, i64>(6)?,
        "published_at": r.get::<_, i64>(7)?,
    }))
}

fn recompute_video_likes(tx: &rusqlite::Connection, video_id: &str) -> Result<i64> {
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM video_likes WHERE video_id=?1",
        params![video_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE video_posts SET like_count=?1 WHERE id=?2",
        params![count, video_id],
    )?;
    Ok(count)
}

fn recompute_video_comments(tx: &rusqlite::Connection, video_id: &str) -> Result<i64> {
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM video_comments WHERE video_id=?1 AND state='active'",
        params![video_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE video_posts SET comment_count=?1 WHERE id=?2",
        params![count, video_id],
    )?;
    Ok(count)
}

#[cfg(test)]
mod comment_cursor_tests {
    use super::*;
    use crate::{AuthorNamePort, DenyMedia, DenyRelations, NoopFavoriteRevoke};
    use std::sync::Arc;

    /// 测试用作者名投影：把 author_id 映射成 `name-<id>`，验证读模型投影。
    struct MapNames;
    impl AuthorNamePort for MapNames {
        fn author_name(&self, author_id: &str) -> Option<String> {
            Some(format!("name-{author_id}"))
        }
    }

    fn test_content() -> Content {
        Content::open_with_ports(
            None,
            Arc::new(DenyRelations),
            Arc::new(DenyMedia),
            Arc::new(NoopFavoriteRevoke),
        )
        .expect("in-memory content")
        .with_author_name_port(Arc::new(MapNames))
    }

    /// 直接 SQL 种一条已发布视频（绕过媒体转码门禁，专注评论分页）。
    fn seed_published_video(c: &Content, video_id: &str, author: &str) {
        let conn = c.lock();
        conn.execute(
            "INSERT INTO video_posts(id,author_id,media_id,caption,state,play_url,duration_ms,\
             like_count,comment_count,created_at,published_at) \
             VALUES(?1,?2,'m1','cap','published','',0,0,0,1000,1000)",
            params![video_id, author],
        )
        .expect("seed video");
    }

    fn seed_comment(c: &Content, id: &str, video_id: &str, author: &str, created_at: i64) {
        let conn = c.lock();
        conn.execute(
            "INSERT INTO video_comments(id,video_id,author_id,parent_id,depth,text,state,created_at) \
             VALUES(?1,?2,?3,'',0,?4,'active',?5)",
            params![id, video_id, author, format!("text-{id}"), created_at],
        )
        .expect("seed comment");
    }

    /// 同毫秒（created_at 相同）的多条评论必须靠 `(created_at,id)` 复合游标跨页，
    /// 不丢、不重，且顺序为 created_at DESC, id DESC。
    #[tokio::test]
    async fn same_millisecond_comments_page_without_loss_or_duplication() {
        let c = test_content();
        seed_published_video(&c, "vid1", "alice");
        // 五条评论全部落在同一毫秒 1000，id 字典序 c1..c5；期望 DESC 顺序 c5..c1。
        for i in 1..=5 {
            seed_comment(&c, &format!("c{i}"), "vid1", "alice", 1000);
        }

        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0;
        loop {
            let page = c
                .video_comments_list("carol", "vid1", cursor.as_deref(), 2)
                .await
                .expect("list page");
            let items = page["items"].as_array().expect("items array");
            if items.is_empty() {
                break;
            }
            for it in items {
                seen.push(it["id"].as_str().expect("id").to_string());
                // author_name 经注入端口投影。
                assert_eq!(it["author_name"].as_str(), Some("name-alice"));
            }
            pages += 1;
            if page["next_cursor"].is_null() {
                break;
            }
            cursor = page["next_cursor"].as_str().map(str::to_string);
            assert!(pages <= 10, "分页必须在有限轮内结束");
        }
        assert_eq!(seen, vec!["c5", "c4", "c3", "c2", "c1"]);
        assert_eq!(pages, 3, "5 条 / 每页 2 → 3 页");
    }

    /// 复合游标可还原：用第一页末条 `created_at:id` 作为下一页游标，不重复末条。
    #[tokio::test]
    async fn composite_cursor_resumes_after_last_item() {
        let c = test_content();
        seed_published_video(&c, "vid2", "alice");
        for i in 1..=3 {
            seed_comment(&c, &format!("d{i}"), "vid2", "alice", 2000);
        }
        let first = c
            .video_comments_list("carol", "vid2", None, 2)
            .await
            .unwrap();
        let last_id = first["items"][1]["id"].as_str().unwrap().to_string();
        let cursor = first["next_cursor"].as_str().unwrap().to_string();
        assert!(cursor.ends_with(&format!(":{last_id}")));

        let second = c
            .video_comments_list("carol", "vid2", Some(&cursor), 2)
            .await
            .unwrap();
        let ids: Vec<&str> = second["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["id"].as_str().unwrap())
            .collect();
        // 第二页只含游标之后的 d1，不得重复第一页末条 d2。
        assert_eq!(ids, vec!["d1"]);
    }
}
