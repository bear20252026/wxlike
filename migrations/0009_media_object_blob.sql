-- 0009_media_object_blob.sql
-- 媒体对象字节的 PG 共享落点：与 media 元数据（0003）同库同 schema。
-- 对象仍按 sha256 content-addressed id 存取；多实例 server 共享同一份字节，
-- 不再依赖节点本地目录。字节上限受 PostgreSQL bytea 1 GiB 理论限制与
-- media 域 max_object_bytes 双重约束。
CREATE SCHEMA IF NOT EXISTS media;

CREATE TABLE IF NOT EXISTS media.media_object_blob (
    object_id  TEXT PRIMARY KEY
        CHECK (object_id ~ '^[0-9a-f]{64}$'),
    bytes      BYTEA NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
