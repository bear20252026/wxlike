//! content-v1 SQLite schema（真实约束：唯一索引、外键、事务内计数）。
//!
//! 迁移草稿与回滚兼容说明见 `docs/plan/content.md`「数据库迁移」一节；
//! 服务端挂载层注册时由 G00 统一编号进 `schema/proposals/G05/content.sql`。

use rusqlite::Connection;

use crate::error::Result;

const SCHEMA: &str = r#"
-- 朋友圈
CREATE TABLE IF NOT EXISTS moments (
    id              TEXT PRIMARY KEY,
    author_id       TEXT NOT NULL,
    text            TEXT NOT NULL DEFAULT '',
    visibility      TEXT NOT NULL DEFAULT 'public',
    audience_group  TEXT NOT NULL DEFAULT '',
    media_ids       TEXT NOT NULL DEFAULT '[]',
    state           TEXT NOT NULL DEFAULT 'active',
    like_count      INTEGER NOT NULL DEFAULT 0,
    comment_count   INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    deleted_at      INTEGER
);
CREATE INDEX IF NOT EXISTS idx_moments_author ON moments(author_id, state, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_moments_feed ON moments(state, created_at DESC);

CREATE TABLE IF NOT EXISTS moment_likes (
    moment_id   TEXT NOT NULL,
    user_id     TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (moment_id, user_id)
);

CREATE TABLE IF NOT EXISTS moment_comments (
    id              TEXT PRIMARY KEY,
    moment_id       TEXT NOT NULL,
    author_id       TEXT NOT NULL,
    parent_id       TEXT NOT NULL DEFAULT '',
    depth           INTEGER NOT NULL DEFAULT 0,
    text            TEXT NOT NULL,
    state           TEXT NOT NULL DEFAULT 'active',
    created_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_moment_comments ON moment_comments(moment_id, state, created_at);

CREATE TABLE IF NOT EXISTS moment_drafts (
    id              TEXT PRIMARY KEY,
    author_id       TEXT NOT NULL,
    text            TEXT NOT NULL DEFAULT '',
    visibility      TEXT NOT NULL DEFAULT 'public',
    audience_group  TEXT NOT NULL DEFAULT '',
    media_ids       TEXT NOT NULL DEFAULT '[]',
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_moment_drafts_author ON moment_drafts(author_id, updated_at DESC);

-- 媒体引用（删帖联动更新）
CREATE TABLE IF NOT EXISTS content_media_refs (
    id          TEXT PRIMARY KEY,
    owner_id    TEXT NOT NULL,
    media_id    TEXT NOT NULL,
    kind        TEXT NOT NULL,
    ref_id      TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    UNIQUE(kind, ref_id, media_id)
);
CREATE INDEX IF NOT EXISTS idx_media_refs_media ON content_media_refs(media_id);

-- 公众号 / 文章
CREATE TABLE IF NOT EXISTS publishers (
    id          TEXT PRIMARY KEY,
    owner_id    TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL,
    bio         TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS articles (
    id              TEXT PRIMARY KEY,
    publisher_id    TEXT NOT NULL,
    author_id       TEXT NOT NULL,
    title           TEXT NOT NULL DEFAULT '',
    doc_json        TEXT NOT NULL DEFAULT '{}',
    body_html       TEXT NOT NULL DEFAULT '',
    state           TEXT NOT NULL DEFAULT 'draft',
    version         INTEGER NOT NULL DEFAULT 1,
    seq             INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    published_at    INTEGER
);
CREATE INDEX IF NOT EXISTS idx_articles_publisher ON articles(publisher_id, state, seq DESC);
CREATE INDEX IF NOT EXISTS idx_articles_published ON articles(state, published_at DESC);

CREATE TABLE IF NOT EXISTS article_versions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    article_id  TEXT NOT NULL,
    version     INTEGER NOT NULL,
    title       TEXT NOT NULL DEFAULT '',
    doc_json    TEXT NOT NULL DEFAULT '{}',
    body_html   TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    UNIQUE(article_id, version)
);

CREATE TABLE IF NOT EXISTS publisher_follows (
    publisher_id TEXT NOT NULL,
    user_id      TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    PRIMARY KEY (publisher_id, user_id)
);

CREATE TABLE IF NOT EXISTS article_reads (
    article_id  TEXT NOT NULL,
    user_id     TEXT NOT NULL,
    read_at     INTEGER NOT NULL,
    PRIMARY KEY (article_id, user_id)
);

CREATE TABLE IF NOT EXISTS publisher_read_cursors (
    publisher_id TEXT NOT NULL,
    user_id      TEXT NOT NULL,
    last_seq     INTEGER NOT NULL DEFAULT 0,
    updated_at   INTEGER NOT NULL,
    PRIMARY KEY (publisher_id, user_id)
);

CREATE TABLE IF NOT EXISTS article_reactions (
    article_id  TEXT NOT NULL,
    user_id     TEXT NOT NULL,
    kind        TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (article_id, user_id, kind)
);

-- 视频号
CREATE TABLE IF NOT EXISTS video_posts (
    id              TEXT PRIMARY KEY,
    author_id       TEXT NOT NULL,
    media_id        TEXT NOT NULL,
    caption         TEXT NOT NULL DEFAULT '',
    state           TEXT NOT NULL DEFAULT 'published',
    play_url        TEXT NOT NULL DEFAULT '',
    duration_ms     INTEGER NOT NULL DEFAULT 0,
    like_count      INTEGER NOT NULL DEFAULT 0,
    comment_count   INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    published_at    INTEGER NOT NULL,
    UNIQUE(author_id, media_id)
);
CREATE INDEX IF NOT EXISTS idx_videos_feed ON video_posts(state, published_at DESC);
CREATE TABLE IF NOT EXISTS video_likes (
    video_id TEXT NOT NULL, user_id TEXT NOT NULL, created_at INTEGER NOT NULL,
    PRIMARY KEY (video_id, user_id)
);
CREATE TABLE IF NOT EXISTS video_comments (
    id TEXT PRIMARY KEY, video_id TEXT NOT NULL, author_id TEXT NOT NULL,
    parent_id TEXT NOT NULL DEFAULT '', depth INTEGER NOT NULL DEFAULT 0,
    text TEXT NOT NULL, state TEXT NOT NULL DEFAULT 'active', created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_video_comments ON video_comments(video_id, state, created_at);
CREATE TABLE IF NOT EXISTS video_follows (
    creator_id TEXT NOT NULL, user_id TEXT NOT NULL, created_at INTEGER NOT NULL,
    PRIMARY KEY (creator_id, user_id)
);

-- 状态
CREATE TABLE IF NOT EXISTS statuses (
    id                  TEXT PRIMARY KEY,
    owner_id            TEXT NOT NULL,
    kind                TEXT NOT NULL,
    text                TEXT NOT NULL DEFAULT '',
    media_id            TEXT NOT NULL DEFAULT '',
    audience            TEXT NOT NULL DEFAULT 'friends',
    background_media_id TEXT NOT NULL DEFAULT '',
    version             INTEGER NOT NULL DEFAULT 1,
    state               TEXT NOT NULL DEFAULT 'active',
    created_at          INTEGER NOT NULL,
    expires_at          INTEGER NOT NULL,
    cleared_at          INTEGER
);
CREATE INDEX IF NOT EXISTS idx_statuses_owner ON statuses(owner_id, state, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_statuses_expiry ON statuses(state, expires_at);
CREATE TABLE IF NOT EXISTS status_reactions (
    status_id TEXT NOT NULL, user_id TEXT NOT NULL, created_at INTEGER NOT NULL,
    PRIMARY KEY (status_id, user_id)
);
CREATE TABLE IF NOT EXISTS status_background_drafts (
    id          TEXT PRIMARY KEY,
    owner_id    TEXT NOT NULL,
    media_id    TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    consumed    INTEGER NOT NULL DEFAULT 0
);
-- 状态到期/清除审计（sweep 与手动清除留痕，服务端时间）。
CREATE TABLE IF NOT EXISTS status_audit (
    id          TEXT PRIMARY KEY,
    status_id   TEXT NOT NULL,
    owner_id    TEXT NOT NULL,
    action      TEXT NOT NULL,
    reason      TEXT NOT NULL DEFAULT '',
    at_ms       INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_status_audit_status ON status_audit(status_id, at_ms);

-- 通知收件箱（事务内插入，dedupe 部分唯一索引）
CREATE TABLE IF NOT EXISTS notifications (
    id          TEXT PRIMARY KEY,
    user_id     TEXT NOT NULL,
    seq         INTEGER NOT NULL,
    kind        TEXT NOT NULL,
    actor_id    TEXT NOT NULL DEFAULT '',
    target_kind TEXT NOT NULL DEFAULT '',
    target_id   TEXT NOT NULL DEFAULT '',
    text        TEXT NOT NULL DEFAULT '',
    dedupe_key  TEXT NOT NULL DEFAULT '',
    read_at     INTEGER,
    created_at  INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_notifications_dedupe
    ON notifications(user_id, dedupe_key) WHERE dedupe_key <> '';
CREATE INDEX IF NOT EXISTS idx_notifications_user_seq ON notifications(user_id, seq DESC);

-- 公开内容索引（写同步删同步，与内容同事务；私聊永不进索引）
CREATE TABLE IF NOT EXISTS content_index (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL,
    doc_id      TEXT NOT NULL,
    author_id   TEXT NOT NULL,
    audience    TEXT NOT NULL DEFAULT 'public',
    text        TEXT NOT NULL DEFAULT '',
    created_at  INTEGER NOT NULL,
    UNIQUE(kind, doc_id)
);
CREATE INDEX IF NOT EXISTS idx_content_index_search ON content_index(kind, audience, created_at DESC);
"#;

pub fn open_conn(path: Option<&str>) -> Result<Connection> {
    // #682 PR2.4 B2：支持 `file:<name>?mode=memory&cache=shared` 命名共享内存 URI，
    // 让 Content 与 Favorites 打开同一个内存库（删帖事务可在同一连接上撤收藏），
    // 且不重新引入 g05.db 落盘文件。普通文件路径与 `:memory:` 走原路径。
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
    // 内存共享库（mode=memory / :memory:）不支持 WAL，仅文件库启用 WAL。
    let is_memory = path
        .map(|p| p.contains("mode=memory") || p == ":memory:")
        .unwrap_or(true);
    if !is_memory {
        conn.pragma_update(None, "journal_mode", "WAL")?;
    }
    conn.execute_batch(SCHEMA)?;
    Ok(conn)
}
