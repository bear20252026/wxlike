//! 本地持久化：P2 消息镜像库（LocalStore）与秘密聊天快照（SecretStore）。
//!
//! G00-02 纯移动拆分：内容自 lib.rs 原样搬出，签名零改动；
//! 可见性经 lib.rs 的 pub(crate) 再导出 + `use super::*` 保持。

use super::*;

/// 版本化迁移（user_version 1→2：历史重复行去重 + 部分唯一索引 + 迁移前备份）。
mod store_migrate;
// 备份校验/导入（core_bridge/storage.inc）经 `crate::store::check_backup_schema_version`
// 使用迁移版本区间判定；SCHEMA_VERSION/MIN_IMPORT_SCHEMA_VERSION 由 store_migrate 内部使用。
pub(crate) use store_migrate::check_backup_schema_version;

/// P2 local message library: the client's own SQLite mirror of the
/// conversations it has seen. "打开即渲染" — the chat list paints from here
/// before the network answers; the server history only contributes *older*
/// rows (and authoritative recall state).
///
/// Rows are the same JSON event payloads the webview renders, so the
/// frontend merges hub-live, local, and server pages with one function.
///
/// 备份版本语义（见 `core_bridge/storage.inc`）：
/// - 加密信封格式由 `BACKUP_FORMAT`/`BACKUP_VERSION` 标识（外层 JSON + ChaCha20-Poly1305）；
/// - 信封里的 `schema_version` 记录**导出时源库的 `PRAGMA user_version`**（DB 结构版本，
///   当前为 [`store_migrate::SCHEMA_VERSION`]），不是独立的备份文件格式号；
/// - 导入/校验接受 `[store_migrate::MIN_IMPORT_SCHEMA_VERSION, store_migrate::SCHEMA_VERSION]`：
///   v1 旧备份导入后由 `LocalStore::open` 自动迁移到 v2；高于 `store_migrate::SCHEMA_VERSION`
///   的未来备份明确拒绝。

pub struct LocalStore {
    conn: Mutex<rusqlite::Connection>,
    /// 库文件路径（备份/导入要整文件换）。
    path: std::path::PathBuf,
}

pub struct LocalRow {
    pub seq: i64,
    pub conv_id: String,
    pub sender: String,
    pub kind: String,
    pub text: Option<String>,
    pub media_id: Option<String>,
    pub payload: Option<serde_json::Value>,
    pub msg_id: Option<String>,
    pub quote_of: Option<String>,
    pub sent_at_ms: i64,
}

impl LocalRow {
    pub(crate) fn to_json(&self) -> serde_json::Value {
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

impl LocalStore {
    pub fn open(path: &std::path::Path) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut conn = rusqlite::Connection::open(path)?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            -- 本地消息库与发送队列各持一条连接指向同一文件：
            -- 没有 busy_timeout，并发写会直接吃 SQLITE_BUSY。
            PRAGMA busy_timeout = 5000;
            -- 消失消息删除后不要把正文留在空闲页里
            PRAGMA secure_delete = ON;
            CREATE TABLE IF NOT EXISTS local_messages (
                conv_id    TEXT NOT NULL,
                seq        INTEGER NOT NULL,
                msg_id     TEXT NOT NULL,
                sender     TEXT NOT NULL DEFAULT '',
                kind       TEXT NOT NULL DEFAULT 'text',
                text       TEXT,
                media_id   TEXT,
                payload    TEXT,
                quote_of   TEXT,
                sent_at_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (conv_id, seq, msg_id)
            );
            -- (conv_id, msg_id) 的去重索引由版本化迁移在 user_version 1→2 时建立：
            -- 先确定性去重历史重复行，再建部分唯一索引（WHERE msg_id <> ''）。
            -- 新建库与老库升级走同一条迁移路径，见 store_migrate.rs。
            -- 会话 TTL 与开关：重启后离线也能继续按期限清理
            CREATE TABLE IF NOT EXISTS secret_ttls (
                conv_id TEXT PRIMARY KEY,
                enabled INTEGER NOT NULL DEFAULT 0,
                ttl_ms  INTEGER NOT NULL DEFAULT 0
            );
            -- 新 UI（core 桥）的本地键值：会话凭据、偏好、草稿、
            -- 会话置顶/免打扰、联系人标签星标、群/好友名缓存。
            -- 都是"丢了可重建、坏了不该挡登录"的轻量状态。
            CREATE TABLE IF NOT EXISTS core_kv (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            -- 第四轮：core 桥事件流跨重启持久化。
            -- 事件信封按 (scope, stream_id, seq) 主键存储；scope = 当前服务器基址，
            -- 换服务器/退出/换号时按 scope 或全量清除，不同服务器的事件流不混。
            -- 老库打开时 CREATE TABLE IF NOT EXISTS 自动建表，无需手动迁移、不升 user_version。
            CREATE TABLE IF NOT EXISTS core_event_journal (
                scope         TEXT NOT NULL,
                stream_id     TEXT NOT NULL,
                seq           INTEGER NOT NULL,
                event_id      TEXT NOT NULL DEFAULT '',
                envelope      TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (scope, stream_id, seq)
            );
            CREATE INDEX IF NOT EXISTS idx_core_event_journal_time
                ON core_event_journal(scope, stream_id, created_at_ms);
            -- 每个 (scope, stream_id) 的游标水位（最新 seq）。清理旧事件行时绝不动这张表，
            -- 否则重启后水位回退、游标倒退。
            CREATE TABLE IF NOT EXISTS core_cursor_watermark (
                scope         TEXT NOT NULL,
                stream_id     TEXT NOT NULL,
                epoch         TEXT NOT NULL DEFAULT '',
                seq           INTEGER NOT NULL DEFAULT 0,
                updated_at_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (scope, stream_id)
            );
            "#,
        )?;
        // 版本化迁移：老库升级与新建库同一路径（去重 → 部分唯一索引 → user_version）。
        store_migrate::run_local_migrations(&mut conn, path)?;
        Ok(Self {
            conn: Mutex::new(conn),
            path: path.to_path_buf(),
        })
    }

    /// 库文件路径（备份/导入用）。
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }

    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, rusqlite::Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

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
        }
        let moved_watermarks = tx.execute(
            "DELETE FROM core_cursor_watermark WHERE scope = ?1",
            rusqlite::params![old_scope],
        )?;

        tx.commit()?;
        Ok((moved_events, moved_watermarks))
    }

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

    // ---- core 桥（G01-02）的本地键值与会话索引 ---------------------------------

    pub(crate) fn kv_get(&self, key: &str) -> Option<String> {
        self.lock()
            .query_row(
                "SELECT value FROM core_kv WHERE key = ?1",
                rusqlite::params![key],
                |r| r.get::<_, String>(0),
            )
            .ok()
    }

    pub(crate) fn kv_put(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.lock().execute(
            "INSERT INTO core_kv(key, value) VALUES(?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            rusqlite::params![key, value],
        )?;
        Ok(())
    }

    pub(crate) fn kv_delete(&self, key: &str) -> anyhow::Result<()> {
        self.lock()
            .execute("DELETE FROM core_kv WHERE key = ?1", rusqlite::params![key])?;
        Ok(())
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

/// 桌面端的秘密聊天状态：Olm 账户 + 落盘路径 + 设备密钥。
///
/// 单独包一层是因为 `Crypto` 的棘轮**每发/每收一条都会变**，而磁盘上的副本
/// 必须跟着变：只在退出时保存，等于"崩溃后所有会话都解不开"。所以每次
/// 变动都调 [`SecretStore::persist`]。
pub(crate) struct SecretStore {
    pub(crate) crypto: Crypto,
    key: [u8; DEVICE_KEY_BYTES],
    path: std::path::PathBuf,
}

impl SecretStore {
    const SNAPSHOT_FILE: &'static str = "secret-account.bin";
    const KEY_FILE: &'static str = "secret-device.key";

    /// 打开已有状态。`Ok(None)` = 这台设备还没有秘密聊天账户。
    ///
    /// **有快照但没有密钥文件时报错**：那是"数据在、解不开"，不是"新设备"。
    /// 悄悄新建一个身份会让对方的安全码变化而毫无提示。
    pub(crate) fn open(dir: &std::path::Path) -> Result<Option<Self>, String> {
        let path = dir.join(Self::SNAPSHOT_FILE);
        let key_path = dir.join(Self::KEY_FILE);
        if !path.exists() {
            return Ok(None);
        }
        let key = match std::fs::read(&key_path) {
            Ok(bytes) if bytes.len() == DEVICE_KEY_BYTES => {
                let mut key = [0u8; DEVICE_KEY_BYTES];
                key.copy_from_slice(&bytes);
                key
            }
            _ => {
                return Err(format!(
                    "秘密聊天密钥文件缺失或损坏（{}）：无法恢复身份，请删除 {} 后重新启用（会让对方的安全码变化）",
                    key_path.display(),
                    path.display()
                ))
            }
        };
        let blob = std::fs::read(&path).map_err(|e| format!("读秘密聊天快照失败：{e}"))?;
        let plain = wxlike_core::e2ee::open_at_rest(&key, &blob).map_err(|e| e.to_string())?;
        let crypto = Crypto::restore(&plain).map_err(|e| e.to_string())?;
        Ok(Some(Self { crypto, key, path }))
    }

    /// 新建账户（或复用已有的设备密钥）。
    pub(crate) fn create(dir: &std::path::Path) -> Result<Self, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("创建数据目录失败：{e}"))?;
        let key_path = dir.join(Self::KEY_FILE);
        let key = match std::fs::read(&key_path) {
            Ok(bytes) if bytes.len() == DEVICE_KEY_BYTES => {
                let mut key = [0u8; DEVICE_KEY_BYTES];
                key.copy_from_slice(&bytes);
                key
            }
            _ => {
                let mut key = [0u8; DEVICE_KEY_BYTES];
                rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut key);
                write_private(&key_path, &key)?;
                key
            }
        };
        Ok(Self {
            crypto: Crypto::new(wxlike_core::e2ee::Device::new()),
            key,
            path: dir.join(Self::SNAPSHOT_FILE),
        })
    }

    /// 原子写：先写 `.tmp` 再 rename，避免"写一半被杀"留下半截快照。
    pub(crate) fn persist(&self) -> Result<(), String> {
        let plain = self.crypto.snapshot().map_err(|e| e.to_string())?;
        let blob = wxlike_core::e2ee::seal_at_rest(&self.key, &plain).map_err(|e| e.to_string())?;
        write_private(&self.path, &blob)
    }
}

/// 写文件并收紧权限（Unix 0600）。Windows 上靠用户目录 ACL，这里只管 Unix。
pub(crate) fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes).map_err(|e| format!("写 {} 失败：{e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("替换 {} 失败：{e}", path.display()))?;
    Ok(())
}
