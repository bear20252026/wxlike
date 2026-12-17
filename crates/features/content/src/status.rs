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
    pub fn status_set(&self, viewer: &str, p: &Value) -> Result<Value> {
        let input = self.parse_status_input(viewer, p)?;
        let now = self.now();
        let expires = now + STATUS_TTL_MS;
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
            params![id, viewer, input.kind, input.text, input.media_id, input.audience, input.background, now, expires],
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
    fn parse_status_input(&self, viewer: &str, p: &Value) -> Result<StatusInput> {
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
        if !media_id.is_empty() && !self.media.image_owned(viewer, media_id) {
            return Err(ContentError::Forbidden(
                "状态媒体必须是本人上传的图片".into(),
            ));
        }
        let background = p
            .get("background_media_id")
            .and_then(Value::as_str)
            .unwrap_or("");
        if !background.is_empty() && !self.media.image_owned(viewer, background) {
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
    pub fn status_list(&self, viewer: &str, scope: &str) -> Result<Value> {
        let now = self.now();
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT id,owner_id,kind,text,media_id,audience,background_media_id,version,created_at,expires_at
             FROM statuses WHERE state='active' AND expires_at>?1
             AND (?2='mine' AND owner_id=?3 OR ?2='friends')
             ORDER BY created_at DESC LIMIT 100",
        )?;
        let rows = stmt.query_map(params![now, scope, viewer], map_status)?;
        let mut items = Vec::new();
        for row in rows {
            let s = row?;
            let owner = s["owner_id"].as_str().unwrap_or_default();
            if scope == "mine"
                || status_visible(
                    viewer,
                    owner,
                    s["audience"].as_str().unwrap_or_default(),
                    &*self.relations,
                )
            {
                items.push(self.decorate_status(&conn, viewer, s)?);
            }
        }
        Ok(json!({ "items": items, "scope": scope, "server_time": now }))
    }

    pub fn status_detail(&self, viewer: &str, status_id: &str) -> Result<Value> {
        let now = self.now();
        let conn = self.lock();
        let s = conn
            .query_row(
                "SELECT id,owner_id,kind,text,media_id,audience,background_media_id,version,created_at,expires_at
                 FROM statuses WHERE id=?1 AND state='active' AND expires_at>?2",
                params![status_id, now], map_status,
            )
            .optional()?
            .ok_or_else(|| ContentError::NotFound("状态不存在或已过期".into()))?;
        if !status_visible(
            viewer,
            s["owner_id"].as_str().unwrap_or_default(),
            s["audience"].as_str().unwrap_or_default(),
            &*self.relations,
        ) {
            return Err(ContentError::NotFound("状态不存在".into()));
        }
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
    pub fn status_background_save(&self, viewer: &str, media_id: &str) -> Result<Value> {
        if media_id.trim().is_empty() || !self.media.image_owned(viewer, media_id) {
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
    pub fn status_react(&self, viewer: &str, status_id: &str) -> Result<Value> {
        let conn = self.lock();
        let exists = conn
            .query_row(
                "SELECT 1 FROM statuses WHERE id=?1 AND state='active'",
                params![status_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if !exists {
            return Err(ContentError::NotFound("状态不存在".into()));
        }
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
