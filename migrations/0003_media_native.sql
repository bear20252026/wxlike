-- #683 Stage 3A：Media 元数据面独立 PostgreSQL schema（`media`）。
--
-- 权威边界：
--   1. 本文件是 `schema/proposals/G04/0001_media.sql`（SQLite 测试/fixture schema）
--      的 PG 类型忠实翻译（INTEGER→BIGINT、TEXT 保留）；生产运行时由
--      `wxlike-media` 通过主进程共享的唯一 `sqlx::PgPool` 直连 `media` schema，
--      不建 public 兼容视图、不保留 M012 旧 platform 媒体表/触发器。
--   2. 全部 IF NOT EXISTS / CREATE OR REPLACE，可重入；不执行 DROP。
--   3. 属主判定与短期签名 URL 语义由 `wxlike-media` 应用层保持：digest 不授予
--      读取权限；下载必须先过 owner / media_ref audience 与 HMAC 签名校验。

CREATE SCHEMA IF NOT EXISTS media;

CREATE TABLE IF NOT EXISTS media.media_object (
    object_id    TEXT PRIMARY KEY,
    owner        TEXT NOT NULL,
    size         BIGINT NOT NULL CHECK (size >= 0),
    digest       TEXT NOT NULL,
    mime         TEXT NOT NULL,
    status       TEXT NOT NULL CHECK (status IN ('ready', 'deleted')),
    access_epoch BIGINT NOT NULL DEFAULT 0,
    created_at   BIGINT NOT NULL,
    deleted_at   BIGINT
);
CREATE INDEX IF NOT EXISTS idx_media_object_owner
    ON media.media_object(owner, created_at DESC);

CREATE TABLE IF NOT EXISTS media.media_ref (
    ref_id     TEXT PRIMARY KEY,
    object_id  TEXT NOT NULL REFERENCES media.media_object(object_id),
    ref_type   TEXT NOT NULL,
    ref_id_ext TEXT NOT NULL,
    owner      TEXT NOT NULL,
    audience   TEXT NOT NULL,
    purpose    TEXT NOT NULL,
    created_at BIGINT NOT NULL,
    deleted_at BIGINT
);
CREATE INDEX IF NOT EXISTS idx_media_ref_object
    ON media.media_ref(object_id, deleted_at);
CREATE UNIQUE INDEX IF NOT EXISTS uq_media_ref_logical
    ON media.media_ref(ref_type, ref_id_ext, object_id, audience)
    WHERE deleted_at IS NULL;

CREATE TABLE IF NOT EXISTS media.media_upload (
    upload_id       TEXT PRIMARY KEY,
    owner           TEXT NOT NULL,
    purpose         TEXT NOT NULL,
    name            TEXT NOT NULL,
    mime            TEXT NOT NULL,
    declared_size   BIGINT NOT NULL CHECK (declared_size >= 0),
    declared_digest TEXT NOT NULL DEFAULT '',
    "offset"        BIGINT NOT NULL DEFAULT 0,
    chunk_size      BIGINT NOT NULL,
    status          TEXT NOT NULL CHECK (status IN ('open', 'completed', 'canceled', 'expired')),
    object_id       TEXT,
    expires_at      BIGINT NOT NULL,
    created_at      BIGINT NOT NULL,
    updated_at      BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_media_upload_owner
    ON media.media_upload(owner, status);
CREATE INDEX IF NOT EXISTS idx_media_upload_expiry
    ON media.media_upload(status, expires_at);

CREATE TABLE IF NOT EXISTS media.media_upload_chunk (
    upload_id   TEXT NOT NULL REFERENCES media.media_upload(upload_id) ON DELETE CASCADE,
    chunk_off   BIGINT NOT NULL,
    len         BIGINT NOT NULL,
    digest      TEXT NOT NULL,
    received_at BIGINT NOT NULL,
    PRIMARY KEY (upload_id, chunk_off)
);

CREATE TABLE IF NOT EXISTS media.media_file (
    file_id    TEXT PRIMARY KEY,
    object_id  TEXT NOT NULL REFERENCES media.media_object(object_id),
    owner      TEXT NOT NULL,
    name       TEXT NOT NULL,
    folder     TEXT NOT NULL DEFAULT '',
    category   TEXT NOT NULL,
    size       BIGINT NOT NULL,
    trashed_at BIGINT,
    created_at BIGINT NOT NULL,
    updated_at BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_media_file_owner
    ON media.media_file(owner, trashed_at, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_media_file_object
    ON media.media_file(object_id, trashed_at);

CREATE TABLE IF NOT EXISTS media.media_share (
    share_id   TEXT PRIMARY KEY,
    token_hash TEXT NOT NULL UNIQUE,
    object_id  TEXT NOT NULL REFERENCES media.media_object(object_id),
    owner      TEXT NOT NULL,
    audience   TEXT NOT NULL,
    expires_at BIGINT NOT NULL,
    revoked_at BIGINT,
    created_at BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_media_share_object
    ON media.media_share(object_id, revoked_at);

CREATE TABLE IF NOT EXISTS media.media_job (
    job_id        TEXT PRIMARY KEY,
    owner         TEXT NOT NULL,
    object_id     TEXT NOT NULL REFERENCES media.media_object(object_id),
    preset        TEXT NOT NULL,
    state         TEXT NOT NULL CHECK (state IN ('pending', 'running', 'succeeded', 'failed', 'canceled')),
    attempts      BIGINT NOT NULL DEFAULT 0,
    next_retry_at BIGINT NOT NULL,
    budget        TEXT NOT NULL,
    outputs       TEXT NOT NULL DEFAULT '[]',
    error         TEXT,
    created_at    BIGINT NOT NULL,
    updated_at    BIGINT NOT NULL,
    UNIQUE (object_id, preset)
);
CREATE INDEX IF NOT EXISTS idx_media_job_due
    ON media.media_job(state, next_retry_at);
CREATE INDEX IF NOT EXISTS idx_media_job_owner
    ON media.media_job(owner, created_at DESC);

CREATE TABLE IF NOT EXISTS media.media_backup (
    backup_id      TEXT PRIMARY KEY,
    owner          TEXT NOT NULL,
    state          TEXT NOT NULL,
    manifest       TEXT NOT NULL,
    package_path   TEXT NOT NULL,
    package_digest TEXT NOT NULL,
    created_at     BIGINT NOT NULL,
    updated_at     BIGINT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_media_backup_owner
    ON media.media_backup(owner, created_at DESC);

CREATE TABLE IF NOT EXISTS media.media_backup_entry (
    backup_id  TEXT NOT NULL REFERENCES media.media_backup(backup_id) ON DELETE CASCADE,
    entry_idx  BIGINT NOT NULL,
    object_id  TEXT NOT NULL,
    digest     TEXT NOT NULL,
    size       BIGINT NOT NULL,
    imported   BIGINT NOT NULL DEFAULT 0,
    PRIMARY KEY (backup_id, entry_idx)
);
