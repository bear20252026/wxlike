//! 统一 schema 的 DDL 描述（唯一版本化所有者）。
//!
//! 这里合并三处历史库的全部表：
//!
//! * 原生核心 `client.db`：`outbox` / `events` / `meta` / `cache`；
//! * 移动 FFI `wxlike.db`：`messages` / `conversations` / `meta`；
//! * 桌面 UI `messages.db`：`local_messages` / `secret_ttls` / `core_kv` /
//!   `core_event_journal` / `core_cursor_watermark`。
//!
//! 所有建表/建索引语句均为 `IF NOT EXISTS`，对旧库无损：已有同名列结构的表
//! 原样保留，缺失表被补齐。**注意**：端口发送队列表是 `outbox_records`（key 形状）；
//! FFI/UI 同文件里 outbox_kernel 的任务队列表 `outbox`（task_id 形状）由其自行
//! 建表与管理，本 schema 不创建、不占用 `outbox`。
//! 旧 client.db 的 key 形状 `outbox` 由 [`super::migrate::migrate_outbox_table`]
//! 改名为 `outbox_records`；`outbox_records_due` 索引由
//! [`super::migrate::ensure_outbox_records_index`] 幂等创建。

use wxlike_client_core::ports::store_schema::UNIFIED_SCHEMA_VERSION;

/// 当前统一 schema 版本（写入 `PRAGMA user_version`）。
pub(crate) const SCHEMA_VERSION: i64 = UNIFIED_SCHEMA_VERSION as i64;

/// 桌面 UI v1→v2 迁移的目标版本（去重 + 部分唯一索引）。
pub(crate) const UI_V2_VERSION: i64 = 2;

/// 每次开库都要设置的连接级 PRAGMA（合并三源原语义：WAL/FULL/外键/忙等/安全删除）。
pub(crate) const PRAGMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA synchronous = FULL;
PRAGMA foreign_keys = ON;
PRAGMA busy_timeout = 5000;
PRAGMA secure_delete = ON;
"#;

/// 幂等引导 DDL：补齐统一 schema 的全部表与索引（不做数据变换）。
///
/// 依赖 `events` 表 `conv` 列的 `events_conv_seq` 索引不在此创建——旧版
/// `events` 表可能缺 `conv` 列，需先经 [`super::migrate::migrate_events_conv`]
/// 补列回填后再建索引。
pub(crate) const BOOTSTRAP_SQL: &str = r#"
-- 端口发送队列独立表（key 形状）。outbox_kernel 的任务队列表 `outbox` 不在此创建。
CREATE TABLE IF NOT EXISTS outbox_records (
    key TEXT PRIMARY KEY,
    action TEXT NOT NULL,
    params TEXT NOT NULL,
    attempts INTEGER NOT NULL,
    next_attempt_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    last_error TEXT
);

CREATE TABLE IF NOT EXISTS events (
    event_id TEXT PRIMARY KEY,
    seq INTEGER NOT NULL,
    conv TEXT,
    body TEXT NOT NULL,
    emitted_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS events_seq ON events(seq);

CREATE TABLE IF NOT EXISTS meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS cache (
    key TEXT PRIMARY KEY,
    value BLOB NOT NULL,
    sensitive INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS messages (
    conv_id TEXT NOT NULL,
    msg_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    sender TEXT NOT NULL,
    kind TEXT NOT NULL,
    text TEXT NOT NULL DEFAULT '',
    media_id TEXT NOT NULL DEFAULT '',
    sent_at_ms INTEGER NOT NULL,
    withdrawn INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (conv_id, msg_id)
);
CREATE INDEX IF NOT EXISTS messages_page ON messages(conv_id, seq DESC);

CREATE TABLE IF NOT EXISTS conversations (
    conv_id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    members INTEGER NOT NULL,
    unread INTEGER NOT NULL,
    updated_at_ms INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS local_messages (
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

CREATE TABLE IF NOT EXISTS secret_ttls (
    conv_id TEXT PRIMARY KEY,
    enabled INTEGER NOT NULL DEFAULT 0,
    ttl_ms INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS core_kv (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS core_event_journal (
    scope TEXT NOT NULL,
    stream_id TEXT NOT NULL,
    seq INTEGER NOT NULL,
    event_id TEXT NOT NULL DEFAULT '',
    envelope TEXT NOT NULL,
    created_at_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (scope, stream_id, seq)
);
CREATE INDEX IF NOT EXISTS idx_core_event_journal_time
    ON core_event_journal(scope, stream_id, created_at_ms);

CREATE TABLE IF NOT EXISTS core_cursor_watermark (
    scope TEXT NOT NULL,
    stream_id TEXT NOT NULL,
    epoch TEXT NOT NULL DEFAULT '',
    seq INTEGER NOT NULL DEFAULT 0,
    updated_at_ms INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (scope, stream_id)
);
"#;

/// 桌面 UI 0.5.0 引导批创建的旧非唯一索引（去重后必须删除，避免与部分唯一索引并存）。
#[cfg(test)]
pub(crate) const LEGACY_LOCAL_MESSAGES_INDEX: &str = "idx_local_messages_conv_msg";

/// v1→v2 确定性去重：同 `(conv_id, msg_id)` 组内保留
/// `sent_at_ms` 最大 → `seq` 最大 → `rowid` 最大的一行；空 `msg_id` 草稿不参与。
///
/// 相关子查询为每组选出唯一胜者，外层删除非胜者；归并后每组只剩一行，
/// 子查询命中该行自身，因此二次执行删除 0 行（幂等）。
pub(crate) const DEDUP_LOCAL_MESSAGES_SQL: &str = r#"
DELETE FROM local_messages
WHERE msg_id <> ''
  AND rowid != (
      SELECT t.rowid
      FROM local_messages t
      WHERE t.conv_id = local_messages.conv_id
        AND t.msg_id = local_messages.msg_id
        AND t.msg_id <> ''
      ORDER BY t.sent_at_ms DESC, t.seq DESC, t.rowid DESC
      LIMIT 1
  )
"#;

/// 删除旧非唯一索引（幂等）。
pub(crate) const DROP_LEGACY_LOCAL_MESSAGES_INDEX_SQL: &str =
    "DROP INDEX IF EXISTS idx_local_messages_conv_msg";

/// v2 部分唯一索引：仅对非空 `msg_id` 去重（空 msg_id 的本地草稿/占位行豁免）。
pub(crate) const CREATE_UNIQUE_LOCAL_MESSAGES_INDEX_SQL: &str = r#"
CREATE UNIQUE INDEX IF NOT EXISTS idx_local_messages_conv_msg_uniq
    ON local_messages(conv_id, msg_id)
    WHERE msg_id <> ''
"#;

/// v1→v2 迁移前文件备份后缀（与桌面 UI 历史命名保持一致，便于用户识别）。
pub(crate) const PRE_V2_BACKUP_SUFFIX: &str = ".bak-pre-v2";
