//! 关系域（G02-02）：好友、新朋友、群与隐私规则。
//!
//! # 为什么要有这个 crate
//!
//! 聊天域（G03）需要回答"这两个人能不能发消息""这个群有谁"，但它**不许**
//! 直接读写关系表——那会让两套规则各自演化。规则只在这里实现一次：跨域只读
//! 判定走 [`port::message_gate_via`] 与 [`port::Acs`] 权限位模型，好友/群的
//! 只读查询走 `friend`/`group` 模块的公开函数；写操作只走本 crate 的命令。
//!
//! # 三条不变式
//!
//! 1. **拉黑优先**：任何申请/写入之前先看拉黑，被拉黑者拿不到任何"已存在"线索；
//! 2. **双向对称**：好友关系两行（各自持有备注/星标），接受一次只产生一对，
//!    并发接受不会产生第二对（主键 + 条件 UPDATE）；
//! 3. **群内越权失败**：角色、邀请、踢人、解散、可见性全部服务端判定，
//!    前端传什么角色都不作数。
//! 4. **权力是位，不是标签**：`port::Acs`（借 Tinode 的 `AccessMode`）是"谁能
//!    看到谁、谁能加谁"的唯一判定口径——`given & want` 的交集说了算，
//!    `friends`/`group_members` 里的行只是**授予记录**，不是"能"本身。
//!    角色（owner/admin/member）保留为兼容展示列，越出角色上限的位一律夹掉。

use rand::RngCore as _;

pub mod account_purge;
pub mod exec;
pub mod friend;
pub mod friend_read;
pub mod governance;
pub mod group;
pub mod port;
pub mod prefs;
pub mod stranger;
pub mod visibility;

/// 备注、群名、标签等自由文本上限。
pub const MAX_TEXT_CHARS: usize = 64;
/// 申请附言上限。
pub const MAX_MESSAGE_CHARS: usize = 128;
/// 单群成员上限（与平台 `member_limit` 默认值同口径）。
pub const MAX_GROUP_MEMBERS: usize = 10_000;
/// 好友申请 id 的随机字节数。
pub const REQUEST_ID_BYTES: usize = 12;
/// 群 id 的随机字节数。
pub const GROUP_ID_BYTES: usize = 12;

/// 关系域错误。`Display` 只描述类别，不含用户输入内容。
#[derive(Debug, thiserror::Error)]
pub enum RelError {
    #[error("bad input: {0}")]
    BadInput(&'static str),
    #[error("forbidden: {0}")]
    Forbidden(&'static str),
    #[error("not found: {0}")]
    NotFound(&'static str),
    #[error("conflict: {0}")]
    Conflict(&'static str),
    /// 库里的一行读不出合法状态：这是**数据损坏**，不是客户端错误。
    ///
    /// 以前的做法是把无法识别的值折成"看着还行"的默认值——申请状态折成
    /// `pending`、群可见性折成 `public`。两者都是**向外敞开**的折返：坏掉的
    /// 私有群因此对非成员可见，坏掉的已决申请因此重新出现在新朋友列表里。
    /// 宁可让请求失败，也不能让坏数据伪装成"这条关系是正常的"。
    #[error("corrupt stored row: {0}")]
    Corrupt(&'static str),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
    /// 跨后端存储错误（PG 端口）：关系域不依赖平台类型，只存文本。
    #[error("storage error: {0}")]
    Storage(String),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, RelError>;

// 让存储层的共享错误可以 `?` 自动转换到 `RelError`；映射形状由
// `wxlike_core::storage_error_from!` 统一生成（新增变体会在此处编译失败）。
wxlike_core::storage_error_from!(RelError);

pub fn now_ms() -> i64 {
    wxlike_core::types::now_ms() as i64
}

pub fn random_hex(n: usize) -> String {
    let mut buf = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut buf);
    hex::encode(buf)
}

/// 用户输入的短文本校验：去空白、限长、拒绝控制字符。
pub fn check_text(raw: &str, max: usize, what: &'static str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.chars().count() > max || trimmed.chars().any(|c| c.is_control()) {
        return Err(RelError::BadInput(what));
    }
    Ok(trimmed.to_string())
}

/// 解析库里持久化的 ACS 位串：空串表示双方都未显式设置（[`port::Acs::UNSET`]）；
/// 读到无法识别的值属于数据损坏，必须报 [`RelError::Corrupt`]，不能折成默认权限。
fn parse_stored_acs(raw: &str, what: &'static str) -> Result<port::Acs> {
    if raw.is_empty() {
        return Ok(port::Acs::UNSET);
    }
    port::Acs::parse(raw).map_err(|_| RelError::Corrupt(what))
}

const SCHEMA: &str = r#"
-- 规范形状（平台已有同名表；缺失时建出来给测试与新库）
CREATE TABLE IF NOT EXISTS friends (
    user_id    TEXT NOT NULL,
    friend_id  TEXT NOT NULL,
    remark     TEXT NOT NULL DEFAULT '',
    source     TEXT NOT NULL DEFAULT '',
    starred    INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, friend_id)
);
CREATE TABLE IF NOT EXISTS friend_requests (
    id         TEXT PRIMARY KEY,
    from_uid   TEXT NOT NULL,
    to_uid     TEXT NOT NULL,
    message    TEXT NOT NULL DEFAULT '',
    status     TEXT NOT NULL DEFAULT 'pending',
    created_at INTEGER NOT NULL,
    UNIQUE(from_uid, to_uid)
);
CREATE INDEX IF NOT EXISTS idx_fr_to ON friend_requests(to_uid, status);
CREATE TABLE IF NOT EXISTS blocks (
    user_id    TEXT NOT NULL,
    blocked_id TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, blocked_id)
);
CREATE TABLE IF NOT EXISTS groups (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    owner_uid  TEXT NOT NULL,
    created_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS group_members (
    group_id   TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    role       TEXT NOT NULL DEFAULT 'member',
    my_remark  TEXT NOT NULL DEFAULT '',
    joined_at  INTEGER NOT NULL,
    PRIMARY KEY (group_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_gm_user ON group_members(user_id);

-- G02 新增：好友私有标签（每人一套，互不可见）
CREATE TABLE IF NOT EXISTS friend_tag (
    user_id    TEXT NOT NULL,
    friend_id  TEXT NOT NULL,
    tag        TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, friend_id, tag)
);

-- G02 新增：群可见性与解散标记；G02-09 补 frozen_at（管理端冻结，可解冻）。
CREATE TABLE IF NOT EXISTS group_meta (
    group_id     TEXT PRIMARY KEY,
    visibility   TEXT NOT NULL DEFAULT 'public',
    dissolved_at INTEGER,
    dissolved_by TEXT NOT NULL DEFAULT '',
    frozen_at    INTEGER
);

-- G02 新增：关系写操作审计（谁在什么时候动了哪条关系）
CREATE TABLE IF NOT EXISTS relations_audit (
    seq        INTEGER PRIMARY KEY AUTOINCREMENT,
    actor      TEXT NOT NULL,
    subject    TEXT NOT NULL,
    kind       TEXT NOT NULL,
    at         INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ra_actor ON relations_audit(actor, seq);

-- G02 新增（借 Tinode AccessMode）：一对关系的两个 mode，方向各存一份。
-- 对应上游 subs.ModeWant / subs.ModeGiven。空串 = UNSET = 没说过 = 走类目默认值，
-- 'N' = 明确拒绝——两者在 friend.rs 的读取路径上是两条不同的分支。
CREATE TABLE IF NOT EXISTS friend_acs (
    user_id    TEXT NOT NULL,
    peer_id    TEXT NOT NULL,
    mode_want  TEXT NOT NULL DEFAULT '',
    mode_given TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, peer_id)
);
-- 隐私规则：我对"已有关系者/陌生人"各给一把默认位（上游 types.DefaultAccess）。
CREATE TABLE IF NOT EXISTS friend_policy (
    user_id     TEXT PRIMARY KEY,
    access_auth TEXT NOT NULL DEFAULT '',
    access_anon TEXT NOT NULL DEFAULT '',
    updated_at  INTEGER NOT NULL
);
-- 群成员的位（角色之外的更细一格：单独允许某人拉人、只读旁观、免打扰）。
CREATE TABLE IF NOT EXISTS group_member_acs (
    group_id   TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    mode_want  TEXT NOT NULL DEFAULT '',
    mode_given TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (group_id, user_id)
);

-- 方向 3（#571）群管理面规范表：平台已有同名表，这里同列 / 同类型 / 同主键 /
-- 同索引，仅省略外键（规范 schema 不持有 users 表，与既有 groups/group_members
-- 一致）。平台库上 `IF NOT EXISTS` 不重建、不改变 schema_snapshot.txt。
CREATE TABLE IF NOT EXISTS group_announcement (
    group_id   TEXT PRIMARY KEY,
    text       TEXT NOT NULL DEFAULT '',
    media_id   TEXT NOT NULL DEFAULT '',
    pinned_by  TEXT NOT NULL DEFAULT '',
    updated_at INTEGER NOT NULL
);
-- 注销级联标签表（#571 方向 3）：平台 `repo::account::PURGE_DELETES_AFTER_RELATIONS`
-- 开头 14 条 `"relations"` DELETE 面向的 13 张表（`video_follows` 有 user_id /
-- creator 两个方向）。列、类型、NOT NULL、DEFAULT 与主键逐列对齐平台
-- `db/schema.rs` 与 `storage/migrate/core.rs` 的现有 DDL；这里只做测试/新库的
-- 规范形状，故省略指向 users/groups/communities/channels/publishers/articles/
-- stickers/video_posts/moments/statuses 的跨域外键与 channel_role 的 CHECK
-- （这些父表不属于关系域规范 schema，平台库的外键与约束仍由平台 DDL 拥有）。
CREATE TABLE IF NOT EXISTS group_mutes (
    group_id  TEXT NOT NULL,
    user_id   TEXT NOT NULL,
    until_ms  INTEGER NOT NULL,
    PRIMARY KEY (group_id, user_id)
);
CREATE TABLE IF NOT EXISTS group_invites (
    token      TEXT PRIMARY KEY,
    group_id   TEXT NOT NULL,
    created_by TEXT NOT NULL,
    expires_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_gi_group ON group_invites(group_id);
CREATE TABLE IF NOT EXISTS group_join_requests (
    group_id     TEXT NOT NULL,
    user_id      TEXT NOT NULL,
    status       TEXT NOT NULL DEFAULT 'pending',
    requested_at INTEGER NOT NULL,
    PRIMARY KEY (group_id, user_id)
);
CREATE TABLE IF NOT EXISTS group_mentions (
    group_id          TEXT NOT NULL,
    message_id        TEXT NOT NULL,
    sender_id         TEXT NOT NULL,
    mentioned_user_id TEXT NOT NULL,
    created_at        INTEGER NOT NULL,
    PRIMARY KEY (group_id, message_id, mentioned_user_id)
);
CREATE INDEX IF NOT EXISTS idx_gm_mention_user ON group_mentions(mentioned_user_id, created_at);
CREATE TABLE IF NOT EXISTS community_members (
    community_id TEXT NOT NULL,
    user_id      TEXT NOT NULL,
    role         INTEGER NOT NULL DEFAULT 0,
    joined_at    INTEGER NOT NULL,
    PRIMARY KEY (community_id, user_id)
);
CREATE TABLE IF NOT EXISTS channel_role (
    channel_id TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    role       TEXT NOT NULL,
    granted_by TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL,
    PRIMARY KEY (channel_id, user_id)
);
CREATE TABLE IF NOT EXISTS publisher_follows (
    user_id      TEXT NOT NULL,
    publisher_id TEXT NOT NULL,
    read_cursor  INTEGER NOT NULL DEFAULT 0,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (user_id, publisher_id)
);
CREATE TABLE IF NOT EXISTS article_reads (
    user_id    TEXT NOT NULL,
    article_id TEXT NOT NULL,
    read_at    INTEGER NOT NULL,
    PRIMARY KEY (user_id, article_id)
);
CREATE TABLE IF NOT EXISTS article_reactions (
    article_id TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    kind       TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (article_id, user_id, kind)
);
CREATE TABLE IF NOT EXISTS video_follows (
    user_id    TEXT NOT NULL,
    creator    TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, creator)
);
CREATE TABLE IF NOT EXISTS video_likes (
    video_id   TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (video_id, user_id)
);
CREATE TABLE IF NOT EXISTS moment_likes (
    moment_id  TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (moment_id, user_id)
);
CREATE TABLE IF NOT EXISTS status_reactions (
    status_id  TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (status_id, user_id)
);
CREATE TABLE IF NOT EXISTS user_stickers (
    user_id      TEXT NOT NULL,
    sticker_id   TEXT NOT NULL,
    sort_order   INTEGER NOT NULL DEFAULT 0,
    installed_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, sticker_id)
);
-- 陌生人消息请求箱（#571 方向 3）：非好友首条消息落箱，接受后获得单向直发许可。
-- 与平台 db/schema.rs 的 message_requests 列类型/唯一约束/索引语义对齐；
-- 规范层不建指向 users 的外键（本 crate 不拥有用户表）。
CREATE TABLE IF NOT EXISTS message_requests (
    id         TEXT PRIMARY KEY,
    from_uid   TEXT NOT NULL,
    to_uid     TEXT NOT NULL,
    text       TEXT NOT NULL DEFAULT '',
    status     TEXT NOT NULL DEFAULT 'pending',
    created_at INTEGER NOT NULL,
    UNIQUE (from_uid, to_uid, status)
);
CREATE INDEX IF NOT EXISTS idx_mr_to ON message_requests(to_uid, status);

-- 用户设置：是否允许陌生人发起（默认允许；流程本身必须存在）。
CREATE TABLE IF NOT EXISTS user_settings (
    user_id         TEXT PRIMARY KEY,
    allow_strangers INTEGER NOT NULL DEFAULT 1
);
"#;

/// 建表 + 补列（幂等）。
pub fn migrate(conn: &rusqlite::Connection) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    governance::migrate(conn)?;
    // 老库补 `starred` 列（存在才补）。
    ensure_column(conn, "friends", "starred", "INTEGER NOT NULL DEFAULT 0")?;
    // 方向 3（#571）：群管理面平台专属列的规范补列，类型 / 默认值与平台迁移
    // （migrate_groups_admin / migrate_group_members_version）逐字对齐；平台库
    // 已由自身迁移补过，这里是幂等 no-op。
    ensure_column(conn, "groups", "all_muted", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(conn, "groups", "approval", "INTEGER NOT NULL DEFAULT 0")?;
    ensure_column(
        conn,
        "groups",
        "members_version",
        "INTEGER NOT NULL DEFAULT 0",
    )
}

/// 幂等补列：表名/列名/列定义只来自本 crate 的编译期常量，不接受用户输入。
fn ensure_column(conn: &rusqlite::Connection, table: &str, column: &str, decl: &str) -> Result<()> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if !names.iter().any(|name| name == column) {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl};"))?;
    }
    Ok(())
}

/// 记一条关系审计。所有写命令都调它，便于"重复提交"与越权排查。
pub(crate) fn audit(
    conn: &rusqlite::Connection,
    actor: &str,
    subject: &str,
    kind: &str,
    at: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO relations_audit(actor, subject, kind, at) VALUES(?1, ?2, ?3, ?4)",
        rusqlite::params![actor, subject, kind, at],
    )?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod testing {
    use rusqlite::Connection;

    /// 真实 SQLite 内存库：跑真实 DDL 与 SQL。
    pub fn db() -> Connection {
        wxlike_core::test_support::memory_db(|conn| super::migrate(conn).expect("migrate"))
            .expect("in-memory db")
    }
}

#[cfg(test)]
mod quality_tests {
    use super::*;

    #[tokio::test]
    async fn parse_stored_acs_empty_unset_roundtrip_and_corrupt_context() {
        assert_eq!(
            parse_stored_acs("", "friend_acs.mode_want").unwrap(),
            port::Acs::UNSET
        );
        let flags = port::Acs::FULL.to_flags();
        assert_eq!(
            parse_stored_acs(&flags, "friend_acs.mode_want").unwrap(),
            port::Acs::FULL
        );
        let err = parse_stored_acs("@@", "group_member_acs.mode_want").unwrap_err();
        assert!(matches!(
            err,
            RelError::Corrupt("group_member_acs.mode_want")
        ));
    }

    #[tokio::test]
    async fn ensure_column_adds_once_is_idempotent_and_applies_default() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE t (id INTEGER PRIMARY KEY);")
            .unwrap();
        ensure_column(&conn, "t", "note", "TEXT NOT NULL DEFAULT ''").unwrap();
        // 第二次调用不得因列已存在而报错（幂等补列）。
        ensure_column(&conn, "t", "note", "TEXT NOT NULL DEFAULT ''").unwrap();
        let columns: Vec<String> = {
            let mut stmt = conn.prepare("PRAGMA table_info(t)").unwrap();
            stmt.query_map([], |row| row.get::<_, String>(1))
                .unwrap()
                .map(|name| name.unwrap())
                .collect()
        };
        assert!(columns.iter().any(|name| name == "note"));
        conn.execute("INSERT INTO t(id) VALUES (1)", []).unwrap();
        let note: String = conn
            .query_row("SELECT note FROM t WHERE id = 1", [], |row| row.get(0))
            .unwrap();
        assert_eq!(note, "");
    }
}
