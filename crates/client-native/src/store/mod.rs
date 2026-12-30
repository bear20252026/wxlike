//! SQLite 实现：[`LocalStore`] 的原生侧唯一实现。
//!
//! 四条语义在这里落成具体的 SQL（对应端口文档里的四条不变量）：
//!
//! 1. **入队原子**：`INSERT … ON CONFLICT(key) DO UPDATE`，一条语句完成
//!    "新建或覆盖"，中途断电不会留下半条记录。
//! 2. **事件幂等**：`INSERT OR IGNORE` + `changes()` 判断是不是新的。
//! 3. **游标只前进**：写入前比对已存的 seq，回退直接报 `Corrupt`。
//! 4. **`synchronous = FULL`**：这是"杀进程不丢消息"的物理前提。
//!    WAL + `NORMAL` 更快，但掉电时会丢最后几个事务——那正好是用户刚点
//!    发送的那条消息。宁可慢一点。
//!
//! 为什么用 `spawn_blocking`：rusqlite 是同步的，直接在 async 上下文里调用
//! 会阻塞 executor 线程，表现是"发消息时整个界面卡一下"。所有数据库操作
//! 都搬到阻塞线程池，核心只等 future。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::Value;
use wxlike_client_core::ports::{
    check_cursor_advance, cursor_should_advance, decode_event_cursor, event_cursor_floor,
    event_cursor_for, LocalStore, OutboxRecord, StoreError,
};
use wxlike_types::{ActionId, ConvId, Cursor, CursorKind, EventEnvelope, IdempotencyKey};

mod migrate;
mod schema;

/// 一条本地消息镜像行（与桌面历史/会话列表组装的形状一致）。
#[derive(Debug, Clone)]
pub struct LocalMessageRow {
    /// 会话内单调序号。
    pub seq: i64,
    /// 会话 id。
    pub conv_id: String,
    /// 发送者 id。
    pub sender: String,
    /// 消息类型（text/voice/file/sticker/...）。
    pub kind: String,
    /// 文本正文。
    pub text: Option<String>,
    /// 媒体 id。
    pub media_id: Option<String>,
    /// 富消息原始载荷。
    pub payload: Option<Value>,
    /// 客户端消息 id。
    pub msg_id: Option<String>,
    /// 引用消息 id。
    pub quote_of: Option<String>,
    /// 发送时间（毫秒）。
    pub sent_at_ms: i64,
}

impl LocalMessageRow {
    /// 渲染成前端合并用的 JSON 事件载荷。
    pub fn to_json(&self) -> Value {
        let mut v = serde_json::json!({
            "conv_id": self.conv_id,
            "seq": self.seq,
            "sender": self.sender,
            "kind": self.kind,
            "sent_at_ms": self.sent_at_ms,
        });
        if let Some(t) = &self.text {
            v["text"] = t.as_str().into();
        }
        if let Some(m) = &self.media_id {
            v["media_id"] = m.as_str().into();
        }
        if let Some(p) = &self.payload {
            v["payload"] = p.clone();
        }
        if let Some(id) = &self.msg_id {
            v["msg_id"] = id.as_str().into();
        }
        if let Some(q) = &self.quote_of {
            v["quote_of"] = q.as_str().into();
        }
        v
    }
}

fn row_to_local_message(row: &Row<'_>) -> rusqlite::Result<LocalMessageRow> {
    let payload_text: Option<String> = row.get(6)?;
    Ok(LocalMessageRow {
        seq: row.get(0)?,
        conv_id: row.get(1)?,
        sender: row.get(2)?,
        kind: row.get(3)?,
        text: row.get(4)?,
        media_id: row.get(5)?,
        payload: payload_text.and_then(|t| serde_json::from_str(&t).ok()),
        msg_id: row.get(7)?,
        quote_of: row.get(8)?,
        sent_at_ms: row.get(9)?,
    })
}

/// SQLite 本地库（统一版本化 schema 的唯一原生所有者）。
///
/// 表结构与 `PRAGMA user_version` 迁移见 `migrate` 与 `schema` 模块；
/// UI/FFI 适配层可通过 [`SqliteStore::lock_connection`] 取得同步连接执行 DML，
/// 但不得另建第二套 schema 或迁移。
pub struct SqliteStore {
    conn: Arc<Mutex<Connection>>,
    /// 库文件路径（备份/导入整文件快照用）；内存库为 `None`。
    path: Option<PathBuf>,
}

impl SqliteStore {
    /// 打开（或创建）一个库文件，并执行统一 schema 引导与版本迁移。
    ///
    /// # Errors
    /// 打不开、迁移失败、目录不存在或库版本高于本程序支持版本。
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StoreError> {
        let path = path.as_ref();
        let mut conn = Connection::open(path).map_err(map_sqlite)?;
        migrate::initialize(&mut conn, Some(path))?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path: Some(path.to_path_buf()),
        })
    }

    /// 内存库（测试用；进程退出即消失）。
    ///
    /// # Errors
    /// 建表或迁移失败。
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let mut conn = Connection::open_in_memory().map_err(map_sqlite)?;
        migrate::initialize(&mut conn, None)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            path: None,
        })
    }

    /// 库文件路径（备份/整文件快照用）；内存库返回 `None`。
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// 取得同步连接锁，供 UI/FFI 薄适配层在**同一连接、同一 schema** 上执行 DML。
    ///
    /// 调用方不得借此执行建表/迁移 DDL——schema 所有者是本 crate 的
    /// `migrate` 模块；锁中毒时按既有约定取回内部连接，不 panic。
    pub fn lock_connection(&self) -> MutexGuard<'_, Connection> {
        self.conn
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// 共享核心 outbox 里仍待发的记录数（备份/导入前的角标与闸门用）。
    pub fn outbox_pending_count(&self) -> Result<usize, StoreError> {
        let conn = self.lock_connection();
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM outbox_records", [], |r| r.get(0))
            .map_err(map_sqlite)?;
        Ok(n as usize)
    }

    // ---- 桌面历史 / 本地回显 / 秘密聊天 TTL / core kv（旧桌面 LocalStore 的 DML） ----

    /// 追加一条本地消息镜像。`typing`/`receipt` 瞬时信号不落库；空会话忽略。
    pub fn local_messages_append(&self, payload: &Value) -> Result<(), StoreError> {
        let kind = payload["kind"].as_str().unwrap_or_default().to_string();
        if kind == "typing" || kind == "receipt" {
            return Ok(());
        }
        let conv_id = payload["conv_id"].as_str().unwrap_or_default().to_string();
        if conv_id.is_empty() {
            return Ok(());
        }
        let seq = payload["seq"].as_i64().unwrap_or(0);
        let msg_id = payload["msg_id"].as_str().unwrap_or_default().to_string();
        let sender = payload["sender"].as_str().unwrap_or_default().to_string();
        let text = payload["text"].as_str().map(str::to_string);
        let media_id = payload["media_id"].as_str().map(str::to_string);
        let quote_of = payload["quote_of"].as_str().map(str::to_string);
        let payload_json = payload.get("payload").map(|p| p.to_string());
        let sent_at_ms = payload["sent_at_ms"].as_i64().unwrap_or(0);
        let conn = self.lock_connection();
        // 去重权威是部分唯一索引 idx_local_messages_conv_msg_uniq
        // (conv_id, msg_id) WHERE msg_id <> ''；直接 ON CONFLICT DO NOTHING，
        // 保留先到的那一行（本地回显），空 msg_id 行被部分索引豁免。
        conn.execute(
            "INSERT INTO local_messages
             (conv_id, seq, msg_id, sender, kind, text, media_id, payload, quote_of, sent_at_ms)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT DO NOTHING",
            params![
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
        )
        .map_err(map_sqlite)?;
        Ok(())
    }

    /// 每个会话本地已见的最大 seq（只返回 seq > 0 的会话）。
    pub fn conversation_cursors(&self) -> Result<Vec<(String, u64)>, StoreError> {
        let conn = self.lock_connection();
        let mut stmt = conn
            .prepare("SELECT conv_id, MAX(seq) FROM local_messages WHERE seq > 0 GROUP BY conv_id")
            .map_err(map_sqlite)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(map_sqlite)?;
        let mut out = Vec::new();
        for row in rows {
            let (conv, seq) = row.map_err(map_sqlite)?;
            if seq > 0 {
                out.push((conv, seq as u64));
            }
        }
        Ok(out)
    }

    /// 有本地消息的会话清单：`(conv_id, MAX(seq), MAX(sent_at_ms))`。
    pub fn local_messages_conversations(&self) -> Result<Vec<(String, i64, i64)>, StoreError> {
        let conn = self.lock_connection();
        let mut stmt = conn
            .prepare(
                "SELECT conv_id, MAX(seq), MAX(sent_at_ms)
                 FROM local_messages GROUP BY conv_id",
            )
            .map_err(map_sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(map_sqlite)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(map_sqlite)?);
        }
        Ok(out)
    }

    /// Newest-first page（`before_seq = 0` = 最新），返回升序，供调用方直接前插。
    pub fn local_messages_page(
        &self,
        conv_id: &str,
        before_seq: i64,
        limit: usize,
    ) -> Result<Vec<LocalMessageRow>, StoreError> {
        let limit = limit.clamp(1, 500) as i64;
        let conn = self.lock_connection();
        let mut stmt = conn
            .prepare(
                "SELECT seq, conv_id, sender, kind, text, media_id, payload, msg_id, quote_of, sent_at_ms
                 FROM local_messages
                 WHERE conv_id = ?1 AND (?2 = 0 OR seq < ?2)
                 ORDER BY seq DESC LIMIT ?3",
            )
            .map_err(map_sqlite)?;
        let mut rows = stmt
            .query_map(params![conv_id, before_seq, limit], row_to_local_message)
            .map_err(map_sqlite)?;
        let mut out: Vec<LocalMessageRow> = rows
            .by_ref()
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(map_sqlite)?;
        out.reverse();
        Ok(out)
    }

    /// 记住会话的消失消息设置；服务端仍是唯一真相，这里只负责重启后清理。
    pub fn set_secret_ttl(
        &self,
        conv_id: &str,
        enabled: bool,
        ttl_ms: u64,
    ) -> Result<(), StoreError> {
        let ttl_i64 = i64::try_from(ttl_ms).unwrap_or(i64::MAX);
        self.lock_connection()
            .execute(
                "INSERT INTO secret_ttls(conv_id, enabled, ttl_ms) VALUES(?1, ?2, ?3)
                 ON CONFLICT(conv_id) DO UPDATE SET
                   enabled = excluded.enabled,
                   ttl_ms  = excluded.ttl_ms",
                params![conv_id, enabled as i64, ttl_i64],
            )
            .map_err(map_sqlite)?;
        Ok(())
    }

    /// 读回生效的秘密会话 TTL（`enabled != 0`）。
    pub fn load_secret_ttls(&self) -> Result<HashMap<String, u64>, StoreError> {
        let conn = self.lock_connection();
        let mut stmt = conn
            .prepare("SELECT conv_id, ttl_ms FROM secret_ttls WHERE enabled != 0")
            .map_err(map_sqlite)?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(map_sqlite)?;
        let mut out = HashMap::new();
        for row in rows {
            let (conv, ttl) = row.map_err(map_sqlite)?;
            out.insert(conv, ttl.max(0) as u64);
        }
        Ok(out)
    }

    /// 读回全部秘密会话设置（含 `enabled=0`），用于重启恢复开关与 TTL 缓存。
    pub fn load_secret_settings(&self) -> Result<HashMap<String, (bool, u64)>, StoreError> {
        let conn = self.lock_connection();
        let mut stmt = conn
            .prepare("SELECT conv_id, enabled, ttl_ms FROM secret_ttls")
            .map_err(map_sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)? != 0,
                    r.get::<_, i64>(2)?,
                ))
            })
            .map_err(map_sqlite)?;
        let mut out = HashMap::new();
        for row in rows {
            let (conv, enabled, ttl) = row.map_err(map_sqlite)?;
            out.insert(conv, (enabled, ttl.max(0) as u64));
        }
        Ok(out)
    }

    /// 删除所有 `sent_at + ttl <= now` 的本地行；超大 TTL 视为"远未来"跳过（fail-closed）。
    pub fn purge_expired(&self, ttls: &[(String, u64)], now_ms: u64) -> Result<usize, StoreError> {
        let mut conn = self.lock_connection();
        let tx = conn.transaction().map_err(map_sqlite)?;
        let mut removed = 0usize;
        for (conv, ttl) in ttls.iter().filter(|(_, ttl)| *ttl > 0) {
            if *ttl > i64::MAX as u64 {
                continue;
            }
            let cutoff_ms = match i64::try_from(now_ms.saturating_sub(*ttl)) {
                Ok(v) => v,
                Err(_) => continue,
            };
            removed += tx
                .execute(
                    "DELETE FROM local_messages
                     WHERE conv_id = ?1 AND sent_at_ms > 0 AND sent_at_ms <= ?2",
                    params![conv, cutoff_ms],
                )
                .map_err(map_sqlite)?;
        }
        tx.commit().map_err(map_sqlite)?;
        Ok(removed)
    }

    /// 读 core kv（敏感键删除后应配合 WAL 截断）。
    pub fn kv_get(&self, key: &str) -> Option<String> {
        self.lock_connection()
            .query_row(
                "SELECT value FROM core_kv WHERE key = ?1",
                params![key],
                |r| r.get::<_, String>(0),
            )
            .ok()
    }

    /// 写 core kv（upsert）。
    pub fn kv_put(&self, key: &str, value: &str) -> Result<(), StoreError> {
        self.lock_connection()
            .execute(
                "INSERT INTO core_kv(key, value) VALUES(?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map_err(map_sqlite)?;
        Ok(())
    }

    /// 删 core kv 敏感行，并 checkpoint(TRUNCATE)+VACUUM 抹掉空闲页明文。
    pub fn kv_delete(&self, key: &str) -> Result<(), StoreError> {
        let conn = self.lock_connection();
        conn.execute("DELETE FROM core_kv WHERE key = ?1", params![key])
            .map_err(map_sqlite)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(map_sqlite)?;
        conn.execute_batch("VACUUM;").map_err(map_sqlite)?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .map_err(map_sqlite)?;
        Ok(())
    }

    // ---- core 桥事件流 journal / 游标水位（core_event_journal / core_cursor_watermark） ----

    /// 追加一条已 emit 的信封，并把该 (scope,stream) 水位单调抬到 seq。重复 seq 忽略。
    pub fn core_event_append(
        &self,
        scope: &str,
        stream_id: &str,
        seq: u64,
        event_id: &str,
        envelope_json: &str,
        now_ms: i64,
        epoch: &str,
    ) -> Result<(), StoreError> {
        let conn = self.lock_connection();
        conn.execute(
            "INSERT OR IGNORE INTO core_event_journal \
             (scope, stream_id, seq, event_id, envelope, created_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                scope,
                stream_id,
                seq as i64,
                event_id,
                envelope_json,
                now_ms
            ],
        )
        .map_err(map_sqlite)?;
        conn.execute(
            "INSERT INTO core_cursor_watermark (scope, stream_id, epoch, seq, updated_at_ms) \
             VALUES (?1, ?2, ?3, ?4, ?5) \
             ON CONFLICT(scope, stream_id) DO UPDATE SET \
               seq = MAX(core_cursor_watermark.seq, excluded.seq), \
               epoch = excluded.epoch, updated_at_ms = excluded.updated_at_ms",
            params![scope, stream_id, epoch, seq as i64, now_ms],
        )
        .map_err(map_sqlite)?;
        Ok(())
    }

    /// 取 seq > after_seq 的信封（按 seq 升序），返回 `(seq, envelope_json)`。
    pub fn core_events_since(
        &self,
        scope: &str,
        stream_id: &str,
        after_seq: u64,
        limit: usize,
    ) -> Result<Vec<(u64, String)>, StoreError> {
        let conn = self.lock_connection();
        let mut stmt = conn
            .prepare(
                "SELECT seq, envelope FROM core_event_journal \
                 WHERE scope = ?1 AND stream_id = ?2 AND seq > ?3 \
                 ORDER BY seq ASC LIMIT ?4",
            )
            .map_err(map_sqlite)?;
        let rows = stmt
            .query_map(
                params![scope, stream_id, after_seq as i64, limit as i64],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, String>(1)?)),
            )
            .map_err(map_sqlite)?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(map_sqlite)?);
        }
        Ok(out)
    }

    /// 读某 (scope,stream) 的持久水位 `(epoch, seq)`；无行返回 None。
    pub fn core_watermark_get(
        &self,
        scope: &str,
        stream_id: &str,
    ) -> Result<Option<(String, u64)>, StoreError> {
        let conn = self.lock_connection();
        let mut stmt = conn
            .prepare(
                "SELECT epoch, seq FROM core_cursor_watermark WHERE scope = ?1 AND stream_id = ?2",
            )
            .map_err(map_sqlite)?;
        let mut rows = stmt
            .query_map(params![scope, stream_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? as u64))
            })
            .map_err(map_sqlite)?;
        Ok(rows.next().transpose().map_err(map_sqlite)?)
    }

    /// 全部 scope 里的最高水位 seq。
    pub fn core_watermark_max_seq(&self) -> Result<u64, StoreError> {
        let max: Option<i64> = self
            .lock_connection()
            .query_row("SELECT MAX(seq) FROM core_cursor_watermark", [], |r| {
                r.get(0)
            })
            .map_err(map_sqlite)?;
        Ok(max.unwrap_or(0) as u64)
    }

    /// 某 (scope,stream) 现存最旧事件 seq；无事件返回 None。
    pub fn core_journal_oldest_seq(
        &self,
        scope: &str,
        stream_id: &str,
    ) -> Result<Option<u64>, StoreError> {
        let min: Option<i64> = self
            .lock_connection()
            .query_row(
                "SELECT MIN(seq) FROM core_event_journal WHERE scope = ?1 AND stream_id = ?2",
                params![scope, stream_id],
                |r| r.get(0),
            )
            .map_err(map_sqlite)?;
        Ok(min.map(|v| v as u64))
    }

    /// 保留策略清理：先按时间窗口删旧行，再按条数上限删最旧行；水位保留。返回删除条数。
    pub fn core_purge_retention(
        &self,
        scope: &str,
        stream_id: &str,
        keep_count: usize,
        max_age_ms: i64,
        now_ms: i64,
    ) -> Result<usize, StoreError> {
        let conn = self.lock_connection();
        let by_age = conn
            .execute(
                "DELETE FROM core_event_journal \
                 WHERE scope = ?1 AND stream_id = ?2 AND created_at_ms < ?3",
                params![scope, stream_id, now_ms - max_age_ms],
            )
            .map_err(map_sqlite)?;
        let by_count = conn
            .execute(
                "DELETE FROM core_event_journal \
                 WHERE scope = ?1 AND stream_id = ?2 AND seq NOT IN (\
                   SELECT seq FROM core_event_journal \
                   WHERE scope = ?1 AND stream_id = ?2 ORDER BY seq DESC LIMIT ?3)",
                params![scope, stream_id, keep_count as i64],
            )
            .map_err(map_sqlite)?;
        Ok(by_age + by_count)
    }

    /// 清掉该 scope 的事件与水位。返回 `(水位条数, 事件行数)`。
    pub fn core_scope_clear(&self, scope: &str) -> Result<(usize, usize), StoreError> {
        let conn = self.lock_connection();
        let events = conn
            .execute(
                "DELETE FROM core_event_journal WHERE scope = ?1",
                params![scope],
            )
            .map_err(map_sqlite)?;
        let watermarks = conn
            .execute(
                "DELETE FROM core_cursor_watermark WHERE scope = ?1",
                params![scope],
            )
            .map_err(map_sqlite)?;
        Ok((watermarks, events))
    }

    /// 清掉全部 scope 的事件与水位。返回 `(水位条数, 事件行数, scope 数)`。
    pub fn core_all_scopes_clear(&self) -> Result<(usize, usize, usize), StoreError> {
        let conn = self.lock_connection();
        let scopes: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM ( \
                   SELECT scope FROM core_cursor_watermark \
                   UNION SELECT scope FROM core_event_journal \
                 )",
                [],
                |r| r.get(0),
            )
            .map_err(map_sqlite)?;
        let events = conn
            .execute("DELETE FROM core_event_journal", [])
            .map_err(map_sqlite)?;
        let watermarks = conn
            .execute("DELETE FROM core_cursor_watermark", [])
            .map_err(map_sqlite)?;
        Ok((watermarks, events, scopes as usize))
    }

    /// 按账号列删该账号在所有服务器上的 scope。账号列 = 首个换行之后的字符。
    pub fn core_account_scopes_clear(
        &self,
        account: &str,
    ) -> Result<(usize, usize, usize), StoreError> {
        let account_col = "substr(scope, instr(scope, char(10)) + 1)";
        let conn = self.lock_connection();
        let scopes: i64 = conn
            .query_row(
                &format!(
                    "SELECT COUNT(*) FROM ( \
                       SELECT scope FROM core_cursor_watermark WHERE {account_col} = ?1 \
                       UNION SELECT scope FROM core_event_journal WHERE {account_col} = ?1 \
                     )"
                ),
                params![account],
                |r| r.get(0),
            )
            .map_err(map_sqlite)?;
        let events = conn
            .execute(
                &format!("DELETE FROM core_event_journal WHERE {account_col} = ?1"),
                params![account],
            )
            .map_err(map_sqlite)?;
        let watermarks = conn
            .execute(
                &format!("DELETE FROM core_cursor_watermark WHERE {account_col} = ?1"),
                params![account],
            )
            .map_err(map_sqlite)?;
        Ok((watermarks, events, scopes as usize))
    }

    /// 清掉无换行+账号段的旧匿名 scope 行（幂等）。返回 `(水位条数, 事件行数)`。
    pub fn core_legacy_scope_cleanup(&self) -> Result<(usize, usize), StoreError> {
        let legacy = "instr(scope, char(10)) = 0";
        let conn = self.lock_connection();
        let events = conn
            .execute(
                &format!("DELETE FROM core_event_journal WHERE {legacy}"),
                [],
            )
            .map_err(map_sqlite)?;
        let watermarks = conn
            .execute(
                &format!("DELETE FROM core_cursor_watermark WHERE {legacy}"),
                [],
            )
            .map_err(map_sqlite)?;
        Ok((watermarks, events))
    }

    /// 把旧匿名 scope 的 journal 与水位合并进登录 scope（幂等）。
    /// 入参为已解析好的 scope key；返回 `(移动的 journal 行数, 移动的水位行数)`。
    pub fn core_migrate_anonymous_scope(
        &self,
        old_scope: &str,
        new_scope: &str,
    ) -> Result<(usize, usize), StoreError> {
        let mut conn = self.lock_connection();
        let tx = conn.transaction().map_err(map_sqlite)?;
        tx.execute(
            "INSERT OR IGNORE INTO core_event_journal \
             (scope, stream_id, seq, event_id, envelope, created_at_ms) \
             SELECT ?1, stream_id, seq, event_id, envelope, created_at_ms \
             FROM core_event_journal WHERE scope = ?2",
            params![new_scope, old_scope],
        )
        .map_err(map_sqlite)?;
        let moved_events = tx
            .execute(
                "DELETE FROM core_event_journal WHERE scope = ?1",
                params![old_scope],
            )
            .map_err(map_sqlite)?;

        let mut stmt = tx
            .prepare(
                "SELECT stream_id, epoch, seq, updated_at_ms \
                 FROM core_cursor_watermark WHERE scope = ?1",
            )
            .map_err(map_sqlite)?;
        let old_rows: Vec<(String, String, i64, i64)> = stmt
            .query_map(params![old_scope], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .map_err(map_sqlite)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(map_sqlite)?;
        drop(stmt);

        for (stream_id, old_epoch, old_seq, old_updated) in old_rows {
            let existing: Option<(String, i64, i64)> = tx
                .query_row(
                    "SELECT epoch, seq, updated_at_ms FROM core_cursor_watermark \
                     WHERE scope = ?1 AND stream_id = ?2",
                    params![new_scope, stream_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .ok();
            match existing {
                None => {
                    tx.execute(
                        "INSERT INTO core_cursor_watermark \
                         (scope, stream_id, epoch, seq, updated_at_ms) \
                         VALUES (?1, ?2, ?3, ?4, ?5)",
                        params![new_scope, stream_id, old_epoch, old_seq, old_updated],
                    )
                    .map_err(map_sqlite)?;
                }
                Some((_e, new_seq, _u)) if old_seq > new_seq => {
                    tx.execute(
                        "UPDATE core_cursor_watermark SET epoch = ?3, seq = ?4, updated_at_ms = ?5 \
                         WHERE scope = ?1 AND stream_id = ?2",
                        params![new_scope, stream_id, old_epoch, old_seq, old_updated],
                    )
                    .map_err(map_sqlite)?;
                }
                Some(_) => {}
            }
        }
        let moved_watermarks = tx
            .execute(
                "DELETE FROM core_cursor_watermark WHERE scope = ?1",
                params![old_scope],
            )
            .map_err(map_sqlite)?;
        tx.commit().map_err(map_sqlite)?;
        Ok((moved_events, moved_watermarks))
    }

    /// 把一次数据库操作搬到阻塞线程池。
    async fn run<T, F>(&self, work: F) -> Result<T, StoreError>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, StoreError> + Send + 'static,
    {
        let conn = self.conn.clone();
        let joined = tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            work(&mut guard)
        })
        .await;
        joined.map_err(|err| StoreError::Unavailable(format!("存储线程异常：{err}")))?
    }
}

/// 事件游标只按会话分键；全局事件用独立键，不和旧版单一 `cursor` 混用。
fn cursor_key(conv: Option<&ConvId>) -> String {
    match conv {
        Some(conv) => format!("cursor:conv:{}", conv.as_str()),
        None => "cursor:global".to_string(),
    }
}

/// SQLite 错误 → 端口错误。
fn map_sqlite(err: rusqlite::Error) -> StoreError {
    match err.sqlite_error_code() {
        Some(rusqlite::ErrorCode::DatabaseBusy) | Some(rusqlite::ErrorCode::DatabaseLocked) => {
            StoreError::Busy
        }
        Some(rusqlite::ErrorCode::DiskFull) => StoreError::QuotaExceeded,
        _ => StoreError::Unavailable(err.to_string()),
    }
}

fn parse_key(raw: &str) -> Result<IdempotencyKey, StoreError> {
    IdempotencyKey::parse(raw).map_err(|err| StoreError::Corrupt(err.to_string()))
}

fn parse_action(raw: &str) -> Result<ActionId, StoreError> {
    ActionId::parse(raw).map_err(|err| StoreError::Corrupt(err.to_string()))
}

type RawRecord = (String, String, String, i64, i64, i64, Option<String>);

fn row_to_record(row: &rusqlite::Row<'_>) -> rusqlite::Result<RawRecord> {
    Ok((
        row.get(0)?,
        row.get(1)?,
        row.get(2)?,
        row.get(3)?,
        row.get(4)?,
        row.get(5)?,
        row.get(6)?,
    ))
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl LocalStore for SqliteStore {
    async fn put_outbox(&self, record: &OutboxRecord) -> Result<(), StoreError> {
        let key = record.idempotency_key.as_str().to_string();
        let action = record.action_id.as_str().to_string();
        let params_text = record.params.to_string();
        let attempts = i64::from(record.attempts);
        let next_at = record.next_attempt_at_ms;
        let created = record.created_at_ms;
        let last_error = record.last_error.clone();
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO outbox_records (key, action, params, attempts, next_attempt_at, created_at, last_error)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(key) DO UPDATE SET
                     action = excluded.action,
                     params = excluded.params,
                     attempts = excluded.attempts,
                     next_attempt_at = excluded.next_attempt_at,
                     last_error = excluded.last_error",
                params![key, action, params_text, attempts, next_at, created, last_error],
            )
            .map_err(map_sqlite)?;
            Ok(())
        })
        .await
    }

    async fn due_outbox(&self, now_ms: i64, limit: u32) -> Result<Vec<OutboxRecord>, StoreError> {
        let limit = i64::from(limit);
        self.run(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT key, action, params, attempts, next_attempt_at, created_at, last_error
                     FROM outbox_records WHERE next_attempt_at <= ?1
                     ORDER BY created_at ASC LIMIT ?2",
                )
                .map_err(map_sqlite)?;
            let rows = stmt
                .query_map(params![now_ms, limit], row_to_record)
                .map_err(map_sqlite)?;
            let mut out = Vec::new();
            for row in rows {
                let (key, action, body, attempts, next_at, created, last_error) =
                    row.map_err(map_sqlite)?;
                out.push(OutboxRecord {
                    idempotency_key: parse_key(&key)?,
                    action_id: parse_action(&action)?,
                    params: serde_json::from_str(&body)
                        .map_err(|err| StoreError::Corrupt(err.to_string()))?,
                    attempts: u32::try_from(attempts).unwrap_or(0),
                    next_attempt_at_ms: next_at,
                    created_at_ms: created,
                    last_error,
                });
            }
            Ok(out)
        })
        .await
    }

    async fn mark_outbox_done(&self, key: &IdempotencyKey) -> Result<(), StoreError> {
        let key = key.as_str().to_string();
        self.run(move |conn| {
            conn.execute("DELETE FROM outbox_records WHERE key = ?1", params![key])
                .map_err(map_sqlite)?;
            Ok(())
        })
        .await
    }

    async fn defer_outbox(
        &self,
        key: &IdempotencyKey,
        next_attempt_at_ms: i64,
        error: &str,
    ) -> Result<(), StoreError> {
        let key = key.as_str().to_string();
        let message = error.to_string();
        self.run(move |conn| {
            conn.execute(
                "UPDATE outbox_records SET attempts = attempts + 1, next_attempt_at = ?2, last_error = ?3
                 WHERE key = ?1",
                params![key, next_attempt_at_ms, message],
            )
            .map_err(map_sqlite)?;
            Ok(())
        })
        .await
    }

    async fn append_event(&self, event: &EventEnvelope) -> Result<bool, StoreError> {
        let id = event.event_id.as_str().to_string();
        let seq = i64::try_from(event.seq.get()).unwrap_or(i64::MAX);
        let conv = event.conv.as_ref().map(|conv| conv.as_str().to_string());
        let body =
            serde_json::to_string(event).map_err(|err| StoreError::Corrupt(err.to_string()))?;
        let emitted = i64::try_from(event.emitted_at_ms).unwrap_or(i64::MAX);
        self.run(move |conn| {
            conn.execute(
                "INSERT OR IGNORE INTO events (event_id, seq, conv, body, emitted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, seq, conv, body, emitted],
            )
            .map_err(map_sqlite)?;
            Ok(conn.changes() > 0)
        })
        .await
    }

    async fn append_event_with_cursor(&self, event: &EventEnvelope) -> Result<bool, StoreError> {
        // 先把借用的事件数据拷成 owned，闭包才能 'static 进 spawn_blocking。
        let id = event.event_id.as_str().to_string();
        let seq = i64::try_from(event.seq.get()).unwrap_or(i64::MAX);
        let conv = event.conv.as_ref().map(|conv| conv.as_str().to_string());
        let body =
            serde_json::to_string(event).map_err(|err| StoreError::Corrupt(err.to_string()))?;
        let emitted = i64::try_from(event.emitted_at_ms).unwrap_or(i64::MAX);
        let target = event_cursor_for(event);
        let ckey = cursor_key(event.conv.as_ref());
        let cursor_text = target.as_str().to_string();
        self.run(move |conn| {
            // 事件插入 + 游标推进在同一个事务：任一步失败整体回滚，
            // 不会留下"事件已落盘、游标没推进"的半提交状态。
            let tx = conn.transaction().map_err(map_sqlite)?;
            tx.execute(
                "INSERT OR IGNORE INTO events (event_id, seq, conv, body, emitted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![id, seq, conv, body, emitted],
            )
            .map_err(map_sqlite)?;
            let fresh = tx.changes() > 0;
            // 游标单调推进：读当前值，仅在严格领先时写；重复事件但游标落后
            // （旧实现崩溃在 append/put_cursor 两步之间）仍在此补推进；
            // 回退/乱序静默跳过，不报错、不倒退。
            let existing: Option<String> = tx
                .query_row(
                    "SELECT value FROM meta WHERE key = ?1",
                    params![ckey],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_sqlite)?;
            if cursor_should_advance(existing.as_deref(), &target)? {
                tx.execute(
                    "INSERT INTO meta (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![ckey, cursor_text],
                )
                .map_err(map_sqlite)?;
            }
            tx.commit().map_err(map_sqlite)?;
            Ok(fresh)
        })
        .await
    }

    async fn events_after(
        &self,
        conv: Option<&ConvId>,
        cursor: Option<&Cursor>,
        limit: u32,
    ) -> Result<Vec<EventEnvelope>, StoreError> {
        let after = i64::try_from(event_cursor_floor(cursor, conv)?).unwrap_or(i64::MAX);
        let conv = conv.map(|conv| conv.as_str().to_string());
        let limit = i64::from(limit);
        self.run(move |conn| {
            let mut stmt = conn
                .prepare(
                    "SELECT body FROM events
                     WHERE conv IS ?1 AND seq > ?2
                     ORDER BY seq ASC LIMIT ?3",
                )
                .map_err(map_sqlite)?;
            let rows = stmt
                .query_map(params![conv, after, limit], |row| row.get::<_, String>(0))
                .map_err(map_sqlite)?;
            let mut out = Vec::new();
            for row in rows {
                let body = row.map_err(map_sqlite)?;
                let event: EventEnvelope = serde_json::from_str(&body)
                    .map_err(|err| StoreError::Corrupt(err.to_string()))?;
                out.push(event);
            }
            Ok(out)
        })
        .await
    }

    async fn put_cursor(&self, cursor: &Cursor) -> Result<(), StoreError> {
        let incoming = decode_event_cursor(cursor)?;
        let key = cursor_key(incoming.conv.as_ref());
        let text = cursor.as_str().to_string();
        let incoming = cursor.clone();
        self.run(move |conn| {
            let existing: Option<String> = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_sqlite)?;
            check_cursor_advance(existing.as_deref(), &incoming)?;
            conn.execute(
                "INSERT INTO meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, text],
            )
            .map_err(map_sqlite)?;
            Ok(())
        })
        .await
    }

    async fn cursor(&self, conv: Option<&ConvId>) -> Result<Option<Cursor>, StoreError> {
        let key = cursor_key(conv);
        let conv = conv.map(|conv| conv.as_str().to_string());
        self.run(move |conn| {
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value FROM meta WHERE key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_sqlite)?;
            let Some(text) = raw else {
                return Ok(None);
            };
            let cursor =
                Cursor::parse_text(&text).map_err(|err| StoreError::Corrupt(err.to_string()))?;
            let value = cursor
                .decode()
                .map_err(|err| StoreError::Corrupt(err.to_string()))?;
            if value.kind != CursorKind::Event
                || value.conv.as_ref().map(|conv| conv.as_str()) != conv.as_deref()
            {
                return Err(StoreError::Corrupt(
                    "本地事件游标缺少会话身份或作用域不一致".to_string(),
                ));
            }
            Ok(Some(cursor))
        })
        .await
    }

    async fn put_cache(&self, key: &str, value: &[u8], sensitive: bool) -> Result<(), StoreError> {
        let key = key.to_string();
        let bytes = value.to_vec();
        self.run(move |conn| {
            conn.execute(
                "INSERT INTO cache (key, value, sensitive) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, sensitive = excluded.sensitive",
                params![key, bytes, i64::from(sensitive)],
            )
            .map_err(map_sqlite)?;
            Ok(())
        })
        .await
    }

    async fn get_cache(&self, key: &str) -> Result<Option<Vec<u8>>, StoreError> {
        let key = key.to_string();
        self.run(move |conn| {
            let row: Option<Vec<u8>> = conn
                .query_row(
                    "SELECT value FROM cache WHERE key = ?1",
                    params![key],
                    |row| row.get(0),
                )
                .optional()
                .map_err(map_sqlite)?;
            Ok(row)
        })
        .await
    }

    async fn purge(&self) -> Result<(), StoreError> {
        self.run(|conn| {
            // 全仓库唯一一处仍然手写的 `.transaction()`，理由是类型而不是疏忽：
            // `StoreError` 定义在 `wxlike-client-core`——平台中立的端口层，刻意不
            // 认识任何具体驱动（没有 rusqlite 依赖）。`with_tx` 要求
            // `E: From<rusqlite::Error>`，而 `client-native` 既不能为 `StoreError`
            // 实现它（orphan rule：trait 与类型都来自别的 crate），也不该把驱动
            // 类型塞进端口层。所以这里保留 `map_sqlite` 的显式映射，并把这条例外
            // 写在这里，免得下一个人以为漏改了。
            let tx = conn.transaction().map_err(map_sqlite)?;
            tx.execute("DELETE FROM outbox_records", [])
                .map_err(map_sqlite)?;
            tx.execute("DELETE FROM events", []).map_err(map_sqlite)?;
            tx.execute("DELETE FROM cache", []).map_err(map_sqlite)?;
            tx.execute("DELETE FROM meta", []).map_err(map_sqlite)?;
            tx.commit().map_err(map_sqlite)?;
            Ok(())
        })
        .await
    }
}
