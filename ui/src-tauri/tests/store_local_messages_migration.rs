//! Task 2 回归：`local_messages` 部分唯一索引 + 可重复执行的版本化迁移。
//!
//! 覆盖验收口径：
//! 1. 新建库 schema 含 `UNIQUE INDEX ... WHERE msg_id <> ''`；
//! 2. 老库（人工造历史重复行，user_version=1）打开后迁移成功、重复行被确定性去掉、只剩一条；
//! 3. 迁移第二次执行无副作用（行数/版本/备份文件不变）；
//! 4. 同一 `(conv_id, msg_id)` 二次裸 insert 被数据库约束显式拒绝（ConstraintUnique），
//!    而不是静默覆盖或静默吞掉。
//!
//! 迁移经生产入口 `AppState::local_open` 触发（与桌面启动同一路径），断言用独立
//! rusqlite 连接直读库文件，不依赖内部 `pub(crate)` 类型。

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use wxlike_ui_lib::AppState;

fn unique_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "wxlike-store-migrate-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn open_state(db: &Path) -> AppState {
    let state = AppState::new("http://127.0.0.1:1");
    state.local_open(db).expect("local_open 应成功触发迁移");
    state
}

fn raw_conn(db: &Path) -> Connection {
    Connection::open(db).expect("open raw conn")
}

/// 裸插入一条消息（seq 由调用方给，便于构造同 msg_id 不同 seq 的老库重复行）。
fn insert_raw(conn: &Connection, conv: &str, seq: i64, msg_id: &str, sent_at: i64, text: &str) {
    conn.execute(
        "INSERT INTO local_messages \
         (conv_id, seq, msg_id, sender, kind, text, sent_at_ms) \
         VALUES (?1, ?2, ?3, 'me', 'text', ?4, ?5)",
        rusqlite::params![conv, seq, msg_id, text, sent_at],
    )
    .expect("insert raw row");
}

fn index_sql(conn: &Connection, name: &str) -> Option<String> {
    conn.query_row(
        "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
        rusqlite::params![name],
        |r| r.get::<_, String>(0),
    )
    .ok()
}

fn user_version(conn: &Connection) -> i64 {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .expect("user_version")
}

/// 唯一约束冲突必须显式可识别：rusqlite 0.41 主码为 `ConstraintViolation`，
/// 细分（UNIQUE）体现在 SQLite 错误文案里；二者都断言，避免静默覆盖/吞错。
fn assert_unique_violation(err: &rusqlite::Error) {
    assert_eq!(
        err.sqlite_error_code(),
        Some(rusqlite::ErrorCode::ConstraintViolation),
        "二次插入应触发约束冲突，实际: {err}"
    );
    let msg = err.to_string();
    assert!(
        msg.contains("UNIQUE constraint failed"),
        "应明确为唯一约束冲突而非静默吞掉，实际: {msg}"
    );
}

fn count_group(conn: &Connection, conv: &str, msg_id: &str) -> i64 {
    conn.query_row(
        "SELECT COUNT(*) FROM local_messages WHERE conv_id = ?1 AND msg_id = ?2",
        rusqlite::params![conv, msg_id],
        |r| r.get(0),
    )
    .expect("count group")
}

fn text_of(conn: &Connection, conv: &str, msg_id: &str) -> String {
    conn.query_row(
        "SELECT text FROM local_messages WHERE conv_id = ?1 AND msg_id = ?2",
        rusqlite::params![conv, msg_id],
        |r| r.get::<_, Option<String>>(0),
    )
    .expect("winner row")
    .unwrap_or_default()
}

/// ① 新建库：迁移后存在部分唯一索引、user_version=3（统一 schema），重复插入被约束拒绝。
#[test]
fn fresh_db_has_partial_unique_index_and_rejects_duplicate() {
    let dir = unique_dir("fresh");
    let db = dir.join("messages.db");
    let _state = open_state(&db);

    let conn = raw_conn(&db);
    let sql = index_sql(&conn, "idx_local_messages_conv_msg_uniq").expect("新建库必须建唯一索引");
    assert!(
        sql.to_uppercase().contains("UNIQUE"),
        "索引必须是 UNIQUE: {sql}"
    );
    assert!(
        sql.contains("WHERE msg_id <> ''"),
        "必须是部分索引（空 msg_id 豁免）: {sql}"
    );
    assert_eq!(
        user_version(&conn),
        3,
        "新库迁移后 user_version=3（统一 schema）"
    );

    insert_raw(&conn, "c1", 1, "m1", 100, "first");
    let dup = conn.execute(
        "INSERT INTO local_messages \
         (conv_id, seq, msg_id, sender, kind, text, sent_at_ms) \
         VALUES ('c1', 2, 'm1', 'me', 'text', 'second', 200)",
        [],
    );
    let err = dup.expect_err("同一 (conv_id,msg_id) 二次插入必须被拒绝");
    assert_unique_violation(&err);

    // 空 msg_id 的草稿/占位行不受部分索引约束（多条可共存）。
    insert_raw(&conn, "c1", 3, "", 300, "draft-a");
    insert_raw(&conn, "c1", 4, "", 301, "draft-b");
    assert_eq!(
        conn.query_row(
            "SELECT COUNT(*) FROM local_messages WHERE conv_id = 'c1' AND msg_id = ''",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2,
        "空 msg_id 行不应被部分唯一索引拦截"
    );

    let _ = std::fs::remove_dir_all(&dir);
}

/// ② 老库（user_version=1 + 历史重复行 + 旧非唯一索引）：迁移成功、确定性去重。
#[test]
fn legacy_db_dedups_history_and_builds_unique_index() {
    let dir = unique_dir("legacy");
    let db = dir.join("messages.db");
    {
        let conn = raw_conn(&db);
        conn.execute_batch(
            r#"
            CREATE TABLE local_messages (
                conv_id TEXT NOT NULL,
                seq INTEGER NOT NULL,
                msg_id TEXT NOT NULL,
                sender TEXT NOT NULL DEFAULT '',
                kind TEXT NOT NULL DEFAULT 'text',
                text TEXT,
                media_id TEXT,
                payload TEXT,
                quote_of TEXT,
                sent_at_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (conv_id, seq, msg_id)
            );
            CREATE INDEX idx_local_messages_conv_msg ON local_messages(conv_id, msg_id);
            PRAGMA user_version = 1;
            "#,
        )
        .expect("build legacy schema");

        // g1：同 msg_id 三条。规则：sent_at_ms 最大 → seq 最大 → rowid 最大。
        // A 时间最旧；B 与 C 同时间 2000，B 的 seq=5 大于 C 的 seq=3，故 B 胜。
        insert_raw(&conn, "g1", 1, "dup", 1000, "old-a");
        insert_raw(&conn, "g1", 5, "dup", 2000, "winner-b");
        insert_raw(&conn, "g1", 3, "dup", 2000, "tie-c");
        // g2：同时间 3000，seq 20 胜 seq 10。
        insert_raw(&conn, "g2", 10, "dup2", 3000, "g2-low");
        insert_raw(&conn, "g2", 20, "dup2", 3000, "winner-g2");
        // 空 msg_id 草稿行：不参与去重，两条都保留。
        insert_raw(&conn, "g3", 1, "", 100, "draft1");
        insert_raw(&conn, "g3", 2, "", 101, "draft2");
        // 无重复的正常行。
        insert_raw(&conn, "g4", 1, "only", 500, "only");
    }

    let _state = open_state(&db);

    let conn = raw_conn(&db);
    assert_eq!(user_version(&conn), 3, "老库升级到统一 user_version=3");

    // 旧非唯一索引必须下线，新部分唯一索引存在。
    assert!(
        index_sql(&conn, "idx_local_messages_conv_msg").is_none(),
        "旧非唯一索引应被 DROP"
    );
    let sql = index_sql(&conn, "idx_local_messages_conv_msg_uniq").expect("迁移后必须建唯一索引");
    assert!(sql.to_uppercase().contains("UNIQUE"));

    // g1 只剩一条且保留规则选出的 B。
    assert_eq!(count_group(&conn, "g1", "dup"), 1);
    assert_eq!(text_of(&conn, "g1", "dup"), "winner-b");
    // g2 保留 seq 更大的一条。
    assert_eq!(count_group(&conn, "g2", "dup2"), 1);
    assert_eq!(text_of(&conn, "g2", "dup2"), "winner-g2");
    // 空 msg_id 两条都在；正常行在。
    assert_eq!(
        conn.query_row(
            "SELECT COUNT(*) FROM local_messages WHERE conv_id = 'g3' AND msg_id = ''",
            [],
            |r| r.get::<_, i64>(0)
        )
        .unwrap(),
        2
    );
    assert_eq!(count_group(&conn, "g4", "only"), 1);
    let total: i64 = conn
        .query_row("SELECT COUNT(*) FROM local_messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        total, 5,
        "3 条 g1 合并为 1、2 条 g2 合并为 1，其余 3 条保留：共 5 行"
    );

    // 迁移前备份文件已生成（升级前安全网）。
    let backup = PathBuf::from(format!("{}.bak-pre-v2", db.display()));
    assert!(
        backup.exists(),
        "v1→v2 迁移前应生成备份: {}",
        backup.display()
    );

    // 迁移后再插同 msg_id 仍被约束拒绝。
    let err = conn
        .execute(
            "INSERT INTO local_messages \
             (conv_id, seq, msg_id, sender, kind, text, sent_at_ms) \
             VALUES ('g1', 99, 'dup', 'me', 'text', 'late', 9999)",
            [],
        )
        .expect_err("迁移后重复插入必须被唯一索引拒绝");
    assert_unique_violation(&err);

    let _ = std::fs::remove_dir_all(&dir);
}

/// ③ 迁移第二次执行无副作用：行数、user_version、备份文件都不变。
#[test]
fn migration_is_idempotent_on_second_open() {
    let dir = unique_dir("idem");
    let db = dir.join("messages.db");
    {
        let conn = raw_conn(&db);
        conn.execute_batch(
            r#"
            CREATE TABLE local_messages (
                conv_id TEXT NOT NULL, seq INTEGER NOT NULL, msg_id TEXT NOT NULL,
                sender TEXT NOT NULL DEFAULT '', kind TEXT NOT NULL DEFAULT 'text',
                text TEXT, media_id TEXT, payload TEXT, quote_of TEXT,
                sent_at_ms INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (conv_id, seq, msg_id)
            );
            CREATE INDEX idx_local_messages_conv_msg ON local_messages(conv_id, msg_id);
            PRAGMA user_version = 1;
            "#,
        )
        .unwrap();
        insert_raw(&conn, "c", 1, "m", 100, "a");
        insert_raw(&conn, "c", 2, "m", 200, "b");
    }

    let state = open_state(&db);
    let backup = PathBuf::from(format!("{}.bak-pre-v2", db.display()));
    let backup_before = std::fs::metadata(&backup).expect("backup created").len();
    let conn = raw_conn(&db);
    let rows_after_first: i64 = conn
        .query_row("SELECT COUNT(*) FROM local_messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows_after_first, 1);
    drop(conn);

    // 第二次打开（模拟进程重启后再次开库）：迁移重复执行。
    state.local_open(&db).expect("第二次打开不应报错");
    let conn = raw_conn(&db);
    let rows_after_second: i64 = conn
        .query_row("SELECT COUNT(*) FROM local_messages", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows_after_second, 1, "二次迁移不得再删/增行");
    assert_eq!(user_version(&conn), 3);
    drop(conn);

    let backup_after = std::fs::metadata(&backup)
        .expect("backup still exists")
        .len();
    assert_eq!(backup_before, backup_after, "已有备份不得被覆盖");

    let _ = std::fs::remove_dir_all(&dir);
}
