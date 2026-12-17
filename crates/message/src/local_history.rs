//! 桌面端本地历史库（G03 桌面三块之一：本地历史）。
//!
//! 设计边界（诚实口径）：
//! * 这是**本机离线可读**的消息副本，与服务端读扩散信箱 [`super::model::MailMessage`]
//!   （`mailbox` 表，G03-01/02/03 服务端域）分开存储，不冒充服务端真相。
//! * 在线增量合并按 `msg_id` 全局唯一 `INSERT OR IGNORE` 去重；重复补发/重放
//!   不会产生第二行。同步水位 `local_history_cursor` 只记"已合并最大 seq"，
//!   事件流补发由 core_bridge 的 journal/持久游标负责，两者分工、不重复补发。
//! * 搜索是本机 `LIKE` 检索（不依赖 FTS5 编译选项）；保留期/容量清理是真实
//!   DELETE，不是"界面上看不见"。
//! * 秘密聊天消息**不得**写入本表（见 [`super::secret_chat`]）：密钥与明文都
//!   不落盘到消息库，秘密消息只存在于进程内存的销毁状态机里。

use rusqlite::{params, OptionalExtension as _};
use wxlike_core::tx::ConnectionTx as _;

use super::{MailError, MessageStore, Result};

/// 本地历史默认保留期（天）：用户未显式配置时的保守值。
pub const DEFAULT_RETENTION_DAYS: u64 = 180;
/// 单会话默认容量上限（条）：超出后保留最新 N 条。
pub const DEFAULT_MAX_MESSAGES: u64 = 10_000;
/// 分页上限，防止一次拉全表。
pub const MAX_HISTORY_PAGE: usize = 500;
/// 搜索片段最大字符数。
const SNIPPET_CHARS: usize = 80;
/// 一天的毫秒数（保留期天数 → 时间戳截止线）。
const MS_PER_DAY_MS: u64 = 86_400_000;

/// 一条待合并/已读出的本地历史消息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalHistoryRow {
    pub conv_id: String,
    pub msg_id: String,
    pub seq: u64,
    pub sender: String,
    pub kind: String,
    pub text: String,
    pub media_id: String,
    pub payload: String,
    pub quote_of: String,
    pub sent_at_ms: u64,
    pub received_at_ms: u64,
    /// `sync`（在线增量合并）| `send`（本机发送回显）| `local`（纯本地）。
    pub source: String,
}

/// 一页本地历史（新→旧读出，内部反转为升序，调用方直接 prepend）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalHistoryPage {
    pub items: Vec<LocalHistoryRow>,
    /// 下一页游标（本页最旧一条的 seq）；`None` 表示已到开头。
    pub next_before_seq: Option<u64>,
    pub has_more: bool,
}

/// 搜索命中。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistorySearchHit {
    pub msg_id: String,
    pub conv_id: String,
    pub seq: u64,
    pub sender: String,
    pub kind: String,
    pub snippet: String,
    pub sent_at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistorySearchPage {
    pub items: Vec<HistorySearchHit>,
    pub next_after_id: Option<i64>,
    pub has_more: bool,
}

/// 保留策略（生效值）。`conv_id="*"` 是全局默认行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetentionPolicy {
    pub conv_id: String,
    pub retention_days: u64,
    pub max_messages: u64,
    /// `conv`（会话显式配置）| `global`（全局行）| `default`（代码默认）。
    pub source: String,
}

/// 一次清理的真实删除计数。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PurgeReport {
    pub deleted_by_age: u64,
    pub deleted_by_capacity: u64,
    pub remaining: u64,
}

/// 合并结果：插入/去重计数与合并后水位。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MergeReport {
    pub inserted: u64,
    pub duplicated: u64,
    pub cursor_seq: u64,
}

/// 跳转定位窗口：目标 seq 附近的升序消息与目标下标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JumpWindow {
    pub conv_id: String,
    pub target_seq: u64,
    pub items: Vec<LocalHistoryRow>,
    /// 目标消息在 `items` 中的下标；目标不在本地库时为 `None`（返回最近窗口）。
    pub target_index: Option<usize>,
}

impl MessageStore {
    /// 在线增量合并：`msg_id` 唯一去重，重复行不覆盖、不重排；水位单调。
    /// 同一事务内写消息与游标，事务中断无半批。
    pub fn local_history_merge(&self, rows: &[LocalHistoryRow]) -> Result<MergeReport> {
        if rows.is_empty() {
            return Ok(MergeReport::default());
        }
        let now = wxlike_core::types::now_ms();
        let mut conn = self.c();
        conn.with_tx(|tx| -> Result<MergeReport> {
            let mut inserted = 0u64;
            let mut duplicated = 0u64;
            let mut max_seq = 0u64;
            for row in rows {
                validate_history_row(row)?;
                let received = if row.received_at_ms > 0 {
                    row.received_at_ms
                } else {
                    now
                };
                if insert_history_row_tx(tx, row, received)? {
                    inserted += 1;
                } else {
                    duplicated += 1;
                }
                max_seq = max_seq.max(row.seq);
            }
            upsert_merge_cursors_tx(tx, rows, now)?;
            Ok(MergeReport {
                inserted,
                duplicated,
                cursor_seq: max_seq,
            })
        })
    }

    /// 按会话分页（`before_seq=0` = 最新一页），返回升序 items 与下一页游标。
    pub fn local_history_page(
        &self,
        conv_id: &str,
        before_seq: u64,
        limit: usize,
    ) -> Result<LocalHistoryPage> {
        let limit = limit.clamp(1, MAX_HISTORY_PAGE) as i64;
        let c = self.c();
        let mut stmt = c.prepare(
            "SELECT conv_id, msg_id, seq, sender, kind, text, media_id, payload,
                    quote_of, sent_at_ms, received_at_ms, source
               FROM local_history_message
              WHERE conv_id = ?1 AND (?2 = 0 OR seq < ?2)
              ORDER BY seq DESC LIMIT ?3",
        )?;
        let mut rows = stmt
            .query_map(
                params![conv_id, before_seq as i64, limit + 1],
                row_to_history_row,
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let has_more = rows.len() > limit as usize;
        if has_more {
            rows.truncate(limit as usize);
        }
        rows.reverse();
        let next_before_seq = if has_more {
            rows.first().map(|r| r.seq)
        } else {
            None
        };
        Ok(LocalHistoryPage {
            items: rows,
            next_before_seq,
            has_more,
        })
    }

    /// 跳转定位：取目标 seq 前后窗口（升序），目标不在库中时返回最近窗口。
    pub fn local_history_jump(
        &self,
        conv_id: &str,
        target_seq: u64,
        before: usize,
        after: usize,
    ) -> Result<JumpWindow> {
        let before = before.clamp(0, 200);
        let after = after.clamp(0, 200);
        let c = self.c();
        let mut items = Vec::new();
        // <= target 的最近 before+1 条（DESC 取出后反转）。
        {
            let mut stmt = c.prepare(
                "SELECT conv_id, msg_id, seq, sender, kind, text, media_id, payload,
                        quote_of, sent_at_ms, received_at_ms, source
                   FROM local_history_message
                  WHERE conv_id = ?1 AND (?2 = 0 OR seq <= ?2)
                  ORDER BY seq DESC LIMIT ?3",
            )?;
            let mut rows = stmt
                .query_map(
                    params![conv_id, target_seq as i64, (before + 1) as i64],
                    row_to_history_row,
                )?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            rows.reverse();
            items.extend(rows);
        }
        // > target 的最近 after 条（ASC）。
        if after > 0 {
            let mut stmt = c.prepare(
                "SELECT conv_id, msg_id, seq, sender, kind, text, media_id, payload,
                        quote_of, sent_at_ms, received_at_ms, source
                   FROM local_history_message
                  WHERE conv_id = ?1 AND seq > ?2
                  ORDER BY seq ASC LIMIT ?3",
            )?;
            let rows = stmt
                .query_map(
                    params![conv_id, target_seq as i64, after as i64],
                    row_to_history_row,
                )?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            items.extend(rows);
        }
        let target_index = items.iter().position(|r| r.seq == target_seq);
        Ok(JumpWindow {
            conv_id: conv_id.to_string(),
            target_seq,
            items,
            target_index,
        })
    }

    /// 本机搜索：`conv_id=None` 搜全部会话；keyset 按行 id 翻页。
    pub fn local_history_search(
        &self,
        conv_id: Option<&str>,
        query: &str,
        after_id: Option<i64>,
        limit: usize,
    ) -> Result<HistorySearchPage> {
        let query = query.trim();
        if query.is_empty() {
            return Err(MailError::InvalidInput("搜索关键词不能为空"));
        }
        let limit = limit.clamp(1, MAX_HISTORY_PAGE) as i64;
        let like = format!("%{}%", escape_like(query));
        let c = self.c();
        let mut stmt = c.prepare(
            "SELECT id, msg_id, conv_id, seq, sender, kind, text, sent_at_ms
               FROM local_history_message
              WHERE (?1 IS NULL OR conv_id = ?1)
                AND text LIKE ?2 ESCAPE '\\'
                AND (?3 IS NULL OR id > ?3)
              ORDER BY id ASC LIMIT ?4",
        )?;
        let mut rows = stmt
            .query_map(params![conv_id, like, after_id, limit + 1], |r| {
                let text: String = r.get(6)?;
                let q = query.to_lowercase();
                let snippet = make_snippet(&text, &q);
                Ok(HistorySearchHit {
                    msg_id: r.get(1)?,
                    conv_id: r.get(2)?,
                    seq: r.get::<_, i64>(3)? as u64,
                    sender: r.get(4)?,
                    kind: r.get(5)?,
                    snippet,
                    sent_at_ms: r.get::<_, i64>(7)? as u64,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let has_more = rows.len() > limit as usize;
        if has_more {
            rows.truncate(limit as usize);
        }
        // 取最后一条的行 id 作为 keyset 游标（hit 不暴露内部自增 id）。
        let next_after_id = if has_more {
            c.query_row(
                "SELECT id FROM local_history_message WHERE msg_id = ?1",
                params![rows.last().map(|h| h.msg_id.clone()).unwrap_or_default()],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
        } else {
            None
        };
        Ok(HistorySearchPage {
            items: rows,
            next_after_id,
            has_more,
        })
    }

    /// 读生效保留策略：会话行 > 全局行 > 代码默认。
    pub fn local_history_retention_get(&self, conv_id: &str) -> Result<RetentionPolicy> {
        let c = self.c();
        let row: Option<(i64, i64)> = c
            .query_row(
                "SELECT retention_days, max_messages FROM local_history_retention
                  WHERE conv_id = ?1",
                params![conv_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((days, max)) = row {
            return Ok(RetentionPolicy {
                conv_id: conv_id.to_string(),
                retention_days: days as u64,
                max_messages: max as u64,
                source: "conv".into(),
            });
        }
        let global: Option<(i64, i64)> = c
            .query_row(
                "SELECT retention_days, max_messages FROM local_history_retention
                  WHERE conv_id = '*'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((days, max)) = global {
            return Ok(RetentionPolicy {
                conv_id: conv_id.to_string(),
                retention_days: days as u64,
                max_messages: max as u64,
                source: "global".into(),
            });
        }
        Ok(RetentionPolicy {
            conv_id: conv_id.to_string(),
            retention_days: DEFAULT_RETENTION_DAYS,
            max_messages: DEFAULT_MAX_MESSAGES,
            source: "default".into(),
        })
    }

    /// 写保留策略（`conv_id="*"` 为全局）。0 表示该维度不限。幂等 upsert。
    pub fn local_history_retention_set(
        &self,
        conv_id: &str,
        retention_days: u64,
        max_messages: u64,
    ) -> Result<RetentionPolicy> {
        if retention_days > 3650 {
            return Err(MailError::InvalidInput("保留期最长 3650 天"));
        }
        if max_messages > 1_000_000 {
            return Err(MailError::InvalidInput("单会话容量上限过大"));
        }
        let now = wxlike_core::types::now_ms();
        {
            let c = self.c();
            c.execute(
                "INSERT INTO local_history_retention(conv_id, retention_days, max_messages, updated_at)
                 VALUES(?1, ?2, ?3, ?4)
                 ON CONFLICT(conv_id) DO UPDATE SET
                   retention_days = excluded.retention_days,
                   max_messages = excluded.max_messages,
                   updated_at = excluded.updated_at",
                params![conv_id, retention_days as i64, max_messages as i64, now as i64],
            )?;
        } // 先释放 MutexGuard，再走 self.c() 读回，避免 std Mutex 不可重入导致死锁。
        self.local_history_retention_get(conv_id)
    }

    /// 按保留期 + 容量真实清理。先按年龄删，再按每会话容量保留最新 N 条。
    pub fn local_history_purge(&self, now_ms: u64) -> Result<PurgeReport> {
        let mut conn = self.c();
        conn.with_tx(|tx| -> Result<PurgeReport> {
            let deleted_by_age = purge_by_age_tx(tx, now_ms)?;
            let deleted_by_capacity = purge_by_capacity_tx(tx)?;
            let remaining = count_history_rows_tx(tx)?;
            Ok(PurgeReport {
                deleted_by_age,
                deleted_by_capacity,
                remaining,
            })
        })
    }

    /// 清空某会话的**本机**历史（消息副本与同步水位）；不影响服务端信箱。
    pub fn local_history_clear(&self, conv_id: &str) -> Result<u64> {
        let mut conn = self.c();
        conn.with_tx(|tx| -> Result<u64> {
            let deleted = tx.execute(
                "DELETE FROM local_history_message WHERE conv_id = ?1",
                params![conv_id],
            )? as u64;
            tx.execute(
                "DELETE FROM local_history_cursor WHERE conv_id = ?1",
                params![conv_id],
            )?;
            Ok(deleted)
        })
    }

    /// 本机历史统计（条数/最早最晚时间），供设置页展示真实占用。
    pub fn local_history_stats(&self, conv_id: &str) -> Result<(u64, u64, u64)> {
        let c = self.c();
        let row: (i64, i64, i64) = c.query_row(
            "SELECT COUNT(*), COALESCE(MIN(sent_at_ms),0), COALESCE(MAX(sent_at_ms),0)
               FROM local_history_message WHERE conv_id = ?1",
            params![conv_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        Ok((row.0 as u64, row.1 as u64, row.2 as u64))
    }
}

/// 校验待合并行的必填键：conv_id/msg_id 去空白后非空。
fn validate_history_row(row: &LocalHistoryRow) -> Result<()> {
    if row.msg_id.trim().is_empty() || row.conv_id.trim().is_empty() {
        return Err(MailError::InvalidInput("本地历史行缺少 conv_id/msg_id"));
    }
    Ok(())
}

/// 事务内插入一条本地历史（`INSERT OR IGNORE` 去重）；返回 true 表示新插入。
fn insert_history_row_tx(
    tx: &rusqlite::Transaction<'_>,
    row: &LocalHistoryRow,
    received_at_ms: u64,
) -> Result<bool> {
    let changes = tx.execute(
        "INSERT OR IGNORE INTO local_history_message(
           conv_id, msg_id, seq, sender, kind, text, media_id, payload,
           quote_of, sent_at_ms, received_at_ms, source)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12)",
        params![
            row.conv_id,
            row.msg_id,
            row.seq as i64,
            row.sender,
            row.kind,
            row.text,
            row.media_id,
            row.payload,
            row.quote_of,
            row.sent_at_ms as i64,
            received_at_ms as i64,
            row.source,
        ],
    )?;
    Ok(changes == 1)
}

/// 按会话分别推进合并水位（一批跨会话时逐会话 upsert，水位单调取 MAX）。
fn upsert_merge_cursors_tx(
    tx: &rusqlite::Transaction<'_>,
    rows: &[LocalHistoryRow],
    now_ms: u64,
) -> Result<()> {
    let mut by_conv: std::collections::HashMap<&str, u64> = std::collections::HashMap::new();
    for row in rows {
        let entry = by_conv.entry(row.conv_id.as_str()).or_insert(0);
        *entry = (*entry).max(row.seq);
    }
    for (conv_id, seq) in by_conv {
        tx.execute(
            "INSERT INTO local_history_cursor(conv_id, last_sync_seq, last_sync_at_ms, updated_at)
             VALUES(?1, ?2, ?3, ?3)
             ON CONFLICT(conv_id) DO UPDATE SET
               last_sync_seq = MAX(local_history_cursor.last_sync_seq, excluded.last_sync_seq),
               last_sync_at_ms = excluded.last_sync_at_ms,
               updated_at = excluded.updated_at",
            params![conv_id, seq as i64, now_ms as i64],
        )?;
    }
    Ok(())
}

/// 年龄清理：逐保留策略行应用截止线；无全局默认行时补应用代码默认保留期。
fn purge_by_age_tx(tx: &rusqlite::Transaction<'_>, now_ms: u64) -> Result<u64> {
    let mut deleted = 0u64;
    let mut stmt = tx.prepare(
        "SELECT conv_id, retention_days FROM local_history_retention
          WHERE retention_days > 0",
    )?;
    let policies: Vec<(String, u64)> = stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(stmt);
    for (conv_id, days) in &policies {
        let cutoff = now_ms.saturating_sub(days * MS_PER_DAY_MS);
        if conv_id == "*" {
            deleted += tx.execute(
                "DELETE FROM local_history_message
                  WHERE sent_at_ms > 0 AND sent_at_ms < ?1",
                params![cutoff as i64],
            )? as u64;
        } else {
            deleted += tx.execute(
                "DELETE FROM local_history_message
                  WHERE conv_id = ?1 AND sent_at_ms > 0 AND sent_at_ms < ?2",
                params![conv_id, cutoff as i64],
            )? as u64;
        }
    }
    // 默认策略（无显式全局行时）也应用。
    let has_global = policies.iter().any(|(c, _)| c == "*");
    if !has_global {
        let cutoff = now_ms.saturating_sub(DEFAULT_RETENTION_DAYS * MS_PER_DAY_MS);
        deleted += tx.execute(
            "DELETE FROM local_history_message
              WHERE sent_at_ms > 0 AND sent_at_ms < ?1",
            params![cutoff as i64],
        )? as u64;
    }
    Ok(deleted)
}

/// 容量清理：逐容量策略行按会话保留最新 N 条；无全局默认行时补应用代码默认容量。
fn purge_by_capacity_tx(tx: &rusqlite::Transaction<'_>) -> Result<u64> {
    let mut deleted = 0u64;
    let mut cap_stmt = tx.prepare(
        "SELECT conv_id, max_messages FROM local_history_retention
          WHERE max_messages > 0",
    )?;
    let caps: Vec<(String, u64)> = cap_stmt
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    drop(cap_stmt);
    for (conv_id, max) in &caps {
        if conv_id == "*" {
            for cid in distinct_conv_ids(tx)? {
                deleted += purge_capacity_tx(tx, &cid, *max)?;
            }
        } else {
            deleted += purge_capacity_tx(tx, conv_id, *max)?;
        }
    }
    // 默认容量。
    let has_global_cap = caps.iter().any(|(c, _)| c == "*");
    if !has_global_cap {
        for cid in distinct_conv_ids(tx)? {
            deleted += purge_capacity_tx(tx, &cid, DEFAULT_MAX_MESSAGES)?;
        }
    }
    Ok(deleted)
}

/// 统计本地历史消息总行数（清理后剩余量）。
fn count_history_rows_tx(tx: &rusqlite::Transaction<'_>) -> Result<u64> {
    let remaining: i64 = tx.query_row("SELECT COUNT(*) FROM local_history_message", [], |r| {
        r.get(0)
    })?;
    Ok(remaining as u64)
}

/// 事务内取全部出现过的会话 id（容量清理逐会话执行）。
fn distinct_conv_ids(tx: &rusqlite::Transaction<'_>) -> Result<Vec<String>> {
    let mut stmt = tx.prepare("SELECT DISTINCT conv_id FROM local_history_message")?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
}

/// 容量清理事务内原语：保留每会话最新 `max` 条（按 seq 倒序），删其余。
fn purge_capacity_tx(tx: &rusqlite::Transaction<'_>, conv_id: &str, max: u64) -> Result<u64> {
    let deleted = tx.execute(
        "DELETE FROM local_history_message
          WHERE conv_id = ?1
            AND id NOT IN (
              SELECT id FROM local_history_message
               WHERE conv_id = ?1
               ORDER BY seq DESC, id DESC LIMIT ?2
            )",
        params![conv_id, max as i64],
    )?;
    Ok(deleted as u64)
}

fn row_to_history_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<LocalHistoryRow> {
    Ok(LocalHistoryRow {
        conv_id: r.get(0)?,
        msg_id: r.get(1)?,
        seq: r.get::<_, i64>(2)? as u64,
        sender: r.get(3)?,
        kind: r.get(4)?,
        text: r.get(5)?,
        media_id: r.get(6)?,
        payload: r.get(7)?,
        quote_of: r.get(8)?,
        sent_at_ms: r.get::<_, i64>(9)? as u64,
        received_at_ms: r.get::<_, i64>(10)? as u64,
        source: r.get(11)?,
    })
}

/// 转义 LIKE 通配符，避免用户输入 `%`/`_` 被当模式。
fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '\\' | '%' | '_' => {
                out.push('\\');
                out.push(ch);
            }
            other => out.push(other),
        }
    }
    out
}

/// 生成命中片段：关键词前后各留约 40 字符，命中处加 `…` 边界。
fn make_snippet(text: &str, query_lower: &str) -> String {
    let lower = text.to_lowercase();
    let Some(pos) = lower.find(query_lower) else {
        let chars: Vec<char> = text.chars().take(SNIPPET_CHARS).collect();
        return chars.into_iter().collect();
    };
    let start = pos.saturating_sub(40);
    let end = (pos + query_lower.len() + 40).min(text.len());
    // 按字符边界切片，避免 panic。
    let start = text
        .char_indices()
        .map(|(i, _)| i)
        .find(|&i| i >= start)
        .unwrap_or(0);
    let end = text
        .char_indices()
        .map(|(i, _)| i)
        .find(|&i| i >= end)
        .unwrap_or(text.len());
    let mut snippet = String::new();
    if start > 0 {
        snippet.push('…');
    }
    snippet.push_str(&text[start..end]);
    if end < text.len() {
        snippet.push('…');
    }
    snippet
}
