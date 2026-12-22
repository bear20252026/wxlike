//! `LocalStore` 的 core 桥事件流持久化：事件 journal、游标水位、按 scope/账号
//! 清理，以及匿名 scope → 账号 scope 的登录合并迁移。
//!
//! 这些方法原本都在 `store.rs` 的同一个 `impl LocalStore` 里；按职责拆到本模块，
//! 行为与可见性不变（仍是 `impl LocalStore` 的固有方法）。

use super::*;

impl LocalStore {
    // -----------------------------------------------------------------------
    // 第四轮：core 桥事件流跨重启持久化（core_event_journal / core_cursor_watermark）
    //
    // 所有写都走 self.lock() 这把 Mutex，与消息库共用同一条连接，天然串行；
    // 事件行 INSERT OR IGNORE（幂等），水位用 MAX 单调 upsert（并发乱序写也不回退）。
    // -----------------------------------------------------------------------

    /// 追加一条已 emit 的原始信封，并把该 (scope,stream) 水位单调抬到 seq。
    /// 重复 seq（异步重试/幂等）被忽略，不会产生重复行或水位回退。
    pub(crate) fn core_event_append(
        &self,
        scope: &str,
        stream_id: &str,
        seq: u64,
        event_id: &str,
        envelope_json: &str,
        now_ms: i64,
        epoch: &str,
    ) -> anyhow::Result<()> {
        let conn = self.lock();
        conn.execute(
            "INSERT OR IGNORE INTO core_event_journal \
             (scope, stream_id, seq, event_id, envelope, created_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            rusqlite::params![
                scope,
                stream_id,
                seq as i64,
                event_id,
                envelope_json,
                now_ms
            ],
        )?;
        conn.execute(
            "INSERT INTO core_cursor_watermark (scope, stream_id, epoch, seq, updated_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(scope, stream_id) DO UPDATE SET \
               seq = MAX(core_cursor_watermark.seq, excluded.seq), \
               epoch = excluded.epoch, updated_at_ms = excluded.updated_at_ms",
            rusqlite::params![scope, stream_id, epoch, seq as i64, now_ms],
        )?;
        Ok(())
    }

    /// 取 seq > after_seq 的原始信封（按 seq 升序），用于重启后真补发。
    /// 返回 `(seq, envelope_json)`；信封是当初 emit 的完整 JSON，不重新生成 id/游标。
    pub(crate) fn core_events_since(
        &self,
        scope: &str,
        stream_id: &str,
        after_seq: u64,
        limit: usize,
    ) -> anyhow::Result<Vec<(u64, String)>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT seq, envelope FROM core_event_journal \
             WHERE scope = ?1 AND stream_id = ?2 AND seq > ?3 \
             ORDER BY seq ASC LIMIT ?4",
        )?;
        let rows = stmt.query_map(
            rusqlite::params![scope, stream_id, after_seq as i64, limit as i64],
            |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?)),
        )?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row?);
        }
        Ok(out)
    }

    /// 读某 (scope,stream) 的持久水位 `(epoch, seq)`；无行返回 None。
    pub(crate) fn core_watermark_get(
        &self,
        scope: &str,
        stream_id: &str,
    ) -> anyhow::Result<Option<(String, u64)>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT epoch, seq FROM core_cursor_watermark \
             WHERE scope = ?1 AND stream_id = ?2",
        )?;
        let mut rows = stmt.query_map(rusqlite::params![scope, stream_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))
        })?;
        Ok(rows.next().transpose()?)
    }

    /// 全部 scope 里的最高水位 seq（登录/开库后用于把进程内 event_seq 抬到持久水位之上，
    /// 避免重启后 seq 从 1 重新数导致与旧行主键冲突、新事件被 INSERT OR IGNORE 丢掉）。
    pub(crate) fn core_watermark_max_seq(&self) -> anyhow::Result<u64> {
        let conn = self.lock();
        let max: Option<i64> =
            conn.query_row("SELECT MAX(seq) FROM core_cursor_watermark", [], |r| {
                r.get(0)
            })?;
        Ok(max.unwrap_or(0) as u64)
    }

    /// 某 (scope,stream) 现存最旧事件 seq；无事件返回 None。
    pub(crate) fn core_journal_oldest_seq(
        &self,
        scope: &str,
        stream_id: &str,
    ) -> anyhow::Result<Option<u64>> {
        let conn = self.lock();
        let min: Option<i64> = conn.query_row(
            "SELECT MIN(seq) FROM core_event_journal WHERE scope = ?1 AND stream_id = ?2",
            rusqlite::params![scope, stream_id],
            |r| r.get(0),
        )?;
        Ok(min.map(|v| v as u64))
    }

    /// 保留策略清理：先按时间窗口删旧行，再按条数上限删最旧行。
    /// **绝不删 core_cursor_watermark**（最新水位必须保留，否则重启游标回退）。
    /// 返回删除的事件行数。
    pub(crate) fn core_purge_retention(
        &self,
        scope: &str,
        stream_id: &str,
        keep_count: usize,
        max_age_ms: i64,
        now_ms: i64,
    ) -> anyhow::Result<usize> {
        let conn = self.lock();
        let by_age = conn.execute(
            "DELETE FROM core_event_journal \
             WHERE scope = ?1 AND stream_id = ?2 AND created_at_ms < ?3",
            rusqlite::params![scope, stream_id, now_ms - max_age_ms],
        )?;
        // 条数上限：保留 seq 最大的 keep_count 条，其余删除（子查询取最新 N 条的 seq）。
        let by_count = conn.execute(
            "DELETE FROM core_event_journal \
             WHERE scope = ?1 AND stream_id = ?2 AND seq NOT IN (\
               SELECT seq FROM core_event_journal \
               WHERE scope = ?1 AND stream_id = ?2 ORDER BY seq DESC LIMIT ?3)",
            rusqlite::params![scope, stream_id, keep_count as i64],
        )?;
        Ok(by_age + by_count)
    }

    /// 换服务器：清掉该 scope 的事件与水位（不同服务器事件流不能混）。
    /// 返回 `(删除的水位条数, 删除的事件行数)`，供 `app.connection.watermark.clear` 回执。
    pub(crate) fn core_scope_clear(&self, scope: &str) -> anyhow::Result<(usize, usize)> {
        let conn = self.lock();
        let events = conn.execute(
            "DELETE FROM core_event_journal WHERE scope = ?1",
            rusqlite::params![scope],
        )?;
        let watermarks = conn.execute(
            "DELETE FROM core_cursor_watermark WHERE scope = ?1",
            rusqlite::params![scope],
        )?;
        Ok((watermarks, events))
    }

    /// 退出登录/换号（账号未知时退化）：清掉全部 scope 的事件与水位（会话边界）。
    /// 返回 `(删除的水位条数, 删除的事件行数, 清掉的不同 scope 数)`。
    pub(crate) fn core_all_scopes_clear(&self) -> anyhow::Result<(usize, usize, usize)> {
        let conn = self.lock();
        // 先统计真实 scope 数（水位表与事件表取并集，避免只有事件行的 scope 漏计）。
        let scopes: i64 = conn.query_row(
            "SELECT COUNT(*) FROM ( \
               SELECT scope FROM core_cursor_watermark \
               UNION SELECT scope FROM core_event_journal \
             )",
            [],
            |r| r.get(0),
        )?;
        let events = conn.execute("DELETE FROM core_event_journal", [])?;
        let watermarks = conn.execute("DELETE FROM core_cursor_watermark", [])?;
        Ok((watermarks, events, scopes as usize))
    }

    /// 退出登录/换号（账号已知）：按"账号列"删该账号在所有服务器上的 scope。
    ///
    /// 账号列 = `substr(scope, instr(scope, char(10)) + 1)`（首个换行之后的全部字符），
    /// 严禁用 `LIKE '%account'` 匹配（会误中服务器 URL 子串）。返回
    /// `(删除的水位条数, 删除的事件行数, 清掉的不同 scope 数)`。
    pub(crate) fn core_account_scopes_clear(
        &self,
        account: &str,
    ) -> anyhow::Result<(usize, usize, usize)> {
        let conn = self.lock();
        // 账号列：首个换行之后的全部字符；scope 编码为 server_base + '\n' + account。
        let account_col = "substr(scope, instr(scope, char(10)) + 1)";
        let scopes: i64 = conn.query_row(
            &format!(
                "SELECT COUNT(*) FROM ( \
                   SELECT scope FROM core_cursor_watermark WHERE {account_col} = ?1 \
                   UNION SELECT scope FROM core_event_journal WHERE {account_col} = ?1 \
                 )"
            ),
            rusqlite::params![account],
            |r| r.get(0),
        )?;
        let events = conn.execute(
            &format!("DELETE FROM core_event_journal WHERE {account_col} = ?1"),
            rusqlite::params![account],
        )?;
        let watermarks = conn.execute(
            &format!("DELETE FROM core_cursor_watermark WHERE {account_col} = ?1"),
            rusqlite::params![account],
        )?;
        Ok((watermarks, events, scopes as usize))
    }

    /// 第六轮一次性旧数据清理：删掉第五轮"只有服务器基址、没有换行+账号段"的旧 scope 行。
    ///
    /// 旧行 `instr(scope, char(10)) = 0`，无法归属任何账号；清掉等价一次 `stream_reset`，
    /// 不许假装能续上。幂等：首次开库删完后后续调用匹配 0 行。返回 `(水位条数, 事件行数)`。
    pub(crate) fn core_legacy_scope_cleanup(&self) -> anyhow::Result<(usize, usize)> {
        let conn = self.lock();
        let legacy = "instr(scope, char(10)) = 0";
        let events = conn.execute(
            &format!("DELETE FROM core_event_journal WHERE {legacy}"),
            [],
        )?;
        let watermarks = conn.execute(
            &format!("DELETE FROM core_cursor_watermark WHERE {legacy}"),
            [],
        )?;
        Ok((watermarks, events))
    }

    /// 第七轮 A1：登录成功拿到 user_id 后，把匿名 scope（`server\n-`）的事件 journal
    /// 与水位合并进账号 scope（`server\n<account>`）。
    ///
    /// - journal：先 `INSERT OR IGNORE` 进新 scope（同一 `(stream_id, seq)` 新行已存在时
    ///   以新 scope 已有行为准，**不覆盖、不重排**），再按旧 scope 删除；
    /// - watermark：逐 `(stream_id)` 取 `max(seq)`，epoch 跟随 seq 更大的一侧，单调不回退；
    /// - 幂等：旧 scope 清空后重复调用移动 0 行、不报错；journal 行数守恒（主键冲突丢弃是
    ///   契约明确允许的"以新行为准"）。
    ///
    /// key 编码复用 `core_bridge::persist_scope_key`（`server + '\n' + account`，未知账号 `-`），
    /// 不在此另造编码。返回 `(从旧 scope 删除的 journal 行数, 从旧 scope 删除的水位行数)`。
    pub(crate) fn core_migrate_anonymous_scope(
        &self,
        server: &str,
        account: &str,
    ) -> anyhow::Result<(usize, usize)> {
        let old_scope = crate::core_bridge::persist_scope_key(server, None);
        let new_scope = crate::core_bridge::persist_scope_key(server, Some(account));
        let mut conn = self.lock();
        let tx = conn.transaction()?;

        // 1) journal：INSERT OR IGNORE 到新 scope，再删旧 scope 全部行。
        tx.execute(
            "INSERT OR IGNORE INTO core_event_journal \
             (scope, stream_id, seq, event_id, envelope, created_at_ms) \
             SELECT ?1, stream_id, seq, event_id, envelope, created_at_ms \
             FROM core_event_journal WHERE scope = ?2",
            rusqlite::params![new_scope, old_scope],
        )?;
        let moved_events = tx.execute(
            "DELETE FROM core_event_journal WHERE scope = ?1",
            rusqlite::params![old_scope],
        )?;

        // 2) watermark：读旧 scope 每个 (stream_id)，与新 scope 合并取大。
        let mut stmt = tx.prepare(
            "SELECT stream_id, epoch, seq, updated_at_ms \
             FROM core_cursor_watermark WHERE scope = ?1",
        )?;
        let old_rows: Vec<(String, String, i64, i64)> = stmt
            .query_map(rusqlite::params![old_scope], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        drop(stmt);

        for (stream_id, old_epoch, old_seq, old_updated) in old_rows {
            merge_anonymous_watermark(
                &tx,
                &new_scope,
                &stream_id,
                &old_epoch,
                old_seq,
                old_updated,
            )?;
        }
        let moved_watermarks = tx.execute(
            "DELETE FROM core_cursor_watermark WHERE scope = ?1",
            rusqlite::params![old_scope],
        )?;

        tx.commit()?;
        Ok((moved_events, moved_watermarks))
    }
}

/// 把旧匿名 scope 的一条水位合并进登录 scope：
/// 新 scope 无此 stream 则整体迁入；旧侧 seq 更大则单调抬升（epoch 跟随旧侧）；
/// 否则新侧已领先，保持不动（不覆盖、不回退）。
fn merge_anonymous_watermark(
    tx: &rusqlite::Transaction<'_>,
    new_scope: &str,
    stream_id: &str,
    old_epoch: &str,
    old_seq: i64,
    old_updated: i64,
) -> anyhow::Result<()> {
    let existing: Option<(String, i64, i64)> = tx
        .query_row(
            "SELECT epoch, seq, updated_at_ms FROM core_cursor_watermark \
             WHERE scope = ?1 AND stream_id = ?2",
            rusqlite::params![new_scope, stream_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok();
    match existing {
        None => {
            // 新 scope 无此 stream：整体迁入（scope 换成新 key）。
            tx.execute(
                "INSERT INTO core_cursor_watermark \
                 (scope, stream_id, epoch, seq, updated_at_ms) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![new_scope, stream_id, old_epoch, old_seq, old_updated],
            )?;
        }
        Some((_new_epoch, new_seq, _new_updated)) if old_seq > new_seq => {
            // 旧侧 seq 更大：epoch 跟随旧侧，水位单调抬升。
            tx.execute(
                "UPDATE core_cursor_watermark SET epoch = ?3, seq = ?4, updated_at_ms = ?5 \
                 WHERE scope = ?1 AND stream_id = ?2",
                rusqlite::params![new_scope, stream_id, old_epoch, old_seq, old_updated],
            )?;
        }
        Some(_) => {
            // old_seq <= new_seq（含相等）：新侧已领先，以新行为准，不覆盖、不回退。
        }
    }
    Ok(())
}
