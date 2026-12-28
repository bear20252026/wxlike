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
        // 去重权威是统一 schema 的部分唯一索引
        // `idx_local_messages_conv_msg_uniq(conv_id, msg_id) WHERE msg_id <> ''`
        // （v2 迁移建；见 ADR-004）：HTTP 发送成功先写本地回显（seq 取本地
        // next_seq），随后 `messages.page` 的 `merge_server_history` 又把同一条
        // 服务端历史行 append 进来（seq 是服务端序号），旧主键
        // `(conv_id, seq, msg_id)` 因 seq 不同挡不住。这里不再先查后插（两个
        // 连接/进程并发时存在 TOCTOU 窗口），直接依赖数据库唯一约束忽略冲突，
        // 保留先到的那一行（本地回显）；空 `msg_id` 行被部分索引豁免。
        conn.execute(
            "INSERT INTO local_messages
             (conv_id, seq, msg_id, sender, kind, text, media_id, payload, quote_of, sent_at_ms)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT DO NOTHING",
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

    /// 每个会话本地已见的最大 seq：重连后据此发送 v3 `Resume`。
    /// 只返回 seq > 0 的会话（纯本地乐观回显用本地序号，不作为服务端游标）。
    pub fn conversation_cursors(&self) -> anyhow::Result<Vec<(String, u64)>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT conv_id, MAX(seq) FROM local_messages WHERE seq > 0 GROUP BY conv_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = Vec::new();
        for row in rows {
            let (conv, seq) = row?;
            if seq > 0 {
                out.push((conv, seq as u64));
            }
        }
        Ok(out)
    }

    /// 记住会话的消失消息设置；服务端仍是唯一真相，这里只负责重启后还能清理。
    pub fn set_secret_ttl(&self, conv_id: &str, enabled: bool, ttl_ms: u64) -> anyhow::Result<()> {
        // u64→i64 显式饱和到 `i64::MAX`（与 e2ee 内核
        // `crates/platform/src/domain/groups_admin/core.rs` 的 `invite_expires_at`
        // 哨兵饱和一致：超 i64 的 TTL 表示"远未来过期"），避免 `ttl_ms as i64`
        // 在 `ttl_ms > i64::MAX` 时回绕成负值落库（负 TTL 会让清理/比较反转，
        // 见 #685 相邻 MEDIUM）。
        let ttl_i64 = i64::try_from(ttl_ms).unwrap_or(i64::MAX);
        self.lock().execute(
            "INSERT INTO secret_ttls(conv_id, enabled, ttl_ms) VALUES(?1, ?2, ?3)
             ON CONFLICT(conv_id) DO UPDATE SET
               enabled = excluded.enabled,
               ttl_ms  = excluded.ttl_ms",
            rusqlite::params![conv_id, enabled as i64, ttl_i64],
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
        let mut stmt = c.prepare("SELECT conv_id, enabled, ttl_ms FROM secret_ttls")?;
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
    ///
    /// 安全约束：`ttl_ms > i64::MAX` 时视为"远未来/无限"，**跳过该会话的清理**
    /// （fail-closed），绝不把 u64 强转成负 i64 后让 `sent_at_ms + 负 ttl <= now`
    /// 误删该会话全部消息；这与 e2ee 内核把超大 TTL 饱和为"远未来过期"的意图一致。
    /// 截止时间在 Rust 侧用饱和减法算出，避免 SQL 内 `sent_at_ms + ttl` 溢出。
    pub fn purge_expired(&self, ttls: &[(String, u64)], now_ms: u64) -> anyhow::Result<usize> {
        let mut c = self.lock();
        let tx = c.transaction()?;
        let mut removed = 0usize;
        for (conv, ttl) in ttls.iter().filter(|(_, ttl)| *ttl > 0) {
            if *ttl > i64::MAX as u64 {
                // 超大 TTL：没有任何现实时间戳会到期，跳过、不删除。
                continue;
            }
            let cutoff_ms = match i64::try_from(now_ms.saturating_sub(*ttl)) {
                Ok(v) => v,
                Err(_) => continue, // 理论不可达（epoch 毫秒远小于 i64::MAX）；防御性跳过
            };
            removed += tx.execute(
                "DELETE FROM local_messages
                 WHERE conv_id = ?1 AND sent_at_ms > 0 AND sent_at_ms <= ?2",
                rusqlite::params![conv, cutoff_ms],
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

#[cfg(test)]
mod unique_constraint_tests {
    //! ADR-004 / B3：`local_messages` 的 `(conv_id, msg_id)` 唯一性由数据库
    //! 部分唯一索引兜底，不依赖单连接内的"先查后插"；跨连接并发写入也必须
    //! 只留一行，空 `msg_id` 的本地草稿/占位行仍被豁免。

    use super::*;

    fn unique_db(tag: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "wxlike-store-unique-{tag}-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        p
    }

    fn append(store: &LocalStore, conv: &str, seq: i64, msg_id: &str, text: &str) {
        store
            .append(&serde_json::json!({
                "conv_id": conv,
                "seq": seq,
                "msg_id": msg_id,
                "sender": "u1",
                "kind": "text",
                "text": text,
                "sent_at_ms": 1_000 + seq,
            }))
            .expect("append");
    }

    fn cleanup(path: &std::path::Path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn duplicate_conv_msg_id_from_two_connections_keeps_first_row() {
        let db = unique_db("conns");
        let first = LocalStore::open(&db).expect("open first");
        let second = LocalStore::open(&db).expect("open second");
        // 两个连接（等价两个进程）写入同一个 (conv_id, msg_id)，seq 不同：
        // 旧主键 (conv_id, seq, msg_id) 挡不住，必须由部分唯一索引拦住第二行。
        append(&first, "c1", 1, "m-dup", "first");
        append(&second, "c1", 2, "m-dup", "second");
        append(&first, "c1", 3, "m-dup", "third");

        let rows = second.page("c1", 0, 10).expect("page");
        assert_eq!(rows.len(), 1, "同一 (conv_id, msg_id) 只允许一行");
        assert_eq!(
            rows[0].seq, 1,
            "保留先写入者（本地回显），后到者被唯一约束忽略"
        );
        assert_eq!(rows[0].text.as_deref(), Some("first"));
        drop(first);
        drop(second);

        // 重新打开同一库：唯一约束与数据仍生效。
        let reopened = LocalStore::open(&db).expect("reopen");
        assert_eq!(reopened.page("c1", 0, 10).expect("page").len(), 1);
        drop(reopened);
        cleanup(&db);
    }

    #[test]
    fn empty_msg_id_rows_are_exempt_from_partial_unique_index() {
        let db = unique_db("empty");
        let store = LocalStore::open(&db).expect("open");
        // 空 msg_id（本地草稿/旧乐观行）不参与 (conv_id, msg_id) 去重；
        // 主键包含 seq，所以不同 seq 的空 msg_id 行都能保留。
        append(&store, "c1", 1, "", "draft-1");
        append(&store, "c1", 2, "", "draft-2");

        let rows = store.page("c1", 0, 10).expect("page");
        assert_eq!(rows.len(), 2, "空 msg_id 行必须被部分唯一索引豁免");
        drop(store);
        cleanup(&db);
    }
}

#[cfg(test)]
mod ttl_overflow_tests {
    //! 回归 #685 相邻 MEDIUM：服务端下发 `ttl_ms > i64::MAX` 时，旧代码 `ttl as i64`
    //! 回绕成负值，purge SQL 会把该会话所有 `sent_at_ms > 0` 的本地消息误删。
    //! 修复后超大 TTL 必须 fail-closed（跳过清理 / 写入饱和为正哨兵），不得误删。

    use super::*;

    fn unique_db(tag: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "wxlike-ttl-overflow-{tag}-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        p
    }

    fn seed(store: &LocalStore, conv: &str, msg_id: &str, sent_at_ms: u64) {
        store
            .append(&serde_json::json!({
                "conv_id": conv,
                "seq": sent_at_ms as i64,
                "msg_id": msg_id,
                "sender": "u1",
                "kind": "text",
                "text": "hi",
                "sent_at_ms": sent_at_ms,
            }))
            .expect("append seed");
    }

    fn cleanup(path: &std::path::Path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
    }

    #[test]
    fn oversized_ttl_never_deletes_messages() {
        let db = unique_db("purge");
        let store = LocalStore::open(&db).expect("open");
        seed(&store, "c1", "m1", 1_000);
        seed(&store, "c1", "m2", 2_000);

        // u64::MAX 与 i64::MAX+1 都曾在 `as i64` 后回绕为负，旧实现会误删两行。
        for huge in [u64::MAX, i64::MAX as u64 + 1] {
            let removed = store
                .purge_expired(&[("c1".to_string(), huge)], 10_000)
                .expect("purge 超大 TTL 不应报错");
            assert_eq!(removed, 0, "TTL={huge} 不得删除任何消息");
        }
        assert_eq!(store.page("c1", 0, 10).expect("page").len(), 2);

        // 正常小 TTL 的到期清理仍生效（回归保护，证明不是整体跳过 purge）。
        let removed = store
            .purge_expired(&[("c1".to_string(), 1)], 10_000)
            .expect("normal purge");
        assert_eq!(removed, 2, "sent_at=1000/2000 相对 now=10000、ttl=1 均到期");
        assert_eq!(store.page("c1", 0, 10).expect("page").len(), 0);

        drop(store);
        cleanup(&db);
    }

    #[test]
    fn oversized_ttl_write_is_saturated_positive_not_negative() {
        let db = unique_db("write");
        let store = LocalStore::open(&db).expect("open");
        store
            .set_secret_ttl("c1", true, u64::MAX)
            .expect("set_secret_ttl 超大值应被饱和接受而非报错");

        let ttls = store.load_secret_ttls().expect("load");
        let stored = ttls.get("c1").copied().expect("TTL 已持久化");
        assert_eq!(
            stored,
            i64::MAX as u64,
            "超大 TTL 饱和为 i64::MAX（正哨兵）"
        );
        assert!(stored > 0, "绝不能回绕成负值/0");

        drop(store);
        cleanup(&db);
    }
}
