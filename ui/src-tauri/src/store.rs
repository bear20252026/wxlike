//! 本地持久化：P2 消息镜像库（LocalStore）与秘密聊天快照（SecretStore）。
//!
//! 按职责拆为子模块（均为 `impl LocalStore` / 同 crate 项，行为与可见性不变）：
//! * [`core_events`]：core 桥事件 journal、游标水位、scope 清理与匿名迁移；
//! * [`messages`]：本地消息 append/分页、消失消息 TTL、会话清单；
//! * [`secret`]：秘密聊天 `SecretStore` 与 `write_private`。
//!
//! 备份版本语义见 [`store_migrate`] 与 `core_bridge/storage.inc`。

use super::*;

/// 版本化迁移（user_version 1→2：历史重复行去重 + 部分唯一索引 + 迁移前备份）。
mod store_migrate;
// 备份校验/导入（core_bridge/storage.inc）经 `crate::store::check_backup_schema_version`
// 使用迁移版本区间判定；SCHEMA_VERSION/MIN_IMPORT_SCHEMA_VERSION 由 store_migrate 内部使用。
pub(crate) use store_migrate::check_backup_schema_version;

mod core_events;
mod messages;
mod secret;
// SecretStore / write_private 原定义在本文件，拆分后经此再导出，
// 使 `pub(crate) use store::*`（lib.rs）与 `crate::store::write_private` 路径不变。
pub(crate) use secret::{write_private, SecretStore};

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

    // ---- core 桥（G01-02）的本地键值（core_kv） ---------------------------------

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
        let mut conn = self.lock();
        conn.execute("DELETE FROM core_kv WHERE key = ?1", rusqlite::params![key])?;
        // 敏感键（auth_token / lock_passcode_sha 等）删除后，先把 WAL 帧截断回主库，
        // 再 VACUUM 重建文件抹掉空闲页，最后再截断一次 WAL，确保明文不残留在
        // -wal / 主库空闲页（issue #653 问题3）。两条 PRAGMA 均在自动提交模式下执行
        // （未开显式事务，VACUUM 不能在事务内运行）；错误经 ? 上抛，不静默吞掉。
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        conn.execute_batch("VACUUM;")?;
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

}

#[cfg(test)]
mod issue653_kv_delete_wal_purge {
    //! issue #653 问题3：kv_delete 删敏感行后必须 checkpoint(TRUNCATE)+VACUUM，
    //! 明文不得残留在 -wal / 主库空闲页。用真实 rusqlite + 临时文件验证。
    use super::*;

    fn unique_db(tag: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "wxlike-653-kv-{}-{}-{}.db",
            tag,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos())
        ));
        p
    }

    fn remove_quiet(path: &std::path::Path) {
        if let Err(e) = std::fs::remove_file(path) {
            if e.kind() != std::io::ErrorKind::NotFound {
                eprintln!("[issue653 test] 删除临时文件 {} 失败：{e}", path.display());
            }
        }
    }

    #[test]
    fn kv_delete_removes_row_and_truncates_wal_bytes() {
        let db = unique_db("delete");
        let secret = "auth-token-653-SECRET-PAYLOAD";
        {
            let store = LocalStore::open(&db).expect("open store");
            store.kv_put("auth_token", secret).expect("put");
            store.kv_delete("auth_token").expect("delete");
            assert_eq!(store.kv_get("auth_token"), None);
        }

        // 重开连接断言行已删。
        let conn = rusqlite::Connection::open(&db).expect("reopen");
        let n: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM core_kv WHERE key = ?1",
                rusqlite::params!["auth_token"],
                |r| r.get(0),
            )
            .expect("count");
        assert_eq!(n, 0);
        drop(conn);

        // 主库与 WAL 字节扫描都不得含明文；WAL 若存在必须被截断为 0。
        for path in [db.clone(), db.with_extension("db-wal")] {
            if path.exists() {
                let bytes = std::fs::read(&path).expect("read db file");
                let text = String::from_utf8_lossy(&bytes);
                assert!(
                    !text.contains(secret),
                    "{} 残留已删敏感明文",
                    path.display()
                );
            }
        }
        let wal = db.with_extension("db-wal");
        if wal.exists() {
            assert_eq!(
                std::fs::metadata(&wal).expect("wal meta").len(),
                0,
                "WAL 必须被 checkpoint(TRUNCATE) 截断为 0"
            );
        }

        remove_quiet(&db);
        remove_quiet(&db.with_extension("db-wal"));
        remove_quiet(&db.with_extension("db-shm"));
    }
}
