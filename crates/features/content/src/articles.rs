//! G05-02 自主公众号与文章订阅。
//!
//! * 一个用户一个发布者（publishers.owner_id UNIQUE）；
//! * 文章每次保存 version+1 并写 article_versions（乐观锁，冲突回当前版本）；
//! * 富文本只接受受限结构，[`crate::sanitize::sanitize_article_doc`] 服务端净化；
//! * 订阅关系幂等；未读 = 已发布文章 seq > 个人 read_cursor（服务端列，跨端共享）；
//! * 在看/分享/收藏三元组唯一，幂等切换；
//! * 无真实微信后台导入通道：不暗示可直接导入，仅支持自主发布。

use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};

use crate::error::{ContentError, Result};
use crate::model::ARTICLE_REACTIONS;
use crate::sanitize::sanitize_article_doc;
use crate::Content;

impl Content {
    /// 创建/获取本人发布者（一人一个，重复提交返回同一行）。
    pub fn publisher_create(&self, viewer: &str, name: &str, bio: &str) -> Result<Value> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 64 {
            return Err(ContentError::BadInput("发布者名称必填且 ≤64 字".into()));
        }
        let conn = self.lock();
        if let Some(existing) = conn
            .query_row(
                "SELECT id,owner_id,name,bio,created_at FROM publishers WHERE owner_id=?1",
                params![viewer],
                map_publisher,
            )
            .optional()?
        {
            return Ok(existing);
        }
        let id = crate::new_id("pub");
        let now = self.now();
        conn.execute(
            "INSERT INTO publishers(id,owner_id,name,bio,created_at) VALUES(?1,?2,?3,?4,?5)",
            params![id, viewer, name, bio, now],
        )?;
        Ok(
            json!({ "publisher_id": id, "id": id, "owner_id": viewer, "name": name, "bio": bio, "created_at": now }),
        )
    }

    pub fn publisher_list(&self, q: &str, limit: i64) -> Result<Value> {
        let q = q.trim();
        if q.chars().count() > 64 {
            return Err(ContentError::BadInput("搜索词 ≤64 字".into()));
        }
        let conn = self.lock();
        let like = format!("%{}%", escape_like(q));
        let mut stmt = conn.prepare(
            "SELECT id,owner_id,name,bio,created_at FROM publishers WHERE name LIKE ?1 ESCAPE '\\' ORDER BY created_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![like, limit.clamp(1, 50)], map_publisher)?;
        Ok(json!({ "items": rows.collect::<rusqlite::Result<Vec<_>>>()? }))
    }

    pub fn publisher_get(&self, publisher_id: &str) -> Result<Value> {
        let conn = self.lock();
        conn.query_row(
            "SELECT id,owner_id,name,bio,created_at FROM publishers WHERE id=?1",
            params![publisher_id],
            map_publisher,
        )
        .optional()?
        .ok_or_else(|| ContentError::NotFound("发布者不存在".into()))
    }

    /// 订阅（幂等）。
    pub fn publisher_follow(&self, viewer: &str, publisher_id: &str) -> Result<Value> {
        let conn = self.lock();
        let exists = conn
            .query_row(
                "SELECT 1 FROM publishers WHERE id=?1",
                params![publisher_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            return Err(ContentError::NotFound("发布者不存在".into()));
        }
        conn.execute(
            "INSERT OR IGNORE INTO publisher_follows(publisher_id,user_id,created_at) VALUES(?1,?2,?3)",
            params![publisher_id, viewer, self.now()],
        )?;
        Ok(json!({ "followed": true, "publisher_id": publisher_id }))
    }

    pub fn publisher_unfollow(&self, viewer: &str, publisher_id: &str) -> Result<Value> {
        let conn = self.lock();
        conn.execute(
            "DELETE FROM publisher_follows WHERE publisher_id=?1 AND user_id=?2",
            params![publisher_id, viewer],
        )?;
        Ok(json!({ "followed": false, "publisher_id": publisher_id }))
    }

    /// 发布者文章列表（未发布稿仅作者可见）。
    pub fn publisher_articles(&self, viewer: &str, publisher_id: &str) -> Result<Value> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id,publisher_id,author_id,title,state,version,seq,created_at,published_at
             FROM articles WHERE publisher_id=?1 AND (state='published' OR author_id=?2)
             ORDER BY seq DESC",
        )?;
        let rows = stmt.query_map(params![publisher_id, viewer], map_article_meta)?;
        Ok(json!({ "items": rows.collect::<rusqlite::Result<Vec<_>>>()? }))
    }

    /// 创建文章（草稿/发布）。
    pub fn article_create(
        &self,
        viewer: &str,
        publisher_id: Option<&str>,
        title: &str,
        doc: &Value,
        publish: bool,
    ) -> Result<Value> {
        let title = validate_article_title(title)?;
        let (clean_doc, body_html) = sanitize_article_doc(doc)?;
        let conn = self.lock();
        let pid = resolve_create_publisher(&conn, viewer, publisher_id)?;
        let owner: String = conn.query_row(
            "SELECT owner_id FROM publishers WHERE id=?1",
            params![pid],
            |r| r.get(0),
        )?;
        if owner != viewer {
            return Err(ContentError::Forbidden("只能在自己的发布者下发文".into()));
        }
        let now = self.now();
        let seq: i64 = conn.query_row("SELECT COALESCE(MAX(seq),0)+1 FROM articles", [], |r| {
            r.get(0)
        })?;
        let id = crate::new_id("art");
        let state = if publish { "published" } else { "draft" };
        let published_at = if publish { Some(now) } else { None };
        let doc_json = serde_json::to_string(&clean_doc).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT INTO articles(id,publisher_id,author_id,title,doc_json,body_html,state,version,seq,created_at,updated_at,published_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,1,?8,?9,?9,?10)",
            params![&id, &pid, viewer, title, &doc_json, &body_html, state, seq, now, published_at],
        )?;
        insert_article_version(&conn, &id, 1, title, &doc_json, &body_html, now)?;
        if publish {
            upsert_article_search_index(&conn, &id, viewer, title, &clean_doc, now)?;
        }
        Ok(json!({ "article_id": id, "id": id, "version": 1, "seq": seq, "state": state }))
    }

    /// 更新文章（乐观锁 + 版本历史）。
    pub fn article_update(
        &self,
        viewer: &str,
        article_id: &str,
        title: &str,
        doc: &Value,
        expected_version: i64,
        publish: bool,
    ) -> Result<Value> {
        let title = validate_article_title(title)?;
        let (clean_doc, body_html) = sanitize_article_doc(doc)?;
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let (author, cur_version, state) = load_article_for_update(&tx, article_id)?;
        if author != viewer {
            return Err(ContentError::Forbidden("只能编辑自己的文章".into()));
        }
        if cur_version != expected_version {
            return Err(ContentError::Conflict(format!(
                "版本冲突：expected {expected_version}, current {cur_version}"
            )));
        }
        let now = self.now();
        let new_version = cur_version + 1;
        let doc_json = serde_json::to_string(&clean_doc).unwrap_or_else(|_| "{}".into());
        let new_state = if publish { "published" } else { state.as_str() };
        tx.execute(
            "UPDATE articles SET title=?1,doc_json=?2,body_html=?3,version=?4,state=?5,updated_at=?6,published_at=COALESCE(published_at,?6) WHERE id=?7",
            params![title, doc_json, body_html, new_version, new_state, now, article_id],
        )?;
        insert_article_version(
            &tx,
            article_id,
            new_version,
            title,
            &doc_json,
            &body_html,
            now,
        )?;
        if new_state == "published" {
            upsert_article_search_index(&tx, article_id, &author, title, &clean_doc, now)?;
        }
        tx.commit()?;
        Ok(
            json!({ "article_id": article_id, "id": article_id, "version": new_version, "state": new_state }),
        )
    }

    /// 文章详情：未发布稿仅作者可见。
    pub fn article_get(&self, viewer: &str, article_id: &str) -> Result<Value> {
        let conn = self.lock();
        let a = conn.query_row(
            "SELECT id,publisher_id,author_id,title,doc_json,body_html,state,version,seq,created_at,published_at
             FROM articles WHERE id=?1", params![article_id], map_article_full,
        ).optional()?.ok_or_else(|| ContentError::NotFound("文章不存在".into()))?;
        if a["state"].as_str() == Some("draft") && a["author_id"].as_str() != Some(viewer) {
            return Err(ContentError::NotFound("文章不存在".into()));
        }
        let wow: i64 = conn.query_row(
            "SELECT COUNT(*) FROM article_reactions WHERE article_id=?1 AND kind='wow'",
            params![article_id],
            |r| r.get(0),
        )?;
        let share: i64 = conn.query_row(
            "SELECT COUNT(*) FROM article_reactions WHERE article_id=?1 AND kind='share'",
            params![article_id],
            |r| r.get(0),
        )?;
        let fav: i64 = conn.query_row(
            "SELECT COUNT(*) FROM article_reactions WHERE article_id=?1 AND kind='favorite'",
            params![article_id],
            |r| r.get(0),
        )?;
        let mut my_stmt =
            conn.prepare("SELECT kind FROM article_reactions WHERE article_id=?1 AND user_id=?2")?;
        let my_rows = my_stmt.query_map(params![article_id, viewer], |r| r.get::<_, String>(0))?;
        let my: Vec<String> = my_rows.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut out = a;
        out["reactions"] = json!({ "wow": wow, "share": share, "favorite": fav });
        out["my_reactions"] = json!(my);
        Ok(out)
    }

    /// 推进个人已读（article_reads + 订阅 read_cursor）。
    pub fn article_read(&self, viewer: &str, article_id: &str) -> Result<Value> {
        let conn = self.lock();
        let (pid, seq): (String, i64) = conn
            .query_row(
                "SELECT publisher_id,seq FROM articles WHERE id=?1 AND state='published'",
                params![article_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("文章不存在或未发布".into()))?;
        let now = self.now();
        conn.execute(
            "INSERT OR IGNORE INTO article_reads(article_id,user_id,read_at) VALUES(?1,?2,?3)",
            params![article_id, viewer, now],
        )?;
        conn.execute(
            "INSERT INTO publisher_read_cursors(publisher_id,user_id,last_seq,updated_at) VALUES(?1,?2,?3,?4)
             ON CONFLICT(publisher_id,user_id) DO UPDATE SET last_seq=MAX(publisher_read_cursors.last_seq,excluded.last_seq), updated_at=excluded.updated_at",
            params![pid, viewer, seq, now],
        )?;
        Ok(json!({ "read": true, "article_id": article_id, "cursor_seq": seq }))
    }

    /// 反应（在看/分享/收藏）：三元组唯一，再点取消（幂等切换）。
    pub fn article_react(&self, viewer: &str, article_id: &str, kind: &str) -> Result<Value> {
        if !ARTICLE_REACTIONS.contains(&kind) {
            return Err(ContentError::BadInput(format!(
                "非法 reaction kind: {kind}"
            )));
        }
        let conn = self.lock();
        let exists = conn
            .query_row(
                "SELECT 1 FROM articles WHERE id=?1 AND state='published'",
                params![article_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            return Err(ContentError::NotFound("文章不存在或未发布".into()));
        }
        let had = conn
            .query_row(
                "SELECT 1 FROM article_reactions WHERE article_id=?1 AND user_id=?2 AND kind=?3",
                params![article_id, viewer, kind],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        let active = if had {
            conn.execute(
                "DELETE FROM article_reactions WHERE article_id=?1 AND user_id=?2 AND kind=?3",
                params![article_id, viewer, kind],
            )?;
            false
        } else {
            conn.execute("INSERT INTO article_reactions(article_id,user_id,kind,created_at) VALUES(?1,?2,?3,?4)",
                params![article_id, viewer, kind, self.now()])?;
            true
        };
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM article_reactions WHERE article_id=?1 AND kind=?2",
            params![article_id, kind],
            |r| r.get(0),
        )?;
        Ok(json!({ "kind": kind, "active": active, "count": count }))
    }

    /// 删除文章（作者软删）：同事务清索引/媒体引用/撤对象收藏。
    pub fn article_delete(&self, viewer: &str, article_id: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let author: String = tx
            .query_row(
                "SELECT author_id FROM articles WHERE id=?1",
                params![article_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("文章不存在".into()))?;
        if author != viewer {
            return Err(ContentError::Forbidden("只能删除自己的文章".into()));
        }
        tx.execute(
            "UPDATE articles SET state='deleted',updated_at=?1 WHERE id=?2",
            params![self.now(), article_id],
        )?;
        tx.execute(
            "DELETE FROM content_index WHERE kind='article' AND doc_id=?1",
            params![article_id],
        )?;
        tx.execute(
            "DELETE FROM content_media_refs WHERE kind='article' AND ref_id=?1",
            params![article_id],
        )?;
        self.favorites.revoke_object(&tx, "article", article_id)?;
        tx.commit()?;
        Ok(())
    }

    /// 订阅未读数（read_cursor 服务端列，跨端共享）。
    pub fn publisher_unread(&self, viewer: &str, publisher_id: &str) -> Result<Value> {
        let conn = self.lock();
        let cursor: i64 = conn
            .query_row(
                "SELECT last_seq FROM publisher_read_cursors WHERE publisher_id=?1 AND user_id=?2",
                params![publisher_id, viewer],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let unread: i64 = conn.query_row(
            "SELECT COUNT(*) FROM articles WHERE publisher_id=?1 AND state='published' AND seq>?2",
            params![publisher_id, cursor],
            |r| r.get(0),
        )?;
        Ok(json!({ "publisher_id": publisher_id, "unread": unread, "read_cursor": cursor }))
    }
}

/// 文章标题校验：trim 后非空且 ≤200 字，返回 trim 后的标题。
fn validate_article_title(title: &str) -> Result<&str> {
    let title = title.trim();
    if title.is_empty() || title.chars().count() > 200 {
        return Err(ContentError::BadInput("标题必填且 ≤200 字".into()));
    }
    Ok(title)
}

/// 创建文章时解析发布者：显式指定则直接使用；否则取当前用户的发布者，
/// 没有则拒绝（要求先创建发布者）。
fn resolve_create_publisher(
    conn: &Connection,
    viewer: &str,
    publisher_id: Option<&str>,
) -> Result<String> {
    match publisher_id {
        Some(pid) => Ok(pid.to_string()),
        None => conn
            .query_row(
                "SELECT id FROM publishers WHERE owner_id=?1",
                params![viewer],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .ok_or_else(|| ContentError::Forbidden("请先创建发布者".into())),
    }
}

/// 更新前加载文章的作者/版本/状态；不存在统一 404。
fn load_article_for_update(
    tx: &Transaction<'_>,
    article_id: &str,
) -> Result<(String, i64, String)> {
    tx.query_row(
        "SELECT author_id,version,state FROM articles WHERE id=?1",
        params![article_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()?
    .ok_or_else(|| ContentError::NotFound("文章不存在".into()))
}

/// 写入一条文章版本历史（创建时 version=1，更新时为新版本号）。
fn insert_article_version(
    conn: &Connection,
    article_id: &str,
    version: i64,
    title: &str,
    doc_json: &str,
    body_html: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO article_versions(article_id,version,title,doc_json,body_html,created_at) VALUES(?1,?2,?3,?4,?5,?6)",
        params![article_id, version, title, doc_json, body_html, now],
    )?;
    Ok(())
}

/// 发布/更新为已发布时写公开内容索引（正文取纯文本，检索时逐条授权）。
fn upsert_article_search_index(
    conn: &Connection,
    article_id: &str,
    author: &str,
    title: &str,
    clean_doc: &Value,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO content_index(id,kind,doc_id,author_id,audience,text,created_at)
         VALUES(?1,'article',?2,?3,'public',?4,?5)",
        params![
            crate::new_id("ci"),
            article_id,
            author,
            format!("{title} {}", plain_text(clean_doc)),
            now
        ],
    )?;
    Ok(())
}

fn map_publisher(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "publisher_id": r.get::<_, String>(0)?, "id": r.get::<_, String>(0)?,
        "owner_id": r.get::<_, String>(1)?, "name": r.get::<_, String>(2)?,
        "bio": r.get::<_, String>(3)?, "created_at": r.get::<_, i64>(4)?,
    }))
}

fn map_article_meta(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "article_id": r.get::<_, String>(0)?, "id": r.get::<_, String>(0)?,
        "publisher_id": r.get::<_, String>(1)?, "author_id": r.get::<_, String>(2)?,
        "title": r.get::<_, String>(3)?, "state": r.get::<_, String>(4)?,
        "version": r.get::<_, i64>(5)?, "seq": r.get::<_, i64>(6)?,
        "created_at": r.get::<_, i64>(7)?, "published_at": r.get::<_, Option<i64>>(8)?,
    }))
}

fn map_article_full(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    // SELECT 列序（article_get）：0 id,1 publisher_id,2 author_id,3 title,
    // 4 doc_json,5 body_html,6 state,7 version,8 seq,9 created_at,10 published_at。
    // 旧实现从 doc_json 起整体错位一列（doc 误读 body_html、published_at 读到越界
    // 的第 11 列），导致详情映射失败/字段串位（#654 HIGH content）。
    let doc: String = r.get(4)?;
    Ok(json!({
        "article_id": r.get::<_, String>(0)?, "id": r.get::<_, String>(0)?,
        "publisher_id": r.get::<_, String>(1)?, "author_id": r.get::<_, String>(2)?,
        "title": r.get::<_, String>(3)?, "doc_json": serde_json::from_str::<Value>(&doc).unwrap_or(json!({})),
        "body_html": r.get::<_, String>(5)?, "state": r.get::<_, String>(6)?,
        "version": r.get::<_, i64>(7)?, "seq": r.get::<_, i64>(8)?,
        "created_at": r.get::<_, i64>(9)?, "published_at": r.get::<_, Option<i64>>(10)?,
    }))
}

fn plain_text(doc: &Value) -> String {
    doc.get("blocks")
        .and_then(Value::as_array)
        .map(|bs| {
            bs.iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default()
}

fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod security_tests {
    use super::*;

    /// #654 HIGH：map_article_full 列偏移修复后，详情各字段必须按 SELECT 列序正确映射，
    /// 不能把 body_html/state/version 等错位读成 doc_json/body_html。
    #[test]
    fn article_get_maps_full_row_without_column_offset() {
        let content = Content::in_memory().unwrap();
        content.publisher_create("alice", "专栏", "bio").unwrap();
        let created = content
            .article_create(
                "alice",
                None,
                "标题",
                &json!({"blocks":[{"type":"paragraph","text":"正文 hi"}]}),
                true,
            )
            .unwrap();
        let aid = created["article_id"].as_str().unwrap().to_string();

        let got = content.article_get("alice", &aid).unwrap();
        assert_eq!(got["id"].as_str(), Some(aid.as_str()));
        assert_eq!(got["author_id"], "alice");
        assert_eq!(got["title"], "标题");
        assert_eq!(got["state"], "published");
        assert_eq!(got["version"], 1);
        assert_eq!(got["seq"], 1);
        assert!(got["published_at"].as_i64().is_some());

        // doc_json 必须是含 blocks 的对象（旧偏移会把 body_html 当 doc 解析失败回退 {}）。
        let blocks = got["doc_json"]["blocks"]
            .as_array()
            .expect("doc_json.blocks 应存在");
        assert!(!blocks.is_empty());
        // body_html 必须映射到第 6 列并包含正文（旧偏移会读到 state 字符串）。
        let body = got["body_html"].as_str().unwrap_or("");
        assert!(body.contains("正文 hi"), "body_html 应映射正文列: {body}");
    }
}
