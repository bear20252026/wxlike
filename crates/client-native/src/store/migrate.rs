//! 统一版本化迁移管线（`PRAGMA user_version`）。
//!
//! 覆盖三源历史库：
//!
//! * 桌面 UI `messages.db`：user_version 1/2，v1 含重复 `(conv_id,msg_id)` 与旧
//!   非唯一索引；v1→v2 做迁移前文件备份、事务内去重、删旧索引、建部分唯一索引、
//!   推进版本；
//! * 原生 `client.db`：旧 `outbox/events/meta/cache`（user_version 0），无损补表；
//! * FFI `wxlike.db`：旧 `messages/conversations/meta`（user_version 0），无损补表。
//!
//! 所有迁移 SQL 均通过 `?` 传播错误，失败时事务回滚、不推进 `user_version`；
//! 重复打开幂等（`IF NOT EXISTS` + 版本号短路）。

use std::path::Path;

use rusqlite::{Connection, Transaction};
use wxlike_client_core::ports::StoreError;

use super::map_sqlite;
use super::schema::{
    BOOTSTRAP_SQL, CREATE_UNIQUE_LOCAL_MESSAGES_INDEX_SQL, DEDUP_LOCAL_MESSAGES_SQL,
    DROP_LEGACY_LOCAL_MESSAGES_INDEX_SQL, PRAGMA_SQL, PRE_V2_BACKUP_SUFFIX, SCHEMA_VERSION,
    UI_V2_VERSION,
};

/// 开库初始化：PRAGMA → 版本检查 → 迁移前备份 → 幂等引导 DDL → 历史列修补 →
/// 逐级版本迁移。`path` 为 `None` 时表示内存库（跳过文件备份）。
pub(crate) fn initialize(conn: &mut Connection, path: Option<&Path>) -> Result<(), StoreError> {
    conn.execute_batch(PRAGMA_SQL).map_err(map_sqlite)?;
    let current = read_user_version(conn)?;
    if current > SCHEMA_VERSION {
        return Err(StoreError::Unavailable(format!(
            "本地库结构版本 {current} 高于本程序支持的 {SCHEMA_VERSION}，请升级客户端"
        )));
    }

    // 仅在桌面 v1→v2 去重迁移前做文件备份；2→3 是无损补表，不产生数据变换。
    if current < UI_V2_VERSION {
        if let Some(path) = path {
            backup_before_upgrade(conn, path, current)?;
        }
    }

    // 旧 client.db 的 key 形状 `outbox` 先改名为 `outbox_records`（必须在
    // BOOTSTRAP 建表之前）；outbox_kernel 的 task 形状 `outbox` 原样保留。
    migrate_outbox_table(conn)?;

    conn.execute_batch(BOOTSTRAP_SQL).map_err(map_sqlite)?;
    migrate_events_conv(conn)?;
    // `events_conv_seq` 依赖 `conv` 列，必须在补列回填之后创建。
    conn.execute_batch("CREATE INDEX IF NOT EXISTS events_conv_seq ON events(conv, seq)")
        .map_err(map_sqlite)?;
    ensure_outbox_records_index(conn)?;

    if current < UI_V2_VERSION {
        migrate_ui_v1_to_v2(conn)?;
    }
    if current < SCHEMA_VERSION {
        bump_to_current(conn)?;
    }
    Ok(())
}

/// 读取 `PRAGMA user_version`（迁移版本号的唯一事实来源）。
fn read_user_version(conn: &Connection) -> Result<i64, StoreError> {
    conn.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
        .map_err(map_sqlite)
}

/// 桌面 UI v1→v2：事务内去重 + 部分唯一索引 + 版本推进。
fn migrate_ui_v1_to_v2(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction().map_err(map_sqlite)?;
    apply_ui_v2_steps(&tx)?;
    tx.commit().map_err(map_sqlite)?;
    Ok(())
}

/// v1→v2 的事务内步骤（单独抽出以便测试回滚原子性）。
///
/// # Errors
/// 任一步 SQL 失败时返回错误；调用方回滚事务后 `user_version` 不推进。
pub(crate) fn apply_ui_v2_steps(tx: &Transaction<'_>) -> Result<(), StoreError> {
    tx.execute_batch(DEDUP_LOCAL_MESSAGES_SQL)
        .map_err(map_sqlite)?;
    tx.execute_batch(DROP_LEGACY_LOCAL_MESSAGES_INDEX_SQL)
        .map_err(map_sqlite)?;
    tx.execute_batch(CREATE_UNIQUE_LOCAL_MESSAGES_INDEX_SQL)
        .map_err(map_sqlite)?;
    tx.execute_batch(&format!("PRAGMA user_version = {UI_V2_VERSION};"))
        .map_err(map_sqlite)?;
    Ok(())
}

/// 统一版本推进（2→3）：引导 DDL 已补齐全部表，这里仅在事务内推进版本号。
fn bump_to_current(conn: &mut Connection) -> Result<(), StoreError> {
    let tx = conn.transaction().map_err(map_sqlite)?;
    tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))
        .map_err(map_sqlite)?;
    tx.commit().map_err(map_sqlite)?;
    Ok(())
}

/// 迁移前文件备份：仅在确实存在 v1 消息数据、且备份尚不存在时复制主库文件。
///
/// 与桌面 UI 历史实现保持一致：`from_version < 1` 且 `local_messages` 为空时
/// 跳过（全新库 / 其他来源旧库无桌面消息表）；备份文件已存在则幂等跳过，
/// 不覆盖首次迁移前的快照。
fn backup_before_upgrade(
    conn: &Connection,
    path: &Path,
    from_version: i64,
) -> Result<(), StoreError> {
    if !path.is_file() {
        return Ok(());
    }
    let table_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'local_messages'",
            [],
            |row| row.get(0),
        )
        .map_err(map_sqlite)?;
    let row_count = if table_exists > 0 {
        conn.query_row("SELECT COUNT(*) FROM local_messages", [], |row| {
            row.get::<_, i64>(0)
        })
        .map_err(map_sqlite)?
    } else {
        0
    };
    if from_version < 1 && row_count == 0 {
        return Ok(());
    }

    let backup_path = format!("{}{}", path.display(), PRE_V2_BACKUP_SUFFIX);
    let backup = Path::new(&backup_path);
    if backup.exists() {
        return Ok(());
    }

    // WAL 先落盘再复制，保证备份包含已提交数据。
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)")
        .map_err(map_sqlite)?;
    std::fs::copy(path, backup).map_err(|e| {
        StoreError::Unavailable(format!("迁移前备份本地库失败（{}）：{e}", backup.display()))
    })?;
    Ok(())
}

/// 旧版 `events` 表缺少 `conv` 列时补列并从事件 JSON 回填（幂等）。
///
/// 旧客户端把会话维度存在事件 JSON 里；新 schema 用独立列支持按会话索引/过滤。
/// 事件 JSON 的会话键在当前序列化下是 `"conv"`（`EventEnvelope.conv` 无
/// `rename`，`alias = "conv_id"` 仅反序列化生效），更旧端可能写 `"conv_id"`，
/// 因此用 `COALESCE` 依次兼容两种形状。
pub(crate) fn migrate_events_conv(conn: &mut Connection) -> Result<(), StoreError> {
    let mut stmt = conn
        .prepare("PRAGMA table_info(events)")
        .map_err(map_sqlite)?;
    let mut rows = stmt.query([]).map_err(map_sqlite)?;
    let mut has_conv = false;
    while let Some(row) = rows.next().map_err(map_sqlite)? {
        let name: String = row.get(1).map_err(map_sqlite)?;
        if name == "conv" {
            has_conv = true;
            break;
        }
    }
    drop(rows);
    drop(stmt);

    if has_conv {
        return Ok(());
    }
    // 补列 + 回填包在同一事务：失败整体回滚，避免"列已加但回填半完成"的半迁移。
    let tx = conn.transaction().map_err(map_sqlite)?;
    tx.execute_batch(
        "ALTER TABLE events ADD COLUMN conv TEXT;
         UPDATE events
            SET conv = COALESCE(
                    json_extract(body, '$.conv'),
                    json_extract(body, '$.conv_id')
                )
          WHERE conv IS NULL;",
    )
    .map_err(map_sqlite)?;
    tx.commit().map_err(map_sqlite)?;
    Ok(())
}

/// 判断库中是否存在指定表。
fn has_table(conn: &Connection, name: &str) -> Result<bool, StoreError> {
    let count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get(0),
        )
        .map_err(map_sqlite)?;
    Ok(count > 0)
}

/// 读取一张表的列名集合（`PRAGMA table_info`）。表名来自内部常量，无注入面。
fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>, StoreError> {
    let sql = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&sql).map_err(map_sqlite)?;
    let mut rows = stmt.query([]).map_err(map_sqlite)?;
    let mut columns = Vec::new();
    while let Some(row) = rows.next().map_err(map_sqlite)? {
        columns.push(row.get::<_, String>(1).map_err(map_sqlite)?);
    }
    Ok(columns)
}

/// 把旧版端口 outbox（key 形状）迁移到独立的 `outbox_records`；
/// outbox_kernel 的任务队列表 `outbox`（task_id 形状）原样保留、绝不触碰。
///
/// 必须在 [`BOOTSTRAP_SQL`] 之前执行：旧 client.db 的 key 形状 `outbox` 需先改名，
/// 否则旧表会以 `outbox` 名残留并与 outbox_kernel 冲突。幂等：
/// * `outbox_records` 已存在（迁移过 / 两表并存）→ 直接返回；
/// * 不存在 `outbox`（全新库，或 task outbox 尚未由 kernel 创建）→ 交给 bootstrap 建表；
/// * `outbox` 含 `key` 列（旧 client-native 端口形状）→ 事务内 `ALTER TABLE RENAME`
///   保留全部数据，并下线旧 `outbox_due` 索引（新索引由 [`ensure_outbox_records_index`] 建）；
/// * `outbox` 含 `task_id` 列（outbox_kernel 任务形状）→ 保留不动，bootstrap 另建 `outbox_records`；
/// * 两者都不含（无法判定形状）→ fail-closed 报错，不删除/覆盖，避免误删用户待发队列。
pub(crate) fn migrate_outbox_table(conn: &mut Connection) -> Result<(), StoreError> {
    if has_table(conn, "outbox_records")? {
        return Ok(());
    }
    if !has_table(conn, "outbox")? {
        return Ok(());
    }

    let columns = table_columns(conn, "outbox")?;
    let has_key = columns.iter().any(|name| name == "key");
    let has_task_id = columns.iter().any(|name| name == "task_id");

    if has_key {
        // 事务内改名 + 下线旧索引：任一步失败整体回滚，旧 `outbox` 保留。
        let tx = conn.transaction().map_err(map_sqlite)?;
        tx.execute_batch(
            "ALTER TABLE outbox RENAME TO outbox_records;
             DROP INDEX IF EXISTS outbox_due;",
        )
        .map_err(map_sqlite)?;
        tx.commit().map_err(map_sqlite)?;
        return Ok(());
    }
    if has_task_id {
        // outbox_kernel 的任务队列：属于另一套 schema，原样保留；
        // 后续 BOOTSTRAP 会在同文件独立创建 outbox_records。
        return Ok(());
    }

    Err(StoreError::Unavailable(format!(
        "检测到无法识别结构的 outbox 表（列：{}），为避免误删待发队列已中止迁移",
        columns.join(", ")
    )))
}

/// `outbox_records` 是本 crate 端口表（列固定），bootstrap 建表后幂等创建到期索引。
pub(crate) fn ensure_outbox_records_index(conn: &Connection) -> Result<(), StoreError> {
    conn.execute(
        "CREATE INDEX IF NOT EXISTS outbox_records_due ON outbox_records(next_attempt_at, created_at)",
        [],
    )
    .map_err(map_sqlite)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::schema::LEGACY_LOCAL_MESSAGES_INDEX;
    use crate::store::SqliteStore;
    use rusqlite::Connection;
    use tempfile::tempdir;
    use wxlike_client_core::ports::store_schema::UNIFIED_TABLES;

    fn user_version(path: &Path) -> i64 {
        let conn = Connection::open(path).expect("打开校验连接");
        conn.query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("读版本")
    }

    fn table_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
            [name],
            |row| row.get::<_, i64>(0),
        )
        .expect("查表")
            > 0
    }

    fn index_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [name],
            |row| row.get::<_, i64>(0),
        )
        .expect("查索引")
            > 0
    }

    /// 构造桌面 UI v1 旧库：重复 `(conv_id,msg_id)` + 旧非唯一索引 + user_version=1。
    ///
    /// 同 msg_id 三条：sent_at 最大者胜；时间并列时 seq 大者胜（B 胜 C）。
    fn build_legacy_ui_v1(path: &Path) {
        let conn = Connection::open(path).expect("建旧库");
        conn.execute_batch(
            "CREATE TABLE local_messages (
                conv_id TEXT NOT NULL, seq INTEGER NOT NULL, msg_id TEXT NOT NULL,
                sender TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL DEFAULT 'text',
                text TEXT, media_id TEXT, payload TEXT, quote_of TEXT,
                sent_at_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (conv_id, seq, msg_id)
            );
            CREATE INDEX idx_local_messages_conv_msg ON local_messages(conv_id, msg_id);
            INSERT INTO local_messages (conv_id, seq, msg_id, text, sent_at_ms) VALUES
                ('c1', 1, 'dup', 'old-a', 1000),
                ('c1', 5, 'dup', 'winner-b', 2000),
                ('c1', 3, 'dup', 'tie-c', 2000),
                ('c1', 1, 'only', 'only', 500);
            PRAGMA user_version = 1;",
        )
        .expect("播种 v1");
    }

    #[test]
    fn legacy_ui_v1_opens_dedups_backs_up_and_advances_version() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("messages.db");
        build_legacy_ui_v1(&db);

        SqliteStore::open(&db).expect("迁移开库");

        assert_eq!(user_version(&db), SCHEMA_VERSION);
        let raw = Connection::open(&db).expect("校验连接");
        let count: i64 = raw
            .query_row("SELECT COUNT(*) FROM local_messages", [], |row| row.get(0))
            .expect("计数");
        assert_eq!(count, 2, "dup 三条归并为 1、only 保留，共 2 行");
        let kept: String = raw
            .query_row(
                "SELECT text FROM local_messages WHERE msg_id = 'dup'",
                [],
                |row| row.get(0),
            )
            .expect("保留行");
        assert_eq!(kept, "winner-b", "sent_at 最大、并列时 seq 最大者胜");
        assert!(index_exists(&raw, "idx_local_messages_conv_msg_uniq"));
        assert!(!index_exists(&raw, LEGACY_LOCAL_MESSAGES_INDEX));
        assert!(dir
            .path()
            .join(format!("messages.db{PRE_V2_BACKUP_SUFFIX}"))
            .exists());
        for table in UNIFIED_TABLES {
            assert!(table_exists(&raw, table), "统一表 {table} 应存在");
        }
    }

    #[test]
    fn reopen_is_idempotent_and_keeps_backup() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("messages.db");
        build_legacy_ui_v1(&db);
        SqliteStore::open(&db).expect("首次迁移");
        let backup = dir
            .path()
            .join(format!("messages.db{PRE_V2_BACKUP_SUFFIX}"));
        let backup_bytes = std::fs::read(&backup).expect("备份字节");

        SqliteStore::open(&db).expect("重复打开");
        assert_eq!(user_version(&db), SCHEMA_VERSION);
        let raw = Connection::open(&db).expect("校验连接");
        let count: i64 = raw
            .query_row("SELECT COUNT(*) FROM local_messages", [], |row| row.get(0))
            .expect("计数");
        assert_eq!(count, 2);
        assert_eq!(std::fs::read(&backup).expect("备份仍在"), backup_bytes);
    }

    #[test]
    fn legacy_native_client_db_preserves_rows_and_adds_tables() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("client.db");
        {
            let conn = Connection::open(&db).expect("旧库");
            conn.execute_batch(
                "CREATE TABLE outbox (
                    key TEXT PRIMARY KEY, action TEXT NOT NULL, params TEXT NOT NULL,
                    attempts INTEGER NOT NULL, next_attempt_at INTEGER NOT NULL,
                    created_at INTEGER NOT NULL, last_error TEXT
                );
                CREATE INDEX outbox_due ON outbox(next_attempt_at, created_at);
                CREATE TABLE events (
                    event_id TEXT PRIMARY KEY, seq INTEGER NOT NULL,
                    body TEXT NOT NULL, emitted_at INTEGER NOT NULL
                );
                CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE cache (key TEXT PRIMARY KEY, value BLOB NOT NULL, sensitive INTEGER NOT NULL);
                INSERT INTO outbox VALUES ('k1','msg.send','{}',0,1,1,NULL);
                INSERT INTO events VALUES ('e1',1,'{}',1);
                INSERT INTO meta VALUES ('cursor','7');
                INSERT INTO cache VALUES ('c', x'01', 0);",
            )
            .expect("播种旧 client.db");
        }

        SqliteStore::open(&db).expect("迁移开库");
        assert_eq!(user_version(&db), SCHEMA_VERSION);
        let raw = Connection::open(&db).expect("校验");
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM outbox_records", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1,
            "旧 key 形状 outbox 数据应改名保留到 outbox_records"
        );
        assert!(
            !table_exists(&raw, "outbox"),
            "旧 key 形状 outbox 应已改名，不再残留同名表"
        );
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            raw.query_row("SELECT value FROM meta WHERE key='cursor'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "7"
        );
        assert!(
            index_exists(&raw, "outbox_records_due"),
            "outbox_records 应建到期索引"
        );
        assert!(
            !index_exists(&raw, "outbox_due"),
            "旧 outbox_due 索引应随改名下线"
        );
        for table in ["messages", "conversations", "local_messages", "secret_ttls"] {
            assert!(table_exists(&raw, table), "补表 {table}");
        }
    }

    #[test]
    fn legacy_client_db_key_schema_rename_is_idempotent_on_reopen() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("client.db");
        {
            let conn = Connection::open(&db).expect("旧库");
            conn.execute_batch(
                "CREATE TABLE outbox (
                    key TEXT PRIMARY KEY, action TEXT NOT NULL, params TEXT NOT NULL,
                    attempts INTEGER NOT NULL, next_attempt_at INTEGER NOT NULL,
                    created_at INTEGER NOT NULL, last_error TEXT
                );
                INSERT INTO outbox VALUES ('k1','msg.send','{}',0,1,1,NULL);",
            )
            .expect("播种");
        }
        SqliteStore::open(&db).expect("首次迁移");
        SqliteStore::open(&db).expect("重复打开必须幂等");
        let raw = Connection::open(&db).expect("校验");
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM outbox_records", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            1,
            "重复打开不得重复改名/丢数据"
        );
        assert!(!table_exists(&raw, "outbox"));
    }

    #[test]
    fn legacy_ffi_wxlike_db_preserves_messages_and_conversations() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("wxlike.db");
        {
            let conn = Connection::open(&db).expect("旧库");
            conn.execute_batch(
                "CREATE TABLE messages (
                    conv_id TEXT NOT NULL, msg_id TEXT NOT NULL, seq INTEGER NOT NULL,
                    sender TEXT NOT NULL, kind TEXT NOT NULL, text TEXT NOT NULL DEFAULT '',
                    media_id TEXT NOT NULL DEFAULT '', sent_at_ms INTEGER NOT NULL,
                    withdrawn INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (conv_id, msg_id)
                );
                CREATE INDEX messages_page ON messages(conv_id, seq DESC);
                CREATE TABLE conversations (
                    conv_id TEXT PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL,
                    members INTEGER NOT NULL, unread INTEGER NOT NULL, updated_at_ms INTEGER NOT NULL
                );
                CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                INSERT INTO messages VALUES ('c1','m1',1,'u','text','hi','',100,0);
                INSERT INTO conversations VALUES ('c1','dm','Alice',2,1,100);
                INSERT INTO meta VALUES ('user_id','u1');",
            )
            .expect("播种旧 wxlike.db");
        }

        SqliteStore::open(&db).expect("迁移开库");
        assert_eq!(user_version(&db), SCHEMA_VERSION);
        let raw = Connection::open(&db).expect("校验");
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            raw.query_row(
                "SELECT title FROM conversations WHERE conv_id='c1'",
                [],
                |r| { r.get::<_, String>(0) }
            )
            .unwrap(),
            "Alice"
        );
        assert_eq!(
            raw.query_row("SELECT value FROM meta WHERE key='user_id'", [], |r| {
                r.get::<_, String>(0)
            })
            .unwrap(),
            "u1"
        );
        assert!(index_exists(&raw, "messages_page"));
        assert!(table_exists(&raw, "outbox_records"), "端口队列表应独立创建");
        assert!(
            !table_exists(&raw, "outbox"),
            "本测试未播种 task outbox，统一 schema 不得自建 outbox"
        );
        for table in [
            "local_messages",
            "secret_ttls",
            "core_kv",
            "core_event_journal",
        ] {
            assert!(table_exists(&raw, table), "补表 {table}");
        }
    }

    #[test]
    fn legacy_events_conv_backfill_reads_both_conv_keys_and_is_idempotent() {
        // 旧 events 表无 conv 列；当前 EventEnvelope 序列化键为 "conv"，
        // 更旧端可能写 "conv_id"，回填必须两者兼容，且重复打开幂等。
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("client.db");
        {
            let conn = Connection::open(&db).expect("旧库");
            conn.execute_batch(
                r#"CREATE TABLE events (
                    event_id TEXT PRIMARY KEY, seq INTEGER NOT NULL,
                    body TEXT NOT NULL, emitted_at INTEGER NOT NULL
                );
                INSERT INTO events VALUES
                    ('e1', 1, '{"conv":"c-main","kind":"message.new"}', 100),
                    ('e2', 2, '{"conv_id":"c-legacy","kind":"message.new"}', 101),
                    ('e3', 3, '{"kind":"presence"}', 102);"#,
            )
            .expect("播种旧 events");
        }

        SqliteStore::open(&db).expect("首次迁移");
        SqliteStore::open(&db).expect("重复打开必须幂等");
        let raw = Connection::open(&db).expect("校验");

        let conv_of = |id: &str| -> Option<String> {
            raw.query_row("SELECT conv FROM events WHERE event_id = ?1", [id], |row| {
                row.get::<_, Option<String>>(0)
            })
            .expect("查回填 conv")
        };
        assert_eq!(
            conv_of("e1").as_deref(),
            Some("c-main"),
            "当前 conv 键应回填"
        );
        assert_eq!(
            conv_of("e2").as_deref(),
            Some("c-legacy"),
            "旧 conv_id 键应兼容回填"
        );
        assert_eq!(conv_of("e3"), None, "无会话全局事件保持 NULL");

        // 回填后可按会话过滤；events_conv_seq 索引由迁移管线补齐。
        let main_count: i64 = raw
            .query_row(
                "SELECT COUNT(*) FROM events WHERE conv = 'c-main'",
                [],
                |row| row.get(0),
            )
            .expect("会话查询");
        assert_eq!(main_count, 1);
        assert!(index_exists(&raw, "events_conv_seq"), "会话索引应补齐");
    }

    #[test]
    fn task_shaped_outbox_preserved_and_outbox_records_independent() {
        // FFI/UI 同文件由 outbox_kernel 建了 task 形状 `outbox`（task_id 列）。
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("wxlike.db");
        {
            let conn = Connection::open(&db).expect("task outbox");
            conn.execute_batch(
                "CREATE TABLE outbox (
                    task_id TEXT PRIMARY KEY, conv_id TEXT NOT NULL, kind TEXT NOT NULL,
                    payload TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0,
                    next_retry_at INTEGER NOT NULL, created_at INTEGER NOT NULL,
                    last_error TEXT, state TEXT NOT NULL DEFAULT 'pending'
                );
                CREATE INDEX outbox_ready ON outbox(state, next_retry_at);
                INSERT INTO outbox VALUES ('t1','c1','msg.send','{}',0,1,1,NULL,'pending');",
            )
            .expect("播种 task outbox");
        }

        SqliteStore::open(&db).expect("统一开库");
        let raw = Connection::open(&db).expect("校验");
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1,
            "outbox_kernel 任务形状 outbox 行必须原样保留"
        );
        assert!(table_exists(&raw, "outbox_records"), "端口队列表应独立创建");
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM outbox_records", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "outbox_records 与 task outbox 互不干扰，初始为空"
        );
        assert!(index_exists(&raw, "outbox_ready"), "outbox_kernel 索引保留");
        assert!(
            index_exists(&raw, "outbox_records_due"),
            "端口表索引独立创建"
        );
        assert!(
            !index_exists(&raw, "outbox_due"),
            "不得在 task 形状 outbox 上建旧端口索引"
        );
    }

    #[test]
    fn task_shaped_outbox_reopen_is_idempotent() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("messages.db");
        {
            let conn = Connection::open(&db).expect("task outbox");
            conn.execute_batch(
                "CREATE TABLE outbox (
                    task_id TEXT PRIMARY KEY, conv_id TEXT NOT NULL, kind TEXT NOT NULL,
                    payload TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0,
                    next_retry_at INTEGER NOT NULL, created_at INTEGER NOT NULL,
                    last_error TEXT, state TEXT NOT NULL DEFAULT 'pending'
                );
                INSERT INTO outbox VALUES ('t1','c1','msg.send','{}',0,1,1,NULL,'pending');",
            )
            .expect("播种");
        }
        SqliteStore::open(&db).expect("首次开库");
        SqliteStore::open(&db).expect("重复打开必须幂等");
        let raw = Connection::open(&db).expect("校验");
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1,
            "task outbox 数据不得因重开丢失"
        );
        assert!(table_exists(&raw, "outbox_records"));
    }

    #[test]
    fn unknown_outbox_shape_fails_closed_without_dropping() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("unknown.db");
        {
            let conn = Connection::open(&db).expect("未知 outbox");
            conn.execute_batch(
                "CREATE TABLE outbox (foo TEXT PRIMARY KEY, bar INTEGER NOT NULL);
                INSERT INTO outbox VALUES ('x', 1);",
            )
            .expect("播种未知形状");
        }
        let err = match SqliteStore::open(&db) {
            Ok(_) => panic!("无法判定形状必须 fail-closed"),
            Err(err) => err,
        };
        assert!(matches!(err, StoreError::Unavailable(_)), "{err:?}");
        // 失败后不得删除/覆盖原表。
        let raw = Connection::open(&db).expect("校验连接");
        assert!(table_exists(&raw, "outbox"), "未知 outbox 必须保守保留");
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM outbox", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }

    #[test]
    fn fresh_in_memory_has_all_unified_tables() {
        let store = SqliteStore::open_in_memory().expect("内存库");
        let conn = store.lock_connection();
        assert_eq!(
            conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            SCHEMA_VERSION
        );
        for table in UNIFIED_TABLES {
            assert!(table_exists(&conn, table), "内存库应建表 {table}");
        }
        assert!(
            !table_exists(&conn, "outbox"),
            "新库不得创建 outbox_kernel 的 task 形状 outbox"
        );
    }

    #[test]
    fn future_user_version_is_rejected() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("future.db");
        SqliteStore::open(&db).expect("先建当前版本");
        {
            let raw = Connection::open(&db).expect("直连");
            raw.execute_batch("PRAGMA user_version = 99;")
                .expect("抬高版本");
        }
        let err = match SqliteStore::open(&db) {
            Ok(_) => panic!("未来版本必须拒绝"),
            Err(err) => err,
        };
        assert!(matches!(err, StoreError::Unavailable(_)), "{err:?}");
    }

    #[test]
    fn open_directory_path_fails_closed() {
        let dir = tempdir().expect("临时目录");
        let err = match SqliteStore::open(dir.path()) {
            Ok(_) => panic!("目录不能当数据库文件"),
            Err(err) => err,
        };
        assert!(matches!(err, StoreError::Unavailable(_)), "{err:?}");
    }

    #[test]
    fn v2_steps_rollback_reverts_version_index_and_dedup() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("messages.db");
        build_legacy_ui_v1(&db);

        let mut conn = Connection::open(&db).expect("连接");
        let tx = conn.transaction().expect("事务");
        apply_ui_v2_steps(&tx).expect("步骤成功");
        assert_eq!(
            tx.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            UI_V2_VERSION
        );
        assert!(index_exists(&tx, "idx_local_messages_conv_msg_uniq"));
        tx.rollback().expect("回滚");
        drop(conn);

        assert_eq!(user_version(&db), 1, "回滚后版本不推进");
        let raw = Connection::open(&db).expect("校验");
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM local_messages", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap(),
            4,
            "回滚后重复行恢复（dup 三条 + only 一条）"
        );
        assert!(index_exists(&raw, LEGACY_LOCAL_MESSAGES_INDEX));
        assert!(!index_exists(&raw, "idx_local_messages_conv_msg_uniq"));
    }

    #[test]
    fn v2_steps_commit_advances_version_and_dedups() {
        let dir = tempdir().expect("临时目录");
        let db = dir.path().join("messages.db");
        build_legacy_ui_v1(&db);

        let mut conn = Connection::open(&db).expect("连接");
        let tx = conn.transaction().expect("事务");
        apply_ui_v2_steps(&tx).expect("步骤成功");
        tx.commit().expect("提交");
        drop(conn);

        assert_eq!(user_version(&db), UI_V2_VERSION);
        let raw = Connection::open(&db).expect("校验");
        assert_eq!(
            raw.query_row("SELECT COUNT(*) FROM local_messages", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap(),
            2
        );
        assert!(index_exists(&raw, "idx_local_messages_conv_msg_uniq"));
    }
}
