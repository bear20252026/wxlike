//! 消息信箱存储：SQLite 连接、schema、打开/升级与共享连接守卫；
//! 具体方法按职责分在 [`mailbox`]（时间线/撤回/游标）与 [`members`]（成员同步），
//! 事务内共享原语在 [`tx`]。

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use rusqlite::Connection;

use super::model::{OwnerType, Result};

mod mailbox;
mod members;
pub(super) mod tx;

pub use mailbox::AppendWithMetaInput;

/// 同步 SQLite 信箱仓储。
///
/// 内部连接包在 [`Arc`] 里：`Clone` 只廉价复制句柄（共享同一条连接与同一把
/// 互斥锁），供异步端口适配器把 owned 副本移入 `tokio::task::spawn_blocking`
/// 的 `'static` 闭包；`MessageStore` 本身仍是 `Send + Sync`。
#[derive(Clone)]
pub struct MessageStore {
    conn: Arc<Mutex<Connection>>,
}

const SCHEMA_SQL: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA busy_timeout = 5000;

-- 单点原子序列号：每属主一行，分配即 UPDATE … RETURNING
CREATE TABLE IF NOT EXISTS owner_seq (
    owner_type TEXT NOT NULL,
    owner_id   TEXT NOT NULL,
    seq        INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (owner_type, owner_id)
);

-- normal 通道时间线（唯一占 seq 的表）
CREATE TABLE IF NOT EXISTS mailbox (
    owner_type TEXT NOT NULL,
    owner_id   TEXT NOT NULL,
    seq        INTEGER NOT NULL,
    msg_id     TEXT NOT NULL,
    sender     TEXT NOT NULL,
    type_id    TEXT NOT NULL,
    payload    TEXT NOT NULL DEFAULT '',
    sent_at_ms INTEGER NOT NULL,
    withdrawn  INTEGER NOT NULL DEFAULT 0,
    -- G03-01: submit metadata travels with the timeline row so a
    -- retry, edit or recall never needs a second source of truth.
    sender_device TEXT NOT NULL DEFAULT '',
    body_kind     TEXT NOT NULL DEFAULT 'plain',
    edit_version  INTEGER NOT NULL DEFAULT 0,
    recalled_at_ms INTEGER,
    forward_of    TEXT,
    PRIMARY KEY (owner_type, owner_id, seq)
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_mailbox_msgid ON mailbox(msg_id);
CREATE INDEX IF NOT EXISTS idx_mailbox_owner ON mailbox(owner_type, owner_id, seq);

-- 已读游标：公共信箱 + 个人进度，未读数是差值不是计数器
CREATE TABLE IF NOT EXISTS read_cursor (
    owner_type  TEXT NOT NULL,
    owner_id    TEXT NOT NULL,
    user_id     TEXT NOT NULL,
    last_ack_seq INTEGER NOT NULL DEFAULT 0,
    updated_at  INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (owner_type, owner_id, user_id)
);

-- 消息个人状态：只对自己生效
CREATE TABLE IF NOT EXISTS msg_user_state (
    owner_type TEXT NOT NULL,
    owner_id   TEXT NOT NULL,
    seq        INTEGER NOT NULL,
    user_id    TEXT NOT NULL,
    state_type TEXT NOT NULL,
    PRIMARY KEY (owner_type, owner_id, seq, user_id, state_type)
);

-- 信箱变更事件：撤回/批量撤回/编辑态，按 version 增量同步
CREATE TABLE IF NOT EXISTS mailbox_change (
    owner_type TEXT NOT NULL,
    owner_id   TEXT NOT NULL,
    version    INTEGER NOT NULL,
    msg_id     TEXT NOT NULL,
    kind       TEXT NOT NULL,
    actor      TEXT NOT NULL,
    at_ms      INTEGER NOT NULL,
    PRIMARY KEY (owner_type, owner_id, version)
);

-- ephemeral 通道：卡片状态回写（不进时间线，不占序列号）
CREATE TABLE IF NOT EXISTS ephemeral (
    rowid_hint    INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_type    TEXT NOT NULL,
    owner_id      TEXT NOT NULL,
    msg_id        TEXT NOT NULL,
    target_msg_id TEXT NOT NULL DEFAULT '',
    type_id       TEXT NOT NULL,
    payload       TEXT NOT NULL DEFAULT '',
    sent_at_ms    INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_ephemeral_owner ON ephemeral(owner_type, owner_id, rowid_hint);

-- sync-service：成员变更日志（version 单调，五层差分的增量源）
CREATE TABLE IF NOT EXISTS member_log (
    owner_type TEXT NOT NULL,
    owner_id   TEXT NOT NULL,
    version    INTEGER NOT NULL,
    kind       TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    payload    TEXT NOT NULL DEFAULT '',
    at_ms      INTEGER NOT NULL,
    PRIMARY KEY (owner_type, owner_id, version)
);

-- 成员快照：全量兜底与懒加载分页的真相源
CREATE TABLE IF NOT EXISTS member_snapshot (
    owner_type TEXT NOT NULL,
    owner_id   TEXT NOT NULL,
    user_id    TEXT NOT NULL,
    PRIMARY KEY (owner_type, owner_id, user_id)
);

-- 提交幂等账（G03 提交卡）。唯一键是 (sender_device, idempotency_key)，
-- 与消息、seq、投递任务在同一个 SQLite 事务里写入。
CREATE TABLE IF NOT EXISTS message_submit (
    sender_device   TEXT NOT NULL,
    idempotency_key TEXT NOT NULL,
    conv_id         TEXT NOT NULL,
    msg_id          TEXT NOT NULL UNIQUE,
    seq             INTEGER NOT NULL,
    payload_hash    TEXT NOT NULL DEFAULT '',
    created_at      INTEGER NOT NULL,
    PRIMARY KEY (sender_device, idempotency_key)
);

-- 每消息×每设备的投递任务（G03 投递卡）。socket 写成功不删唯一副本，
-- 只有客户端持久化后的 stored ack 才把 state 推到 stored。
CREATE TABLE IF NOT EXISTS delivery_task (
    msg_id         TEXT NOT NULL,
    target_user    TEXT NOT NULL,
    target_device  TEXT NOT NULL DEFAULT '*',
    state          TEXT NOT NULL DEFAULT 'pending',
    lease_owner    TEXT,
    lease_until    INTEGER NOT NULL DEFAULT 0,
    attempts       INTEGER NOT NULL DEFAULT 0,
    next_at        INTEGER NOT NULL DEFAULT 0,
    joined_seq     INTEGER NOT NULL DEFAULT 0,
    left_seq       INTEGER,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL,
    PRIMARY KEY (msg_id, target_user, target_device)
);
CREATE INDEX IF NOT EXISTS idx_delivery_ready
    ON delivery_task(state, next_at, lease_until);
CREATE INDEX IF NOT EXISTS idx_delivery_device
    ON delivery_task(target_user, target_device, state);

-- 设备游标与账号游标分离；stored/read 各自单调。
CREATE TABLE IF NOT EXISTS device_cursor (
    device_id    TEXT NOT NULL,
    conv_id      TEXT NOT NULL,
    stored_cursor INTEGER NOT NULL DEFAULT 0,
    read_cursor   INTEGER NOT NULL DEFAULT 0,
    version       INTEGER NOT NULL DEFAULT 0,
    updated_at    INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (device_id, conv_id)
);

-- 会话投影表（G03 会话卡）。keyset 分页只读这张表，不 OFFSET 扫信箱。
CREATE TABLE IF NOT EXISTS conversation_projection (
    conv_id      TEXT PRIMARY KEY,
    owner_type   TEXT NOT NULL,
    last_seq     INTEGER NOT NULL DEFAULT 0,
    last_at_ms   INTEGER NOT NULL DEFAULT 0,
    last_sender  TEXT NOT NULL DEFAULT '',
    last_type    TEXT NOT NULL DEFAULT '',
    preview      TEXT NOT NULL DEFAULT '',
    member_count INTEGER NOT NULL DEFAULT 0,
    deleted      INTEGER NOT NULL DEFAULT 0,
    last_withdrawn INTEGER NOT NULL DEFAULT 0,
    updated_at   INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_conv_projection_page
    ON conversation_projection(last_at_ms DESC, conv_id DESC);

-- 置顶/静音/归档是用户跨端偏好，不是设备本地状态。
CREATE TABLE IF NOT EXISTS conversation_pref (
    user_id    TEXT NOT NULL,
    conv_id    TEXT NOT NULL,
    pinned     INTEGER NOT NULL DEFAULT 0,
    muted      INTEGER NOT NULL DEFAULT 0,
    archived   INTEGER NOT NULL DEFAULT 0,
    hidden     INTEGER NOT NULL DEFAULT 0,
    version    INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, conv_id)
);

-- 清空本地历史只影响本人视图；与删除全端历史是两条命令。
CREATE TABLE IF NOT EXISTS conversation_clear (
    user_id   TEXT NOT NULL,
    conv_id   TEXT NOT NULL,
    cleared_before_seq INTEGER NOT NULL DEFAULT 0,
    updated_at INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (user_id, conv_id)
);

-- 会话删除/清空产生的域事件，供搜索与附件引用异步收口。
CREATE TABLE IF NOT EXISTS conversation_event (
    id      INTEGER PRIMARY KEY AUTOINCREMENT,
    actor   TEXT NOT NULL,
    conv_id TEXT NOT NULL,
    kind    TEXT NOT NULL,
    payload TEXT NOT NULL DEFAULT '',
    at_ms   INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_conversation_event_conv
    ON conversation_event(conv_id, id);

-- 推送 token 归设备，可轮换、可撤销。epoch 是让撤销"落地"的
-- 那一列：撤销把 epoch 前移，任何仍带旧 epoch 的投递一律拒绝。
CREATE TABLE IF NOT EXISTS push_device (
    device_id    TEXT PRIMARY KEY,
    user_id      TEXT NOT NULL,
    platform     TEXT NOT NULL,
    token        TEXT NOT NULL,
    epoch        INTEGER NOT NULL DEFAULT 1,
    revoked      INTEGER NOT NULL DEFAULT 0,
    created_ms   INTEGER NOT NULL,
    last_seen_ms INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_push_user
    ON push_device(user_id, revoked);

-- ===========================================================================
-- 桌面端本地历史库（G03 桌面三块之一：本地历史）。
-- 与服务端读扩散信箱 mailbox 分开：mailbox 是服务端域投影（G03-01/02/03），
-- 这组表是**本机离线可读**的消息副本，按 msg_id 全局唯一去重，在线增量合并
-- 用 INSERT OR IGNORE，事件 journal/持久游标负责补发，这里不重复补发。
-- ===========================================================================
CREATE TABLE IF NOT EXISTS local_history_message (
    id             INTEGER PRIMARY KEY AUTOINCREMENT,
    conv_id        TEXT NOT NULL,
    msg_id         TEXT NOT NULL UNIQUE,
    seq            INTEGER NOT NULL DEFAULT 0,
    sender         TEXT NOT NULL DEFAULT '',
    kind           TEXT NOT NULL DEFAULT '',
    text           TEXT NOT NULL DEFAULT '',
    media_id       TEXT NOT NULL DEFAULT '',
    payload        TEXT NOT NULL DEFAULT '',
    quote_of       TEXT NOT NULL DEFAULT '',
    sent_at_ms     INTEGER NOT NULL DEFAULT 0,
    received_at_ms INTEGER NOT NULL DEFAULT 0,
    source         TEXT NOT NULL DEFAULT 'sync'
);
CREATE INDEX IF NOT EXISTS idx_lhm_conv_seq
    ON local_history_message(conv_id, seq DESC);
CREATE INDEX IF NOT EXISTS idx_lhm_conv_time
    ON local_history_message(conv_id, sent_at_ms DESC);
CREATE INDEX IF NOT EXISTS idx_lhm_conv_kind
    ON local_history_message(conv_id, kind);

-- 每会话本地同步水位：与 core_bridge 事件 journal/持久游标分工——
-- 后者管事件流补发，这里管"已合并到本地历史的最大服务端 seq"，
-- 重复合并靠 msg_id UNIQUE + 本水位单调，不重复插入。
CREATE TABLE IF NOT EXISTS local_history_cursor (
    conv_id        TEXT PRIMARY KEY,
    last_sync_seq  INTEGER NOT NULL DEFAULT 0,
    last_sync_at_ms INTEGER NOT NULL DEFAULT 0,
    updated_at     INTEGER NOT NULL DEFAULT 0
);

-- 本地历史保留策略：conv_id='*' 是全局默认；0 表示该维度不限。
CREATE TABLE IF NOT EXISTS local_history_retention (
    conv_id        TEXT PRIMARY KEY,
    retention_days INTEGER NOT NULL DEFAULT 0,
    max_messages   INTEGER NOT NULL DEFAULT 0,
    updated_at     INTEGER NOT NULL DEFAULT 0
);

-- ===========================================================================
-- 会话管理（G03 桌面三块之二）：本地删除可恢复窗口 + 手动未读标记。
-- 置顶/免打扰/归档复用 conversation_pref（跨端偏好，G03-03）；
-- 本地删除（只影响本机列表、消息仍在服务端）与全端删除
-- （delete_conversation，软删投影 + 域事件）是两条命令、两张表。
-- ===========================================================================
CREATE TABLE IF NOT EXISTS session_local_delete (
    user_id        TEXT NOT NULL,
    conv_id        TEXT NOT NULL,
    status         TEXT NOT NULL DEFAULT 'deleted',
    deleted_at_ms  INTEGER NOT NULL,
    recover_until_ms INTEGER NOT NULL,
    restored_at_ms INTEGER,
    PRIMARY KEY (user_id, conv_id)
);
CREATE INDEX IF NOT EXISTS idx_sld_recover
    ON session_local_delete(status, recover_until_ms);

-- 手动"标记未读"是本机视图状态，不回写共享 read_cursor（避免跨设备回退）。
-- manual_unread_seq = 标记时的已读边界；未读 = max(派生未读, last_seq - 该边界)。
CREATE TABLE IF NOT EXISTS session_unread_flag (
    user_id           TEXT NOT NULL,
    conv_id           TEXT NOT NULL,
    manual_unread_seq INTEGER NOT NULL DEFAULT 0,
    marked_at_ms      INTEGER NOT NULL,
    PRIMARY KEY (user_id, conv_id)
);
"#;

/// 持久化打开时先把父目录建出来（`:memory:` 走不到这里）。
fn ensure_parent_dir(path: &str) -> Result<()> {
    let Some(dir) = std::path::Path::new(path).parent() else {
        return Ok(());
    };
    if dir.as_os_str().is_empty() {
        return Ok(());
    }
    std::fs::create_dir_all(dir)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    Ok(())
}

impl MessageStore {
    /// `None` opens in-memory (tests / demos); a path persists to disk.
    pub fn open(path: Option<&str>) -> Result<Self> {
        let conn = match path {
            Some(p) => {
                ensure_parent_dir(p)?;
                Connection::open(p)?
            }
            None => Connection::open_in_memory()?,
        };
        conn.execute_batch(SCHEMA_SQL)?;
        let store = Self {
            conn: Arc::new(Mutex::new(conn)),
        };
        store.add_missing_columns()?;
        Ok(store)
    }

    /// Older files predate the G03 columns; `CREATE TABLE IF NOT EXISTS` does
    /// not add columns to an existing table, so upgrade in place.
    fn add_missing_columns(&self) -> Result<()> {
        let c = self.c();
        let mut have = Vec::new();
        {
            let mut stmt = c.prepare("PRAGMA table_info(mailbox)")?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
            for name in rows {
                have.push(name?);
            }
        }
        for (col, ddl) in [
            ("sender_device", "TEXT NOT NULL DEFAULT ''"),
            ("body_kind", "TEXT NOT NULL DEFAULT 'plain'"),
            ("edit_version", "INTEGER NOT NULL DEFAULT 0"),
            ("recalled_at_ms", "INTEGER"),
            ("forward_of", "TEXT"),
        ] {
            if !have.iter().any(|name| name == col) {
                c.execute_batch(&format!("ALTER TABLE mailbox ADD COLUMN {col} {ddl};"))?;
            }
        }
        Ok(())
    }

    pub(super) fn c(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn owner_pair<'a>(&self, owner: (OwnerType, &'a str)) -> Result<(&'static str, &'a str)> {
        Ok((owner.0.as_str(), owner.1))
    }
}
