//! `LocalStore` 的本地消息镜像：事件 append 去重、分页、消失消息 TTL 清理，
//! 以及有本地消息的会话清单。

use super::*;

impl LocalStore {
    /// One event payload → one row. Typing signals and receipts are refused
    /// by design: they are transient, and the local library must not replay
    /// "正在输入" on the next launch.
    pub fn append(&self, payload: &serde_json::Value) -> anyhow::Result<()> {
        let kind = payload["kind"].as_str().unwrap_or_default();
        if kind == "typing" || kind == "receipt" {
            return Ok(());
        }
        let conv_id = payload["conv_id"].as_str().unwrap_or_default().to_string();
        if conv_id.is_empty() {
            return Ok(()); // not a conversation event
        }
        let seq = payload["seq"].as_i64().unwrap_or(0);
        let msg_id = payload["msg_id"].as_str().unwrap_or_default().to_string();
        let sender = payload["sender"].as_str().unwrap_or_default().to_string();
        let text = payload["text"].as_str().map(str::to_string);
        let media_id = payload["media_id"].as_str().map(str::to_string);
        let quote_of = payload["quote_of"].as_str().map(str::to_string);
        let payload_json = payload.get("payload").map(|p| p.to_string());
        let sent_at_ms = payload["sent_at_ms"].as_i64().unwrap_or(0);
        let conn = self.lock();
        // 写入侧按 (conv_id, msg_id) 去重：HTTP 发送成功先写本地回显（seq 取本地
        // next_seq），随后 messages.page 的 merge_server_history 又把同一条服务端
        // 历史行 append 进来（seq 是服务端序号）；旧主键 (conv_id, seq, msg_id)
        // 因 seq 不同挡不住，会落成两行同 msg_id。同一把锁内先查后插，已存在即跳过
        // （保留先到的本地回显）。SQL 里 `msg_id <> ''` 让空 msg_id（旧库/纯本地
        // 乐观行）不参与判重，避免在 Rust 侧再叠一个分支。
        let already = conn
            .query_row(
                "SELECT 1 FROM local_messages WHERE conv_id = ?1 AND msg_id = ?2 AND msg_id <> '' LIMIT 1",
                rusqlite::params![conv_id, msg_id],
                |_| Ok(()),
            )
            .is_ok();
        if already {
            return Ok(());
        }
        conn.execute(
            "INSERT OR IGNORE INTO local_messages
             (conv_id, seq, msg_id, sender, kind, text, media_id, payload, quote_of, sent_at_ms)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            rusqlite::params![
                conv_id,
                seq,
                msg_id,
                sender,
                kind,
                text,
                media_id,
                payload_json,
                quote_of,
                sent_at_ms
            ],
        )?;
        Ok(())
    }

    /// 记住会话的消失消息设置；服务端仍是唯一真相，这里只负责重启后还能清理。
    pub fn set_secret_ttl(&self, conv_id: &str, enabled: bool, ttl_ms: u64) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO secret_ttls(conv_id, enabled, ttl_ms) VALUES(?1, ?2, ?3)
             ON CONFLICT(conv_id) DO UPDATE SET
               enabled = excluded.enabled,
               ttl_ms  = excluded.ttl_ms",
            rusqlite::params![conv_id, enabled as i64, ttl_ms as i64],
        )?;
        Ok(())
    }

    /// 启动时把持久化的 TTL 读回内存（只返回生效的会话）。
    pub fn load_secret_ttls(&self) -> anyhow::Result<std::collections::HashMap<String, u64>> {
        let c = self.lock();
        let mut stmt = c.prepare("SELECT conv_id, ttl_ms FROM secret_ttls WHERE enabled != 0")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (conv, ttl) = row?;
            out.insert(conv, ttl.max(0) as u64);
        }
        Ok(out)
    }

    /// 启动恢复用：读回**全部**秘密会话设置（含 `enabled=0` 的行，TTL 可能为 0）。
    ///
    /// 与 [`Self::load_secret_ttls`]（只给清理线程返回生效 TTL）不同，这里同时
    /// 恢复开关与 TTL 缓存：重启后 `secret_convs` 不再为空，发送闸门在离线时也能
    /// 命中本地答案，而不是缓存未命中后查询失败即 fail-open（issue #634 P0-2）。
    pub fn load_secret_settings(
        &self,
    ) -> anyhow::Result<std::collections::HashMap<String, (bool, u64)>> {
        let c = self.lock();
        let mut stmt =
            c.prepare("SELECT conv_id, enabled, ttl_ms FROM secret_ttls")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)? != 0,
                r.get::<_, i64>(2)?,
            ))
        })?;
        let mut out = std::collections::HashMap::new();
        for row in rows {
            let (conv, enabled, ttl) = row?;
            out.insert(conv, (enabled, ttl.max(0) as u64));
        }
        Ok(out)
    }

    /// 删除所有 `sent_at + ttl <= now` 的本地行。返回删除条数。
    pub fn purge_expired(&self, ttls: &[(String, u64)], now_ms: u64) -> anyhow::Result<usize> {
        let mut c = self.lock();
        let tx = c.transaction()?;
        let mut removed = 0usize;
        for (conv, ttl) in ttls.iter().filter(|(_, ttl)| *ttl > 0) {
            removed += tx.execute(
                "DELETE FROM local_messages
                 WHERE conv_id = ?1 AND sent_at_ms > 0 AND sent_at_ms + ?2 <= ?3",
                rusqlite::params![conv, *ttl as i64, now_ms as i64],
            )?;
        }
        tx.commit()?;
        Ok(removed)
    }

    /// Newest-first page (`before_seq = 0` = latest), returned ascending so
    /// the caller prepends directly; `limit`-sized pages, shorter page = end.
    pub fn page(
        &self,
        conv_id: &str,
        before_seq: i64,
        limit: usize,
    ) -> anyhow::Result<Vec<LocalRow>> {
        let limit = limit.clamp(1, 500) as i64;
        let mut rows = {
            let c = self.lock();
            let mut stmt = c.prepare(
                "SELECT seq, conv_id, sender, kind, text, media_id, payload, msg_id, quote_of, sent_at_ms
                 FROM local_messages
                 WHERE conv_id = ?1 AND (?2 = 0 OR seq < ?2)
                 ORDER BY seq DESC LIMIT ?3",
            )?;
            let rows = stmt.query_map(rusqlite::params![conv_id, before_seq, limit], |r| {
                let payload_text: Option<String> = r.get(6)?;
                Ok(LocalRow {
                    seq: r.get(0)?,
                    conv_id: r.get(1)?,
                    sender: r.get(2)?,
                    kind: r.get(3)?,
                    text: r.get(4)?,
                    media_id: r.get(5)?,
                    payload: payload_text.and_then(|t| serde_json::from_str(&t).ok()),
                    msg_id: r.get(7)?,
                    quote_of: r.get(8)?,
                    sent_at_ms: r.get(9)?,
                })
            })?;
            rows.collect::<std::result::Result<Vec<_>, _>>()?
        };
        rows.reverse();
        Ok(rows)
    }


    /// 有本地消息的会话清单（含各自最新一条的 seq 与时间），供新 UI 的
    /// 会话列表组装。会话排序由调用方做（置顶优先）。
    pub(crate) fn conversations(&self) -> anyhow::Result<Vec<(String, i64, i64)>> {
        let c = self.lock();
        let mut stmt = c.prepare(
            "SELECT conv_id, MAX(seq), MAX(sent_at_ms)
             FROM local_messages GROUP BY conv_id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)?,
            ))
        })?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }

}
