//! G05-01 朋友圈 / 相册 / 可见性。
//!
//! 真实约束：
//! * 可见性读时裁决（[`crate::visibility::moment_visible`]），拉黑双向失效；
//! * 点赞唯一（moment_likes 主键），like_count 在事务内按表重算，不做前端 +1；
//! * 评论层级上限 2，reply 必须属于同一条朋友圈；
//! * 删帖同事务清 content_index、content_media_refs，并经 [`FavoriteRevokePort`]
//!   撤对象收藏（挂载层用同一连接实现，保证无异步窗口）；
//! * 草稿 media 必须已存在（上传闸），发布成功删草稿。

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use crate::error::{ContentError, Result};
use crate::model::{MOMENT_MAX_MEDIA, MOMENT_VISIBILITIES};
use crate::visibility::moment_visible;
use crate::Content;

/// 对象收藏撤权端口（G05-03）。挂载层用**同一 SQLite 连接/事务**实现，
/// 使「删帖 → 撤收藏」同事务；默认 noop 表示未接入（不假装撤权成功）。
pub trait FavoriteRevokePort: Send + Sync {
    fn revoke_object(&self, _conn: &Connection, _kind: &str, _source_id: &str) -> Result<u64> {
        Ok(0)
    }
}
pub struct NoopFavoriteRevoke;
impl FavoriteRevokePort for NoopFavoriteRevoke {}

impl Content {
    /// 发布朋友圈。
    pub async fn moment_publish(&self, viewer: &str, p: &Value) -> Result<Value> {
        let text = p.get("text").and_then(Value::as_str).unwrap_or("");
        validate_moment_text(text)?;
        let (visibility, audience_group) = parse_visibility(p)?;
        let media_ids = parse_media_ids(p)?;
        if media_ids.len() > MOMENT_MAX_MEDIA {
            return Err(ContentError::BadInput(format!(
                "最多 {MOMENT_MAX_MEDIA} 张图"
            )));
        }
        // 与旧 moments 发布校验对齐：正文（trim 后）与媒体不能同时为空；纯媒体动态仍允许。
        if text.trim().is_empty() && media_ids.is_empty() {
            return Err(ContentError::BadInput(
                "朋友圈正文与媒体不能同时为空".into(),
            ));
        }
        self.assert_media_owned(viewer, &media_ids, "媒体必须是本人上传且已通过上传闸")
            .await?;

        let now = self.now();
        let draft_id = p.get("draft_id").and_then(Value::as_str);
        self.moment_publish_tx(
            viewer,
            text,
            &visibility,
            &audience_group,
            &media_ids,
            now,
            draft_id,
        )
    }

    fn moment_publish_tx(
        &self,
        viewer: &str,
        text: &str,
        visibility: &str,
        audience_group: &str,
        media_ids: &[String],
        now: i64,
        draft_id: Option<&str>,
    ) -> Result<Value> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let (moment_id, idempotent) = insert_published_moment(
            &tx,
            viewer,
            text,
            visibility,
            audience_group,
            media_ids,
            now,
            draft_id,
        )?;
        if idempotent {
            // 只读幂等命中：不提交（事务随 drop 回滚），与历史提前 return 等价。
            return Ok(json!({ "moment_id": moment_id, "id": moment_id, "idempotent": true }));
        }
        tx.commit()?;
        Ok(json!({
            "moment_id": moment_id,
            "id": moment_id,
            "created_at": now,
            "like_count": 0,
            "comment_count": 0,
        }))
    }

    /// 保存草稿（允许空内容，但 media 必须已存在）。
    pub async fn moment_draft_save(&self, viewer: &str, p: &Value) -> Result<Value> {
        let text = p.get("text").and_then(Value::as_str).unwrap_or("");
        let (visibility, audience_group) = parse_visibility(p)?;
        let media_ids = parse_media_ids(p)?;
        self.assert_media_owned(viewer, &media_ids, "草稿媒体必须是本人上传")
            .await?;
        let now = self.now();
        let id = p
            .get("draft_id")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| crate::new_id("mdr"));
        let media_json = serde_json::to_string(&media_ids).unwrap_or_else(|_| "[]".into());
        let conn = self.lock();
        // 覆盖已有草稿时必须限定 author_id：否则任意用户传入他人 draft_id 即可覆盖其
        // 草稿（#654 HIGH content IDOR）。冲突但属主不符时 DO UPDATE 的 WHERE 不成立、
        // 影响 0 行，此时显式报错，不静默返回成功。
        let affected = conn.execute(
            "INSERT INTO moment_drafts(id,author_id,text,visibility,audience_group,media_ids,created_at,updated_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?7)
             ON CONFLICT(id) DO UPDATE SET text=excluded.text, visibility=excluded.visibility,
                audience_group=excluded.audience_group, media_ids=excluded.media_ids, updated_at=excluded.updated_at
             WHERE moment_drafts.author_id = excluded.author_id",
            params![id, viewer, text, visibility, audience_group, media_json, now],
        )?;
        if affected == 0 {
            return Err(ContentError::NotFound("草稿不存在或无权修改".into()));
        }
        Ok(json!({ "draft_id": id, "id": id, "updated_at": now }))
    }

    pub fn moment_draft_list(&self, viewer: &str) -> Result<Value> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id,text,visibility,audience_group,media_ids,updated_at FROM moment_drafts WHERE author_id=?1 ORDER BY updated_at DESC",
        )?;
        let rows = stmt.query_map(params![viewer], |r| {
            let media: String = r.get(4)?;
            Ok(json!({
                "draft_id": r.get::<_, String>(0)?,
                "text": r.get::<_, String>(1)?,
                "visibility": r.get::<_, String>(2)?,
                "audience_group": r.get::<_, String>(3)?,
                "media_ids": serde_json::from_str::<Vec<String>>(&media).unwrap_or_default(),
                "updated_at": r.get::<_, i64>(5)?,
            }))
        })?;
        Ok(json!({ "items": rows.collect::<rusqlite::Result<Vec<_>>>()? }))
    }

    pub fn moment_draft_delete(&self, viewer: &str, draft_id: &str) -> Result<()> {
        let conn = self.lock();
        let n = conn.execute(
            "DELETE FROM moment_drafts WHERE id=?1 AND author_id=?2",
            params![draft_id, viewer],
        )?;
        if n == 0 {
            return Err(ContentError::NotFound("草稿不存在".into()));
        }
        Ok(())
    }

    /// 朋友圈时间线：仅自己 + 好友（陌生人 Public 不进 feed），读时过滤。
    ///
    /// 排序与翻页游标对齐旧 moments 契约：最新在前（按插入序 `rowid DESC`，同毫秒
    /// 不并列、不丢行），`since` 传上一页 `next_cursor`（即上一页末行 `seq`/rowid），
    /// 取更早的行。游标是单调整数，不是时间戳，避免同毫秒多条动态翻页漏行。
    pub async fn moment_feed(&self, viewer: &str, since: Option<i64>, limit: i64) -> Result<Value> {
        let limit = limit.clamp(1, 50);
        let batch = (limit * 4).min(200);
        let rows: Vec<Value> = {
            let conn = self.lock();
            let mut stmt = conn.prepare(
                "SELECT id,author_id,text,visibility,audience_group,media_ids,like_count,comment_count,created_at,rowid
                 FROM moments WHERE state='active' AND (?1 IS NULL OR rowid < ?1)
                 ORDER BY rowid DESC LIMIT ?2",
            )?;
            let mapped = stmt.query_map(params![since, batch], map_moment)?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut items = Vec::new();
        let mut last_seq: Option<i64> = None;
        let rel = &*self.relations;
        for m in rows {
            last_seq = m["seq"].as_i64();
            if moment_visible(
                viewer,
                m["author_id"].as_str().unwrap_or_default(),
                m["visibility"].as_str().unwrap_or_default(),
                m["audience_group"].as_str().unwrap_or_default(),
                rel,
            )
            .await
            {
                items.push(m);
                if items.len() as i64 >= limit {
                    break;
                }
            }
        }
        let next_cursor = items.last().and_then(|m| m["seq"].as_i64()).or(last_seq);
        Ok(json!({
            "items": items,
            "moments": items,
            "next_cursor": next_cursor,
            "has_more": items.len() as i64 == limit,
        }))
    }

    /// 朋友圈详情（含评论）；无权/不存在统一 404（防探测）。
    pub async fn moment_detail(&self, viewer: &str, moment_id: &str) -> Result<Value> {
        let m = {
            let conn = self.lock();
            conn.query_row(
                "SELECT id,author_id,text,visibility,audience_group,media_ids,like_count,comment_count,created_at,rowid
                 FROM moments WHERE id=?1 AND state='active'",
                params![moment_id],
                map_moment,
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("朋友圈不存在".into()))?
        };
        let author = m["author_id"].as_str().unwrap_or_default();
        if !moment_visible(
            viewer,
            author,
            m["visibility"].as_str().unwrap_or_default(),
            m["audience_group"].as_str().unwrap_or_default(),
            &*self.relations,
        )
        .await
        {
            return Err(ContentError::NotFound("朋友圈不存在".into()));
        }
        let comments = {
            let conn = self.lock();
            let mut cstmt = conn.prepare(
                "SELECT id,author_id,parent_id,depth,text,created_at FROM moment_comments
                 WHERE moment_id=?1 AND state='active' ORDER BY created_at ASC",
            )?;
            let rows: Vec<Value> = cstmt
                .query_map(params![moment_id], |r| {
                    Ok(json!({
                        "comment_id": r.get::<_, String>(0)?,
                        "author_id": r.get::<_, String>(1)?,
                        "reply_to_comment_id": r.get::<_, String>(2)?,
                        "depth": r.get::<_, i64>(3)?,
                        "text": r.get::<_, String>(4)?,
                        "created_at": r.get::<_, i64>(5)?,
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        let mut out = m;
        out["comments"] = json!(comments);
        Ok(out)
    }

    /// 删除朋友圈（仅作者）：同事务清索引/媒体引用/撤对象收藏。
    pub fn moment_delete(&self, viewer: &str, moment_id: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let author: String = tx
            .query_row(
                "SELECT author_id FROM moments WHERE id=?1 AND state='active'",
                params![moment_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("朋友圈不存在".into()))?;
        if author != viewer {
            return Err(ContentError::Forbidden("只能删除自己的朋友圈".into()));
        }
        let now = self.now();
        tx.execute(
            "UPDATE moments SET state='deleted', deleted_at=?1, updated_at=?1 WHERE id=?2",
            params![now, moment_id],
        )?;
        tx.execute(
            "DELETE FROM content_index WHERE kind='moment' AND doc_id=?1",
            params![moment_id],
        )?;
        tx.execute(
            "DELETE FROM content_media_refs WHERE kind='moment' AND ref_id=?1",
            params![moment_id],
        )?;
        // 撤对象收藏（同一事务；挂载层注入共享连接实现）。
        self.favorites.revoke_object(&tx, "moment", moment_id)?;
        tx.commit()?;
        Ok(())
    }

    /// 点赞（幂等）：唯一主键 + 事务内重算计数。
    pub async fn moment_like(&self, viewer: &str, moment_id: &str) -> Result<Value> {
        self.assert_moment_visible(viewer, moment_id).await?;
        self.moment_like_tx(viewer, moment_id)
    }

    /// 点赞的 SQLite 事务段（同步短临界区，不跨 await 持锁）。
    fn moment_like_tx(&self, viewer: &str, moment_id: &str) -> Result<Value> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO moment_likes(moment_id,user_id,created_at) VALUES(?1,?2,?3)",
            params![moment_id, viewer, self.now()],
        )?;
        let count = recompute_moment_likes(&tx, moment_id)?;
        tx.commit()?;
        Ok(json!({ "liked": true, "like_count": count }))
    }

    pub async fn moment_unlike(&self, viewer: &str, moment_id: &str) -> Result<Value> {
        self.assert_moment_visible(viewer, moment_id).await?;
        self.moment_unlike_tx(viewer, moment_id)
    }

    fn moment_unlike_tx(&self, viewer: &str, moment_id: &str) -> Result<Value> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.execute(
            "DELETE FROM moment_likes WHERE moment_id=?1 AND user_id=?2",
            params![moment_id, viewer],
        )?;
        let count = recompute_moment_likes(&tx, moment_id)?;
        tx.commit()?;
        Ok(json!({ "liked": false, "like_count": count }))
    }

    /// 评论（层级 ≤2，reply 必须同一条朋友圈）。
    pub async fn moment_comment(
        &self,
        viewer: &str,
        moment_id: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<Value> {
        let text = text.trim();
        validate_moment_comment_text(text)?;
        self.assert_moment_visible(viewer, moment_id).await?;
        self.moment_comment_tx(viewer, moment_id, text, reply_to)
    }

    fn moment_comment_tx(
        &self,
        viewer: &str,
        moment_id: &str,
        text: &str,
        reply_to: Option<&str>,
    ) -> Result<Value> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let (parent_id, depth) = resolve_comment_parent(&tx, moment_id, reply_to)?;
        let cid = crate::new_id("cmt");
        let now = self.now();
        tx.execute(
            "INSERT INTO moment_comments(id,moment_id,author_id,parent_id,depth,text,state,created_at)
             VALUES(?1,?2,?3,?4,?5,?6,'active',?7)",
            params![cid, moment_id, viewer, parent_id, depth, text, now],
        )?;
        let count = recompute_moment_comments(&tx, moment_id)?;
        // 通知作者（事务内、dedupe 去重；评论不去重，每条各一通知）。
        notify_moment_comment(&tx, moment_id, viewer, text)?;
        tx.commit()?;
        Ok(json!({ "comment_id": cid, "id": cid, "depth": depth, "comment_count": count }))
    }

    pub fn moment_comment_delete(
        &self,
        viewer: &str,
        moment_id: &str,
        comment_id: &str,
    ) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let (author, cauthor): (String, String) = tx.query_row(
            "SELECT m.author_id, c.author_id FROM moments m JOIN moment_comments c ON c.moment_id=m.id
             WHERE m.id=?1 AND c.id=?2 AND c.state='active'",
            params![moment_id, comment_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        ).optional()?.ok_or_else(|| ContentError::NotFound("评论不存在".into()))?;
        if author != viewer && cauthor != viewer {
            return Err(ContentError::Forbidden(
                "只能删除自己的评论或自己朋友圈下的评论".into(),
            ));
        }
        tx.execute(
            "UPDATE moment_comments SET state='deleted' WHERE id=?1",
            params![comment_id],
        )?;
        recompute_moment_comments(&tx, moment_id)?;
        tx.commit()?;
        Ok(())
    }

    /// 相册：按 owner 取其带媒体的朋友圈，逐条读时授权。
    pub async fn moment_album(&self, viewer: &str, owner_id: &str, limit: i64) -> Result<Value> {
        let rows: Vec<Value> = {
            let conn = self.lock();
            let mut stmt = conn.prepare(
                "SELECT id,author_id,text,visibility,audience_group,media_ids,like_count,comment_count,created_at,rowid
                 FROM moments WHERE state='active' AND author_id=?1 AND media_ids <> '[]'
                 ORDER BY created_at DESC, rowid DESC LIMIT ?2",
            )?;
            let mapped = stmt.query_map(params![owner_id, limit.clamp(1, 100)], map_moment)?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut items = Vec::new();
        let rel = &*self.relations;
        for m in rows {
            if moment_visible(
                viewer,
                owner_id,
                m["visibility"].as_str().unwrap_or_default(),
                m["audience_group"].as_str().unwrap_or_default(),
                rel,
            )
            .await
            {
                items.push(m);
            }
        }
        Ok(json!({ "items": items, "owner_id": owner_id }))
    }

    /// 校验一批媒体均为 viewer 本人上传（发布与草稿共用，错误文案按场景区分）。
    async fn assert_media_owned(
        &self,
        viewer: &str,
        media_ids: &[String],
        denied: &str,
    ) -> Result<()> {
        for mid in media_ids {
            if !self.media.owns_uploaded(viewer, mid).await {
                return Err(ContentError::Forbidden(denied.to_string()));
            }
        }
        Ok(())
    }

    /// 断言朋友圈对 viewer 可见（点赞/评论前）；不存在/无权统一 404。
    async fn assert_moment_visible(&self, viewer: &str, moment_id: &str) -> Result<()> {
        let row = {
            let conn = self.lock();
            conn.query_row(
                "SELECT author_id,visibility,audience_group,state FROM moments WHERE id=?1",
                params![moment_id],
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
        };
        let Some((author, vis, group, state)) = row else {
            return Err(ContentError::NotFound("朋友圈不存在".into()));
        };
        if state != "active"
            || !moment_visible(viewer, &author, &vis, &group, &*self.relations).await
        {
            return Err(ContentError::NotFound("朋友圈不存在".into()));
        }
        Ok(())
    }
}

fn parse_media_ids(p: &Value) -> Result<Vec<String>> {
    match p.get("media_ids") {
        Some(Value::Array(a)) => Ok(a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()),
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(vec![s.trim().to_string()]),
        _ => Ok(Vec::new()),
    }
}

/// 解析并校验朋友圈/草稿共用的可见性字段，返回 `(visibility, audience_group)`。
fn parse_visibility(p: &Value) -> Result<(String, String)> {
    // 与旧 moments 契约一致：缺省可见性是 friends（非公开），不得默认泄为 public。
    let visibility = p
        .get("visibility")
        .and_then(Value::as_str)
        .unwrap_or("friends");
    if !MOMENT_VISIBILITIES.contains(&visibility) {
        return Err(ContentError::BadInput(format!(
            "非法 visibility: {visibility}"
        )));
    }
    let audience_group = p
        .get("audience_group")
        .and_then(Value::as_str)
        .unwrap_or("");
    if visibility == "groups" && audience_group.trim().is_empty() {
        return Err(ContentError::BadInput(
            "visibility=groups 时 audience_group 必填".into(),
        ));
    }
    Ok((visibility.to_string(), audience_group.to_string()))
}

/// 发布正文长度规则（最长 5000 字）。
fn validate_moment_text(text: &str) -> Result<()> {
    if text.chars().count() > 5000 {
        return Err(ContentError::BadInput("text 最长 5000 字".into()));
    }
    if text.contains(|c: char| c.is_control() && c != '\n') {
        return Err(ContentError::BadInput("text 含非法控制字符".into()));
    }
    Ok(())
}

/// 评论正文长度规则（1..=1000 字，trim 后判定）。
fn validate_moment_comment_text(text: &str) -> Result<()> {
    if text.is_empty() || text.chars().count() > 1000 {
        return Err(ContentError::BadInput("评论长度需在 1..=1000".into()));
    }
    Ok(())
}

/// 幂等查询：同作者 + 同 media 集合 + 同正文的活跃朋友圈是否已存在。
fn find_existing_published_moment(
    tx: &Transaction<'_>,
    viewer: &str,
    media_json: &str,
    text: &str,
) -> Result<Option<String>> {
    Ok(tx
        .query_row(
            "SELECT id FROM moments WHERE author_id=?1 AND state='active' AND media_ids=?2 AND text=?3 ORDER BY created_at ASC LIMIT 1",
            params![viewer, media_json, text],
            |r| r.get::<_, String>(0),
        )
        .optional()?)
}

/// 写入朋友圈主行与公开内容索引（好友/分组内容也落索引，检索时逐条授权后才出 snippet）。
fn insert_moment_row_and_index(
    tx: &Transaction<'_>,
    id: &str,
    viewer: &str,
    text: &str,
    visibility: &str,
    audience_group: &str,
    media_json: &str,
    now: i64,
) -> Result<()> {
    tx.execute(
        "INSERT INTO moments(id,author_id,text,visibility,audience_group,media_ids,state,like_count,comment_count,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,?6,'active',0,0,?7,?7)",
        params![id, viewer, text, visibility, audience_group, media_json, now],
    )?;
    tx.execute(
        "INSERT OR REPLACE INTO content_index(id,kind,doc_id,author_id,audience,text,created_at)
         VALUES(?1,'moment',?2,?3,?4,?5,?6)",
        params![crate::new_id("ci"), id, viewer, visibility, text, now],
    )?;
    Ok(())
}

/// 写入朋友圈媒体引用（INSERT OR IGNORE，重复引用不报错）。
fn insert_moment_media_refs(
    tx: &Transaction<'_>,
    viewer: &str,
    moment_id: &str,
    media_ids: &[String],
    now: i64,
) -> Result<()> {
    for mid in media_ids {
        tx.execute(
            "INSERT OR IGNORE INTO content_media_refs(id,owner_id,media_id,kind,ref_id,created_at)
             VALUES(?1,?2,?3,'moment',?4,?5)",
            params![crate::new_id("cmr"), viewer, mid, moment_id, now],
        )?;
    }
    Ok(())
}

/// 在事务内写入一条已发布朋友圈（幂等查询 + 主行/索引/媒体引用 + 草稿清理）。
///
/// 返回 `(moment_id, idempotent)`：同作者+同媒体集合+同正文的活跃朋友圈重复提交时
/// 命中既有记录，`idempotent=true` 且不做任何写入（调用方据此跳过 commit）。
fn insert_published_moment(
    tx: &Transaction<'_>,
    viewer: &str,
    text: &str,
    visibility: &str,
    audience_group: &str,
    media_ids: &[String],
    now: i64,
    draft_id: Option<&str>,
) -> Result<(String, bool)> {
    let media_json = serde_json::to_string(media_ids).unwrap_or_else(|_| "[]".into());
    if !media_ids.is_empty() {
        if let Some(existing) = find_existing_published_moment(tx, viewer, &media_json, text)? {
            return Ok((existing, true));
        }
    }

    let id = crate::new_id("mom");
    insert_moment_row_and_index(
        tx,
        &id,
        viewer,
        text,
        visibility,
        audience_group,
        &media_json,
        now,
    )?;
    insert_moment_media_refs(tx, viewer, &id, media_ids, now)?;
    // 从草稿发布：成功后删草稿。
    if let Some(draft_id) = draft_id {
        tx.execute(
            "DELETE FROM moment_drafts WHERE id=?1 AND author_id=?2",
            params![draft_id, viewer],
        )?;
    }
    Ok((id, false))
}

/// 解析评论的回复目标：无回复返回 `(空父 id, 深度 0)`；否则校验目标存在、
/// 属于同一条朋友圈且层级未超上限，返回 `(父评论 id, 新深度)`。
fn resolve_comment_parent(
    tx: &Transaction<'_>,
    moment_id: &str,
    reply_to: Option<&str>,
) -> Result<(String, i64)> {
    let Some(pid) = reply_to.filter(|p| !p.is_empty()) else {
        return Ok((String::new(), 0));
    };
    let (pmid, pdepth): (String, i64) = tx
        .query_row(
            "SELECT moment_id, depth FROM moment_comments WHERE id=?1 AND state='active'",
            params![pid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| ContentError::BadInput("回复目标评论不存在".into()))?;
    if pmid != moment_id {
        return Err(ContentError::BadInput(
            "reply 目标必须属于同一条朋友圈".into(),
        ));
    }
    if pdepth + 1 > crate::model::COMMENT_MAX_DEPTH {
        return Err(ContentError::BadInput(
            "评论层级超过上限（最多回复一层）".into(),
        ));
    }
    Ok((pid.to_string(), pdepth + 1))
}

/// 评论落库后通知朋友圈作者（事务内；作者自评不通知）。
fn notify_moment_comment(
    tx: &Transaction<'_>,
    moment_id: &str,
    viewer: &str,
    text: &str,
) -> Result<()> {
    let author: String = tx.query_row(
        "SELECT author_id FROM moments WHERE id=?1",
        params![moment_id],
        |r| r.get(0),
    )?;
    if author != viewer {
        crate::notifications::notify_in_tx(
            tx,
            &author,
            "moment_comment",
            viewer,
            "moment",
            moment_id,
            text,
            "",
        )?;
    }
    Ok(())
}

fn map_moment(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    let media: String = r.get(5)?;
    Ok(json!({
        "moment_id": r.get::<_, String>(0)?,
        "id": r.get::<_, String>(0)?,
        "author_id": r.get::<_, String>(1)?,
        "text": r.get::<_, String>(2)?,
        "visibility": r.get::<_, String>(3)?,
        "audience_group": r.get::<_, String>(4)?,
        "media_ids": serde_json::from_str::<Vec<String>>(&media).unwrap_or_default(),
        "like_count": r.get::<_, i64>(6)?,
        "comment_count": r.get::<_, i64>(7)?,
        "created_at": r.get::<_, i64>(8)?,
        "seq": r.get::<_, i64>(9)?,
    }))
}

fn recompute_moment_likes(tx: &Connection, moment_id: &str) -> Result<i64> {
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM moment_likes WHERE moment_id=?1",
        params![moment_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE moments SET like_count=?1 WHERE id=?2",
        params![count, moment_id],
    )?;
    Ok(count)
}

fn recompute_moment_comments(tx: &Connection, moment_id: &str) -> Result<i64> {
    let count: i64 = tx.query_row(
        "SELECT COUNT(*) FROM moment_comments WHERE moment_id=?1 AND state='active'",
        params![moment_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "UPDATE moments SET comment_count=?1 WHERE id=?2",
        params![count, moment_id],
    )?;
    Ok(count)
}

#[cfg(test)]
mod security_tests {
    use super::*;

    /// #654 HIGH content IDOR：草稿覆盖必须限定 author_id，他人 draft_id 不可被覆盖。
    #[tokio::test]
    async fn draft_save_cannot_overwrite_other_users_draft() {
        let content = Content::in_memory().unwrap();
        let alice = content
            .moment_draft_save("alice", &json!({"text": "alice 草稿"}))
            .await
            .unwrap();
        let draft_id = alice["draft_id"].as_str().unwrap().to_string();

        // bob 传入 alice 的 draft_id 尝试覆盖：UPSERT 的 author_id 守卫使影响 0 行 → 报错。
        let cross = content
            .moment_draft_save("bob", &json!({"text": "bob 篡改", "draft_id": draft_id}))
            .await;
        assert!(cross.is_err(), "跨用户覆盖草稿必须拒绝");

        // 原草稿属主与内容未被篡改。
        let row: (String, String) = content
            .lock()
            .query_row(
                "SELECT author_id, text FROM moment_drafts WHERE id=?1",
                params![draft_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(row.0, "alice");
        assert_eq!(row.1, "alice 草稿");

        // 属主本人用同一 draft_id 覆盖成功。
        let updated = content
            .moment_draft_save(
                "alice",
                &json!({"text": "alice 改稿", "draft_id": draft_id}),
            )
            .await
            .unwrap();
        assert_eq!(updated["draft_id"].as_str(), Some(draft_id.as_str()));
        let text: String = content
            .lock()
            .query_row(
                "SELECT text FROM moment_drafts WHERE id=?1",
                params![draft_id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(text, "alice 改稿");
    }
}
