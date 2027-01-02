//! G05-06 我的状态 / 好友状态 / 背景 / 到期自动失效。
//!
//! * 同一 owner 同时只有一条 active 状态：set 时事务内把旧 active 置 cleared；
//! * 到期时间 `expires_at = 服务端 now + 24h`，客户端时间不能决定到期；
//! * 列表/详情读时按受众（friends/public/private）+ 双向拉黑裁决，过期不返回；
//! * 背景图先存草稿（本人图片闸），发布状态时引用；
//! * 反应 (status_id,user_id) 唯一，幂等切换；
//! * [`Content::status_sweep_expired`] 由服务端定时任务调用：置 expired、撤收藏、
//!   发 StatusChanged 事件、写 status_audit 审计。

use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};

use crate::error::{ContentError, Result};
use crate::model::{STATUS_AUDIENCES, STATUS_TTL_MS};
use crate::visibility::status_visible;
use crate::Content;

const STATUS_KINDS: &[&str] = &["text", "image", "voice", "video"];

/// 已校验的状态写入载荷（字符串字段均为自有所有权，便于传入事务插入）。
struct StatusInput {
    kind: String,
    text: String,
    audience: String,
    media_id: String,
    background: String,
}

impl Content {
    /// 设置/更新我的状态（旧 active 原子清除，新状态 24h 到期）。
    pub async fn status_set(&self, viewer: &str, p: &Value) -> Result<Value> {
        let input = self.parse_status_input(viewer, p).await?;
        let now = self.now();
        let expires = now + STATUS_TTL_MS;
        self.status_set_tx(viewer, &input, now, expires)
    }

    fn status_set_tx(
        &self,
        viewer: &str,
        input: &StatusInput,
        now: i64,
        expires: i64,
    ) -> Result<Value> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        // 同一 owner 旧 active 置 cleared（原子，保证唯一 active）。
        tx.execute(
            "UPDATE statuses SET state='cleared', cleared_at=?1 WHERE owner_id=?2 AND state='active'",
            params![now, viewer],
        )?;
        let id = crate::new_id("sts");
        tx.execute(
            "INSERT INTO statuses(id,owner_id,kind,text,media_id,audience,background_media_id,version,state,created_at,expires_at,cleared_at)
             VALUES(?1,?2,?3,?4,?5,?6,?7,1,'active',?8,?9,NULL)",
            params![id, viewer, &input.kind, &input.text, &input.media_id, &input.audience, &input.background, now, expires],
        )?;
        tx.execute(
            "INSERT INTO status_audit(id,status_id,owner_id,action,reason,at_ms) VALUES(?1,?2,?3,'set','',?4)",
            params![crate::new_id("aud"), id, viewer, now],
        )?;
        tx.commit()?;
        self.events.emit("StatusChanged", json!({ "owner_id": viewer, "status_id": id, "state": "active", "expires_at": expires }));
        Ok(
            json!({ "status_id": id, "id": id, "expires_at": expires, "audience": input.audience, "version": 1 }),
        )
    }

    /// 解析并校验状态写入载荷：类型/文案长度/受众枚举，以及媒体与背景图的本人归属。
    async fn parse_status_input(&self, viewer: &str, p: &Value) -> Result<StatusInput> {
        let kind = p.get("kind").and_then(Value::as_str).unwrap_or("text");
        if !STATUS_KINDS.contains(&kind) {
            return Err(ContentError::BadInput(format!("非法状态类型: {kind}")));
        }
        let text = p.get("text").and_then(Value::as_str).unwrap_or("");
        if text.chars().count() > 500 {
            return Err(ContentError::BadInput("状态文案 ≤500 字".into()));
        }
        let audience = p
            .get("audience")
            .and_then(Value::as_str)
            .unwrap_or("friends");
        if !STATUS_AUDIENCES.contains(&audience) {
            return Err(ContentError::BadInput(format!("非法受众: {audience}")));
        }
        let media_id = p.get("media_id").and_then(Value::as_str).unwrap_or("");
        if !media_id.is_empty() && !self.media.image_owned(viewer, media_id).await {
            return Err(ContentError::Forbidden(
                "状态媒体必须是本人上传的图片".into(),
            ));
        }
        let background = p
            .get("background_media_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !background.is_empty() && !self.media.image_owned(viewer, background).await {
            return Err(ContentError::Forbidden("背景图必须是本人上传".into()));
        }
        Ok(StatusInput {
            kind: kind.to_string(),
            text: text.to_string(),
            audience: audience.to_string(),
            media_id: media_id.to_string(),
            background: background.to_string(),
        })
    }

    /// 状态列表：scope=mine 仅本人；friends（默认）好友/公开，读时授权且过滤过期。
    pub async fn status_list(&self, viewer: &str, scope: &str) -> Result<Value> {
        let now = self.now();
        let rows: Vec<Value> = {
            let conn = self.lock();
            let mut stmt = conn.prepare(
                "SELECT id,owner_id,kind,text,media_id,audience,background_media_id,version,created_at,expires_at
                 FROM statuses WHERE state='active' AND expires_at>?1
                 AND (?2='mine' AND owner_id=?3 OR ?2='friends')
                 ORDER BY created_at DESC LIMIT 100",
            )?;
            let mapped = stmt.query_map(params![now, scope, viewer], map_status)?;
            mapped.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let mut items = Vec::new();
        let rel = &*self.relations;
        for s in rows {
            let owner = s["owner_id"].as_str().unwrap_or_default();
            if scope == "mine"
                || status_visible(
                    viewer,
                    owner,
                    s["audience"].as_str().unwrap_or_default(),
                    rel,
                )
                .await
            {
                let conn = self.lock();
                items.push(self.decorate_status(&conn, viewer, s)?);
            }
        }
        Ok(json!({ "items": items, "scope": scope, "server_time": now }))
    }

    pub async fn status_detail(&self, viewer: &str, status_id: &str) -> Result<Value> {
        let now = self.now();
        let s = {
            let conn = self.lock();
            conn.query_row(
                "SELECT id,owner_id,kind,text,media_id,audience,background_media_id,version,created_at,expires_at
                 FROM statuses WHERE id=?1 AND state='active' AND expires_at>?2",
                params![status_id, now], map_status,
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("状态不存在或已过期".into()))?
        };
        if !status_visible(
            viewer,
            s["owner_id"].as_str().unwrap_or_default(),
            s["audience"].as_str().unwrap_or_default(),
            &*self.relations,
        )
        .await
        {
            return Err(ContentError::NotFound("状态不存在".into()));
        }
        let conn = self.lock();
        self.decorate_status(&conn, viewer, s)
    }

    /// 手动清除（仅 owner）。
    pub fn status_clear(&self, viewer: &str, status_id: &str) -> Result<Value> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let owner: String = tx
            .query_row(
                "SELECT owner_id FROM statuses WHERE id=?1",
                params![status_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("状态不存在".into()))?;
        if owner != viewer {
            return Err(ContentError::Forbidden("只能清除自己的状态".into()));
        }
        let now = self.now();
        tx.execute(
            "UPDATE statuses SET state='cleared', cleared_at=?1 WHERE id=?2",
            params![now, status_id],
        )?;
        tx.execute("INSERT INTO status_audit(id,status_id,owner_id,action,reason,at_ms) VALUES(?1,?2,?3,'clear','manual',?4)",
            params![crate::new_id("aud"), status_id, viewer, now])?;
        tx.commit()?;
        self.events.emit(
            "StatusChanged",
            json!({ "owner_id": viewer, "status_id": status_id, "state": "cleared" }),
        );
        Ok(json!({ "cleared": true, "status_id": status_id }))
    }

    /// 背景草稿保存（本人图片闸；每 owner 保留最新一条）。
    pub async fn status_background_save(&self, viewer: &str, media_id: &str) -> Result<Value> {
        if media_id.trim().is_empty() || !self.media.image_owned(viewer, media_id).await {
            return Err(ContentError::Forbidden("背景图必须是本人上传的图片".into()));
        }
        let now = self.now();
        let conn = self.lock();
        conn.execute(
            "UPDATE status_background_drafts SET consumed=1 WHERE owner_id=?1 AND consumed=0",
            params![viewer],
        )?;
        let id = crate::new_id("bgd");
        conn.execute(
            "INSERT INTO status_background_drafts(id,owner_id,media_id,created_at,consumed) VALUES(?1,?2,?3,?4,0)",
            params![id, viewer, media_id, now],
        )?;
        Ok(json!({ "draft_id": id, "media_id": media_id, "updated_at": now }))
    }

    pub fn status_background_get(&self, viewer: &str) -> Result<Value> {
        let conn = self.lock();
        let media_id = conn
            .query_row(
                "SELECT media_id FROM status_background_drafts WHERE owner_id=?1 AND consumed=0 ORDER BY created_at DESC LIMIT 1",
                params![viewer], |r| r.get::<_, String>(0),
            )
            .optional()?;
        Ok(json!({ "media_id": media_id }))
    }

    /// 状态反应（唯一主键，幂等切换）。
    pub async fn status_react(&self, viewer: &str, status_id: &str) -> Result<Value> {
        let now = self.now();
        let visible_row = {
            let conn = self.lock();
            conn.query_row(
                "SELECT owner_id, audience FROM statuses
                 WHERE id=?1 AND state='active' AND expires_at>?2",
                params![status_id, now],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        };
        let Some((owner, audience)) = visible_row else {
            return Err(ContentError::NotFound("状态不存在或已过期".into()));
        };
        if !status_visible(viewer, &owner, &audience, &*self.relations).await {
            return Err(ContentError::NotFound("状态不存在".into()));
        }
        let conn = self.lock();
        let had = conn
            .query_row(
                "SELECT 1 FROM status_reactions WHERE status_id=?1 AND user_id=?2",
                params![status_id, viewer],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        let active = if had {
            conn.execute(
                "DELETE FROM status_reactions WHERE status_id=?1 AND user_id=?2",
                params![status_id, viewer],
            )?;
            false
        } else {
            conn.execute(
                "INSERT INTO status_reactions(status_id,user_id,created_at) VALUES(?1,?2,?3)",
                params![status_id, viewer, self.now()],
            )?;
            true
        };
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM status_reactions WHERE status_id=?1",
            params![status_id],
            |r| r.get(0),
        )?;
        Ok(json!({ "active": active, "reaction_count": count }))
    }

    /// 服务端定时 sweep：到期 active → expired，撤收藏、发事件、写审计。
    ///
    /// 由服务端调度器（待注册 cron/定时器）周期性调用；桥侧不暴露给普通用户。
    pub fn status_sweep_expired(&self) -> Result<Value> {
        let now = self.now();
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let expired: Vec<(String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id,owner_id FROM statuses WHERE state='active' AND expires_at<=?1",
            )?;
            let rows = stmt.query_map(params![now], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut swept = 0i64;
        for (sid, owner) in expired {
            tx.execute(
                "UPDATE statuses SET state='expired' WHERE id=?1",
                params![sid],
            )?;
            tx.execute(
                "INSERT INTO status_audit(id,status_id,owner_id,action,reason,at_ms) VALUES(?1,?2,?3,'expire','ttl_24h',?4)",
                params![crate::new_id("aud"), sid, owner, now],
            )?;
            self.favorites.revoke_object(&tx, "status", &sid)?;
            self.events.emit("StatusChanged", json!({ "owner_id": owner, "status_id": sid, "state": "expired", "server_time": now }));
            swept += 1;
        }
        tx.commit()?;
        Ok(json!({ "swept": swept, "server_time": now }))
    }

    fn decorate_status(
        &self,
        conn: &rusqlite::Connection,
        viewer: &str,
        mut s: Value,
    ) -> Result<Value> {
        let sid = s["id"].as_str().unwrap_or_default();
        let count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM status_reactions WHERE status_id=?1",
            params![sid],
            |r| r.get(0),
        )?;
        let my = conn
            .query_row(
                "SELECT 1 FROM status_reactions WHERE status_id=?1 AND user_id=?2",
                params![sid, viewer],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        s["reaction_count"] = json!(count);
        s["my_reacted"] = json!(my);
        Ok(s)
    }
}

fn map_status(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
    Ok(json!({
        "status_id": r.get::<_, String>(0)?, "id": r.get::<_, String>(0)?,
        "owner_id": r.get::<_, String>(1)?, "kind": r.get::<_, String>(2)?,
        "text": r.get::<_, String>(3)?, "media_id": r.get::<_, String>(4)?,
        "audience": r.get::<_, String>(5)?, "background_media_id": r.get::<_, String>(6)?,
        "version": r.get::<_, i64>(7)?, "created_at": r.get::<_, i64>(8)?,
        "expires_at": r.get::<_, i64>(9)?,
    }))
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use crate::model::RelationGraph;
    use crate::FavoriteRevokePort;
    use async_trait::async_trait;
    use std::collections::HashSet;
    use std::sync::Arc;

    #[derive(Default)]
    struct FakeRel {
        friends: HashSet<(String, String)>,
        blocked: HashSet<(String, String)>,
    }

    #[async_trait]
    impl RelationGraph for FakeRel {
        async fn is_friend(&self, a: &str, b: &str) -> bool {
            self.friends.contains(&(a.to_string(), b.to_string()))
                || self.friends.contains(&(b.to_string(), a.to_string()))
        }
        async fn friend_group(&self, _a: &str, _b: &str) -> Option<String> {
            None
        }
        async fn blocked_either(&self, a: &str, b: &str) -> bool {
            self.blocked.contains(&(a.to_string(), b.to_string()))
                || self.blocked.contains(&(b.to_string(), a.to_string()))
        }
    }

    fn content_with(rel: FakeRel) -> Content {
        Content::open_with_ports(
            None,
            Arc::new(rel),
            Arc::new(crate::model::DenyMedia),
            Arc::new(crate::NoopFavoriteRevoke),
        )
        .unwrap()
    }

    async fn set_status(content: &Content, owner: &str, audience: &str) -> String {
        let v = content
            .status_set(
                owner,
                &json!({"kind": "text", "text": "hi", "audience": audience}),
            )
            .await
            .unwrap();
        v["status_id"].as_str().unwrap().to_string()
    }

    /// 过期（尚未被 sweep）的状态不得再被反应。
    #[tokio::test]
    async fn react_rejects_expired_status() {
        let content = content_with(FakeRel {
            friends: HashSet::new(),
            blocked: HashSet::new(),
        });
        let sid = set_status(&content, "alice", "friends").await;
        content
            .lock()
            .execute(
                "UPDATE statuses SET expires_at=?1 WHERE id=?2",
                params![0i64, sid],
            )
            .unwrap();
        assert!(
            content.status_react("bob", &sid).await.is_err(),
            "过期状态不得被反应"
        );
    }

    /// friends 受众对非好友不可见；作者本人始终可反应且幂等切换。
    #[tokio::test]
    async fn react_rejects_invisible_friends_status_but_allows_owner() {
        let content = content_with(FakeRel {
            friends: HashSet::new(),
            blocked: HashSet::new(),
        });
        let sid = set_status(&content, "alice", "friends").await;
        assert!(content.status_react("bob", &sid).await.is_err());

        let on = content.status_react("alice", &sid).await.unwrap();
        assert_eq!(on["active"], true);
        let off = content.status_react("alice", &sid).await.unwrap();
        assert_eq!(off["active"], false);
    }

    /// public 状态对未拉黑的陌生人开放反应。
    #[tokio::test]
    async fn react_allows_public_status_for_stranger() {
        let content = content_with(FakeRel {
            friends: HashSet::new(),
            blocked: HashSet::new(),
        });
        let sid = set_status(&content, "alice", "public").await;
        let out = content.status_react("bob", &sid).await.unwrap();
        assert_eq!(out["active"], true);
    }

    /// 双向拉黑后，即使是 public 状态也不得反应。
    #[tokio::test]
    async fn react_rejects_blocked_viewer_even_for_public() {
        let mut blocked = HashSet::new();
        blocked.insert(("alice".to_string(), "bob".to_string()));
        let content = content_with(FakeRel {
            friends: HashSet::new(),
            blocked,
        });
        let sid = set_status(&content, "alice", "public").await;
        assert!(
            content.status_react("bob", &sid).await.is_err(),
            "拉黑后公开状态也不得反应"
        );
    }

    /// 记录撤权调用、可注入失败的收藏撤权端口，用于验证 sweep 同事务语义。
    #[derive(Default)]
    struct RecordingRevoke {
        calls: std::sync::Mutex<Vec<(String, String)>>,
        fail: bool,
    }
    impl FavoriteRevokePort for RecordingRevoke {
        fn revoke_object(
            &self,
            _conn: &rusqlite::Connection,
            kind: &str,
            source_id: &str,
        ) -> Result<u64> {
            self.calls
                .lock()
                .unwrap()
                .push((kind.to_string(), source_id.to_string()));
            if self.fail {
                return Err(ContentError::Internal("revoke boom".into()));
            }
            Ok(1)
        }
    }

    fn content_with_revoke(revoke: Arc<dyn FavoriteRevokePort>) -> Content {
        Content::open_with_ports(
            None,
            Arc::new(FakeRel::default()),
            Arc::new(crate::model::DenyMedia),
            revoke,
        )
        .unwrap()
    }

    fn audit_count(content: &Content, status_id: &str, action: &str, reason: &str) -> i64 {
        content
            .lock()
            .query_row(
                "SELECT COUNT(*) FROM status_audit \
                 WHERE status_id=?1 AND action=?2 AND reason=?3",
                params![status_id, action, reason],
                |r| r.get(0),
            )
            .unwrap()
    }

    fn status_state(content: &Content, status_id: &str) -> String {
        content
            .lock()
            .query_row(
                "SELECT state FROM statuses WHERE id=?1",
                params![status_id],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[tokio::test]
    async fn sweep_expired_writes_audit_and_revokes_status_favorites() {
        let revoke = Arc::new(RecordingRevoke::default());
        let content = content_with_revoke(revoke.clone());
        let sid = set_status(&content, "alice", "friends").await;
        content
            .lock()
            .execute("UPDATE statuses SET expires_at=0 WHERE id=?1", params![sid])
            .unwrap();

        let out = content.status_sweep_expired().unwrap();
        assert_eq!(out["swept"], 1);
        assert_eq!(status_state(&content, &sid), "expired");
        assert_eq!(audit_count(&content, &sid, "expire", "ttl_24h"), 1);
        let calls = revoke.calls.lock().unwrap();
        assert_eq!(calls.len(), 1, "sweep 必须同事务撤 kind=status 收藏");
        assert_eq!(calls[0], ("status".to_string(), sid.clone()));
    }

    #[tokio::test]
    async fn sweep_revoke_failure_rolls_back_status_and_audit() {
        let revoke = Arc::new(RecordingRevoke {
            fail: true,
            ..Default::default()
        });
        let content = content_with_revoke(revoke);
        let sid = set_status(&content, "alice", "friends").await;
        content
            .lock()
            .execute("UPDATE statuses SET expires_at=0 WHERE id=?1", params![sid])
            .unwrap();

        assert!(
            content.status_sweep_expired().is_err(),
            "撤权失败必须向上传播"
        );
        // 事务回滚：状态仍 active、审计未写入。
        assert_eq!(status_state(&content, &sid), "active");
        assert_eq!(audit_count(&content, &sid, "expire", "ttl_24h"), 0);
    }

    #[tokio::test]
    async fn manual_clear_writes_audit_but_does_not_revoke_favorites() {
        let revoke = Arc::new(RecordingRevoke::default());
        let content = content_with_revoke(revoke.clone());
        let sid = set_status(&content, "alice", "friends").await;

        let cleared = content.status_clear("alice", &sid).unwrap();
        assert_eq!(cleared["cleared"].as_bool(), Some(true));
        assert_eq!(status_state(&content, &sid), "cleared");
        assert_eq!(audit_count(&content, &sid, "clear", "manual"), 1);
        assert!(
            revoke.calls.lock().unwrap().is_empty(),
            "手动清除不得撤销对象收藏"
        );
    }
}
