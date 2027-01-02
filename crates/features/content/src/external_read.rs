//! 面向外部 crate（wxlike-content::favorites / wxlike-search）的稳定只读入口。
//!
//! 这里集中实现两类复用：
//! * [`Content::object_visible`] / [`Content::object_snapshot_label`]：
//!   收藏域 `ObjectAuthority` 的内容域权威实现（先授权后落库）；
//! * [`Content::search_candidates`] / [`Content::search_project`]：
//!   统一搜索 Provider 的候选（只含 id+排序键）与授权后投影。
//!
//! 可见性裁决一律复用 [`crate::visibility`] 的读时函数，不在调用方重写一套；
//! 未知 kind、行不存在、已删除/过期一律 fail-closed（false / None），不暴露存在性。

use rusqlite::{params, Connection, OptionalExtension};

use crate::error::Result;
use crate::visibility::{moment_visible, public_content_visible, status_visible};
use crate::Content;

impl Content {
    /// 对象收藏/搜索共用的权威可见性裁决。
    ///
    /// `kind` 取 `moment` / `article` / `video` / `status`；其它值一律 `false`。
    /// 存储错误向上传播（收藏适配器侧 `unwrap_or(false)`  fail-closed；
    /// 搜索 provider 侧映射为 Internal，不把 DB 故障伪装成"不可见"）。
    pub async fn object_visible(&self, viewer: &str, kind: &str, doc_id: &str) -> Result<bool> {
        let now = self.now();
        // 先在锁内取出行数据，释放 SQLite 守卫后再 await 关系端口，
        // 避免在 Tokio worker 上长期持有 MutexGuard 跨等待。
        let row = {
            let conn = self.lock();
            match kind {
                "moment" => conn
                    .query_row(
                        "SELECT author_id,visibility,audience_group,state FROM moments WHERE id=?1",
                        params![doc_id],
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
                    .map(|(author, visibility, group, state)| Row::Moment {
                        author,
                        visibility,
                        group,
                        state,
                    }),
                "article" => conn
                    .query_row(
                        "SELECT author_id,state FROM articles WHERE id=?1",
                        params![doc_id],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                    )
                    .optional()?
                    .map(|(author, state)| Row::Article { author, state }),
                "video" => conn
                    .query_row(
                        "SELECT author_id,state FROM video_posts WHERE id=?1",
                        params![doc_id],
                        |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                    )
                    .optional()?
                    .map(|(author, state)| Row::Video { author, state }),
                "status" => conn
                    .query_row(
                        "SELECT owner_id,audience,state,expires_at FROM statuses WHERE id=?1",
                        params![doc_id],
                        |r| {
                            Ok((
                                r.get::<_, String>(0)?,
                                r.get::<_, String>(1)?,
                                r.get::<_, String>(2)?,
                                r.get::<_, i64>(3)?,
                            ))
                        },
                    )
                    .optional()?
                    .map(|(owner, audience, state, expires_at)| Row::Status {
                        owner,
                        audience,
                        state,
                        expires_at,
                    }),
                _ => None,
            }
        };
        let Some(row) = row else {
            return Ok(false);
        };
        let rel = &*self.relations;
        match row {
            Row::Moment {
                author,
                visibility,
                group,
                state,
            } => {
                if state != "active" {
                    return Ok(false);
                }
                Ok(moment_visible(viewer, &author, &visibility, &group, rel).await)
            }
            Row::Article { author, state } => {
                if state != "published" && author != viewer {
                    return Ok(false);
                }
                Ok(public_content_visible(viewer, &author, rel).await)
            }
            Row::Video { author, state } => {
                if state != "published" {
                    return Ok(false);
                }
                Ok(public_content_visible(viewer, &author, rel).await)
            }
            Row::Status {
                owner,
                audience,
                state,
                expires_at,
            } => {
                if state != "active" || expires_at <= now {
                    return Ok(false);
                }
                Ok(status_visible(viewer, &owner, &audience, rel).await)
            }
        }
    }

    /// 对象收藏的快照标签（收藏前已由 [`Content::object_visible`] 授权；
    /// 该方法无 viewer 维度，只取稳定标题/正文摘要）。
    pub fn object_snapshot_label(&self, kind: &str, doc_id: &str) -> Result<String> {
        let conn = self.lock();
        let label = match kind {
            "moment" => conn
                .query_row(
                    "SELECT text FROM moments WHERE id=?1",
                    params![doc_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .unwrap_or_default(),
            "article" => conn
                .query_row(
                    "SELECT title FROM articles WHERE id=?1",
                    params![doc_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .unwrap_or_default(),
            "video" => conn
                .query_row(
                    "SELECT caption FROM video_posts WHERE id=?1",
                    params![doc_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .unwrap_or_default(),
            "status" => conn
                .query_row(
                    "SELECT text FROM statuses WHERE id=?1",
                    params![doc_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?
                .unwrap_or_default(),
            _ => String::new(),
        };
        Ok(label.trim().to_string())
    }

    /// 搜索候选：只返回 `(doc_id, created_at)`，**不含正文**（统一编排层不变式 1）。
    ///
    /// * `tokens`：已归一化的 AND token；
    /// * `range`：半开时间窗 `[start_ms, end_ms)`，`None` 不加约束；
    /// * `before_at/before_id`：keyset 游标（首页传 `i64::MAX` / 哨兵 id）；
    /// * `limit`：候选批量上限（内部夹到 1..=200）。
    ///
    /// 安全前置：用户搜索入口 `wxlike_search::NormalizedQuery::parse` 会拒绝
    /// 纯标点/空 token，生产检索链路不会把空切片传到这里。本方法是底层候选
    /// 枚举端口，**空切片仅用于内部无文本过滤的候选枚举**（如 status 活跃臂
    /// 浏览），不得被用户查询直接复用——否则 LIKE 循环零追加会退化成全表候选。
    ///
    /// moment/article/video 走写同步的 `content_index`；status 是 24h 短态、
    /// 不进 content_index，直接查 `statuses` 活跃未过期行。
    pub fn search_candidates(
        &self,
        kind: &str,
        tokens: &[&str],
        range: Option<(i64, i64)>,
        before_at: i64,
        before_id: &str,
        limit: usize,
    ) -> Result<Vec<(String, i64)>> {
        let limit = limit.clamp(1, 200) as i64;
        let conn = self.lock();
        match kind {
            "moment" | "article" | "video" => run_candidate_query(
                &conn,
                "SELECT doc_id, created_at FROM content_index
                 WHERE kind=?
                   AND (? IS NULL OR created_at >= ?)
                   AND (? IS NULL OR created_at < ?)
                   AND (created_at < ? OR (created_at = ? AND doc_id < ?)) ",
                "doc_id",
                vec![Box::new(kind.to_string())],
                tokens,
                range,
                (before_at, before_id),
                limit,
            ),
            "status" => {
                let now = self.now();
                run_candidate_query(
                    &conn,
                    "SELECT id, created_at FROM statuses
                     WHERE state='active' AND expires_at > ?
                       AND (? IS NULL OR created_at >= ?)
                       AND (? IS NULL OR created_at < ?)
                       AND (created_at < ? OR (created_at = ? AND id < ?)) ",
                    "id",
                    vec![Box::new(now)],
                    tokens,
                    range,
                    (before_at, before_id),
                    limit,
                )
            }
            _ => Ok(Vec::new()),
        }
    }

    /// 授权后的搜索投影：`(title, body, created_at)`；行不存在/已删/未发布返回 `None`。
    ///
    /// 调用方（search provider）必须先过 `object_visible` 授权；本方法不做 viewer 裁决，
    /// 因为投影 trait 不带 viewer（统一编排层保证先授权后投影）。
    pub fn search_project(
        &self,
        kind: &str,
        doc_id: &str,
    ) -> Result<Option<(String, String, i64)>> {
        let conn = self.lock();
        let row = match kind {
            "moment" => conn
                .query_row(
                    "SELECT text, created_at FROM moments WHERE id=?1 AND state='active'",
                    params![doc_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
                )
                .optional()?
                .map(|(body, at)| ("朋友圈".to_string(), body, at)),
            "article" => conn
                .query_row(
                    "SELECT a.title, COALESCE(ci.text, a.title), a.created_at
                     FROM articles a
                     LEFT JOIN content_index ci ON ci.kind='article' AND ci.doc_id=a.id
                     WHERE a.id=?1 AND a.state='published'",
                    params![doc_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                        ))
                    },
                )
                .optional()?,
            "video" => conn
                .query_row(
                    "SELECT caption, created_at FROM video_posts WHERE id=?1 AND state='published'",
                    params![doc_id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
                )
                .optional()?
                .map(|(body, at)| ("视频号".to_string(), body, at)),
            "status" => {
                let now = self.now();
                conn.query_row(
                    "SELECT text, created_at FROM statuses
                     WHERE id=?1 AND state='active' AND expires_at > ?2",
                    params![doc_id, now],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
                )
                .optional()?
                .map(|(body, at)| ("状态".to_string(), body, at))
            }
            _ => None,
        };
        Ok(row)
    }
}

/// 锁内取出的可见性裁决行（不含连接守卫），释放守卫后再 await 关系端口。
enum Row {
    Moment {
        author: String,
        visibility: String,
        group: String,
        state: String,
    },
    Article {
        author: String,
        state: String,
    },
    Video {
        author: String,
        state: String,
    },
    Status {
        owner: String,
        audience: String,
        state: String,
        expires_at: i64,
    },
}

/// 执行候选查询：`base_sql` 已含前导 WHERE 与时间窗/keyset 谓词，
/// 本函数统一追加时间窗/游标参数、token 过滤、排序与 LIMIT，并按 `(id, created_at)` 解码。
fn run_candidate_query(
    conn: &Connection,
    base_sql: &str,
    order_id_col: &str,
    leading: Vec<Box<dyn rusqlite::ToSql>>,
    tokens: &[&str],
    range: Option<(i64, i64)>,
    before: (i64, &str),
    limit: i64,
) -> Result<Vec<(String, i64)>> {
    let (before_at, before_id) = before;
    let mut sql = String::from(base_sql);
    let mut params = leading;
    // 时间窗 + keyset 游标 7 个绑定参数（顺序与 SQL 占位符一致）。
    params.push(Box::new(range.map(|(s, _)| s)));
    params.push(Box::new(range.map(|(s, _)| s)));
    params.push(Box::new(range.map(|(_, e)| e)));
    params.push(Box::new(range.map(|(_, e)| e)));
    params.push(Box::new(before_at));
    params.push(Box::new(before_at));
    params.push(Box::new(before_id.to_string()));
    // AND 文本 token 的 LIKE 过滤（用户输入的 %/_/\ 已转义为字面量）。
    for tok in tokens {
        sql.push_str("AND LOWER(text) LIKE ? ESCAPE '\\' ");
        params.push(Box::new(format!("%{}%", like_escape(&tok.to_lowercase()))));
    }
    sql.push_str(&format!(
        "ORDER BY created_at DESC, {order_id_col} DESC LIMIT ?"
    ));
    params.push(Box::new(limit));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(
        rusqlite::params_from_iter(params.iter().map(|p| &**p)),
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
    )?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// LIKE 通配符 `%/_/\` 按字面量转义（与 favorites/search 内核同一口径）。
fn like_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '%' | '_' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use crate::favorites::ObjectAuthority;
    use crate::favorites_adapter::ContentObjectAuthority;
    use crate::model::{DenyMedia, DenyRelations};
    use crate::moments::NoopFavoriteRevoke;
    use serde_json::json;

    fn svc() -> Arc<Content> {
        Arc::new(
            Content::open_with_ports(
                None,
                Arc::new(DenyRelations),
                Arc::new(DenyMedia),
                Arc::new(NoopFavoriteRevoke),
            )
            .unwrap(),
        )
    }

    #[tokio::test]
    async fn object_visibility_and_search_candidates_follow_read_time_rules() {
        let c = svc();
        let pub_id = c
            .moment_publish(
                "alice",
                &json!({"text":"rustlang alpha","visibility":"public"}),
            )
            .await
            .unwrap()["moment_id"]
            .as_str()
            .unwrap()
            .to_string();
        let priv_id = c
            .moment_publish(
                "alice",
                &json!({"text":"secretterm private","visibility":"private"}),
            )
            .await
            .unwrap()["moment_id"]
            .as_str()
            .unwrap()
            .to_string();

        // 公开：陌生人可见；私密：陌生人不可见、作者可见；不存在/未知 kind fail-closed。
        assert!(c.object_visible("bob", "moment", &pub_id).await.unwrap());
        assert!(!c.object_visible("bob", "moment", &priv_id).await.unwrap());
        assert!(c.object_visible("alice", "moment", &priv_id).await.unwrap());
        assert!(!c.object_visible("bob", "moment", "missing").await.unwrap());
        assert!(!c.object_visible("bob", "unknown", &pub_id).await.unwrap());

        // 候选只回 id+排序键；私密行也进候选（授权在 provider 层做），投影可取正文。
        let hits = c
            .search_candidates("moment", &["rust"], None, i64::MAX, "\u{10ffff}", 10)
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, pub_id);
        let proj = c.search_project("moment", &pub_id).unwrap().unwrap();
        assert_eq!(proj.0, "朋友圈");
        assert!(proj.1.contains("rustlang"));
        assert!(c.search_project("moment", "missing").unwrap().is_none());

        // 收藏权威适配器复用同一裁决；快照标签取正文。
        let auth = ContentObjectAuthority::new(Arc::clone(&c));
        assert!(auth.visible("bob", "moment", &pub_id).await.unwrap());
        assert!(!auth.visible("bob", "moment", &priv_id).await.unwrap());
        assert_eq!(
            auth.snapshot_label("moment", &pub_id).await.unwrap(),
            "rustlang alpha"
        );
    }

    #[tokio::test]
    async fn open_with_ports_persists_to_disk() {
        let dir = std::env::temp_dir().join(format!("wxlike-content-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("content.db");
        let id = {
            let c = Content::open_with_ports(
                Some(path.to_str().unwrap()),
                Arc::new(DenyRelations),
                Arc::new(DenyMedia),
                Arc::new(NoopFavoriteRevoke),
            )
            .unwrap();
            c.moment_publish(
                "alice",
                &json!({"text":"persisted moment","visibility":"public"}),
            )
            .await
            .unwrap()["moment_id"]
                .as_str()
                .unwrap()
                .to_string()
        };
        // 重开同一文件：数据仍在（持久化构造入口真的落库）。
        let c2 = Content::open_with_ports(
            Some(path.to_str().unwrap()),
            Arc::new(DenyRelations),
            Arc::new(DenyMedia),
            Arc::new(NoopFavoriteRevoke),
        )
        .unwrap();
        assert!(c2.object_visible("bob", "moment", &id).await.unwrap());
        std::fs::remove_dir_all(&dir).ok();
    }
}
