//! favorites-v1 SQLite 持久层：建表与连接。
//!
//! 约束全部落在数据库（真实约束，不内存假装）：
//! * 对象收藏部分唯一索引 `(user_id, source_kind, source_id) WHERE source_id<>''`；
//! * 消息收藏按 `(user_id, source_conv, source_msg_id)` 幂等；
//! * 笔记乐观锁版本由服务端事务递增；
//! * 表情包安装 `(user_id, sticker_id)` 唯一，卸载只删本人安装行。

use rusqlite::Connection;

use crate::favorites::error::Result;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS favorites (
    id              TEXT PRIMARY KEY,
    user_id         TEXT NOT NULL,
    source_kind     TEXT NOT NULL DEFAULT 'message',
    source_conv     TEXT NOT NULL DEFAULT '',
    source_msg_id   TEXT NOT NULL DEFAULT '',
    source_id       TEXT NOT NULL DEFAULT '',
    kind            TEXT NOT NULL DEFAULT '',
    text            TEXT NOT NULL DEFAULT '',
    media_id        TEXT NOT NULL DEFAULT '',
    sender          TEXT NOT NULL DEFAULT '',
    sent_at_ms      INTEGER NOT NULL DEFAULT 0,
    snapshot_label  TEXT NOT NULL DEFAULT '',
    sort_order      INTEGER NOT NULL DEFAULT 0,
    revoked         INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);
-- 对象收藏：同一 (user, kind, source_id) 唯一（部分索引，消息快照 source_id='' 不参与）。
-- kind 必须进索引键：不同对象类型可能复用同一 source_id（#654 HIGH 8）。
CREATE UNIQUE INDEX IF NOT EXISTS idx_favorites_object
    ON favorites(user_id, source_kind, kind, source_id)
    WHERE source_id <> '';
-- 消息收藏幂等：同一用户同一会话同一消息只存一份快照。
CREATE UNIQUE INDEX IF NOT EXISTS idx_favorites_message
    ON favorites(user_id, source_conv, source_msg_id)
    WHERE source_kind = 'message' AND source_msg_id <> '';
CREATE INDEX IF NOT EXISTS idx_favorites_user_order
    ON favorites(user_id, sort_order, created_at DESC);

CREATE TABLE IF NOT EXISTS notes (
    id          TEXT PRIMARY KEY,
    user_id     TEXT NOT NULL,
    client_id   TEXT NOT NULL DEFAULT '',
    title       TEXT NOT NULL DEFAULT '',
    body        TEXT NOT NULL DEFAULT '',
    version     INTEGER NOT NULL DEFAULT 1,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_notes_user ON notes(user_id, updated_at DESC);
-- 客户端幂等键按 (user, client_id) 作用域唯一；绝不把客户端 id 当全局主键（#654 HIGH 8）。
CREATE UNIQUE INDEX IF NOT EXISTS idx_notes_client
    ON notes(user_id, client_id)
    WHERE client_id <> '';

CREATE TABLE IF NOT EXISTS note_versions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    note_id     TEXT NOT NULL,
    user_id     TEXT NOT NULL,
    version     INTEGER NOT NULL,
    title       TEXT NOT NULL DEFAULT '',
    body        TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    UNIQUE(note_id, version)
);
CREATE INDEX IF NOT EXISTS idx_note_versions_note ON note_versions(note_id, version);

CREATE TABLE IF NOT EXISTS sticker_packs (
    id          TEXT PRIMARY KEY,
    creator_id  TEXT NOT NULL,
    name        TEXT NOT NULL,
    license     TEXT NOT NULL,
    visibility  TEXT NOT NULL DEFAULT 'public',
    created_at  INTEGER NOT NULL,
    deleted     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_sticker_packs_creator ON sticker_packs(creator_id, deleted);

CREATE TABLE IF NOT EXISTS stickers (
    id          TEXT PRIMARY KEY,
    pack_id     TEXT NOT NULL,
    media_id    TEXT NOT NULL,
    name        TEXT NOT NULL DEFAULT '',
    sort_order  INTEGER NOT NULL DEFAULT 0,
    created_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_stickers_pack ON stickers(pack_id, sort_order);

CREATE TABLE IF NOT EXISTS user_stickers (
    user_id     TEXT NOT NULL,
    sticker_id  TEXT NOT NULL,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    installed_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, sticker_id)
);
CREATE INDEX IF NOT EXISTS idx_user_stickers_user ON user_stickers(user_id, sort_order);
"#;

/// 打开（或创建）收藏库连接并建表。`path=None` 为内存库（测试/演示）。
///
/// #682 PR2.4 B2：支持 `file:<name>?mode=memory&cache=shared` 命名共享内存 URI，
/// 与 Content 打开同一个内存库，使删帖事务经 `revoke_object_on_conn` 在同一连接/事务内
/// 撤收藏（原子），不重新引入 g05.db 文件。
pub fn open_conn(path: Option<&str>) -> Result<Connection> {
    let conn = match path {
        Some(p) if p.starts_with("file:") => Connection::open_with_flags(
            p,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE
                | rusqlite::OpenFlags::SQLITE_OPEN_CREATE
                | rusqlite::OpenFlags::SQLITE_OPEN_URI,
        )?,
        Some(p) => Connection::open(p)?,
        None => Connection::open_in_memory()?,
    };
    conn.pragma_update(None, "foreign_keys", true)?;
    let is_memory = path
        .map(|p| p.contains("mode=memory") || p == ":memory:")
        .unwrap_or(true);
    if !is_memory {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.execute_batch(SCHEMA)?;
    migrate(&conn)?;
    Ok(conn)
}

/// 旧库幂等迁移：新列/新索引在 `CREATE TABLE IF NOT EXISTS` 下不会补到已存在的表，
/// 这里按 `PRAGMA` 检测后补齐。全部语句可重复执行。
fn migrate(conn: &Connection) -> Result<()> {
    // idx_favorites_object 早期定义漏 kind：检测旧索引列序并重建为
    // (user_id, source_kind, kind, source_id)。
    let idx_cols: Vec<String> = conn
        .prepare("PRAGMA index_info('idx_favorites_object')")?
        .query_map([], |r| r.get::<_, String>(2))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let expected_idx = ["user_id", "source_kind", "kind", "source_id"];
    if idx_cols.as_slice() != expected_idx {
        conn.execute("DROP INDEX IF EXISTS idx_favorites_object", [])?;
        conn.execute(
            "CREATE UNIQUE INDEX IF NOT EXISTS idx_favorites_object
             ON favorites(user_id, source_kind, kind, source_id)
             WHERE source_id <> ''",
            [],
        )?;
    }

    // notes.client_id：客户端幂等键按用户作用域，不占全局主键。
    let note_cols = table_columns(conn, "notes")?;
    if !note_cols.iter().any(|c| c == "client_id") {
        conn.execute(
            "ALTER TABLE notes ADD COLUMN client_id TEXT NOT NULL DEFAULT ''",
            [],
        )?;
    }
    conn.execute(
        "CREATE UNIQUE INDEX IF NOT EXISTS idx_notes_client
         ON notes(user_id, client_id) WHERE client_id <> ''",
        [],
    )?;

    // sticker_packs.visibility：公开/私密安装鉴权。
    let pack_cols = table_columns(conn, "sticker_packs")?;
    if !pack_cols.iter().any(|c| c == "visibility") {
        conn.execute(
            "ALTER TABLE sticker_packs ADD COLUMN visibility TEXT NOT NULL DEFAULT 'public'",
            [],
        )?;
    }
    Ok(())
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    conn.prepare(&format!("PRAGMA table_info({table})"))?
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()
        .map_err(Into::into)
}
