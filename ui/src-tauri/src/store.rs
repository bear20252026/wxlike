//! 本地持久化：P2 消息镜像库（LocalStore）与秘密聊天快照（SecretStore）。
//!
//! # 统一 schema 所有者
//!
//! #685 起，桌面 `messages.db` 与原生 `client.db`、移动 `wxlike.db` 合并为
//! **唯一版本化 schema**，所有者是 `wxlike_client_native::SqliteStore`
//! （见 `crates/client-native/src/store/`）。本模块不再自建 DDL、不再保留第二份
//! 迁移：`LocalStore::open(path)` 仍打开 `messages.db` 路径，但底层是
//! `Arc<SqliteStore>`，UI 只通过 [`LocalStore::lock`] 在同一连接上执行 DML。
//!
//! 按职责拆为子模块（均为 `impl LocalStore` / 同 crate 项，行为与可见性不变）：
//! * [`core_events`]：core 桥事件 journal、游标水位、scope 清理与匿名迁移；
//! * [`messages`]：本地消息 append/分页、消失消息 TTL、会话清单；
//! * [`secret`]：秘密聊天 `SecretStore` 与 `write_private`（密钥加密另一切片负责）。
//!
//! 备份版本语义见 `wxlike_client_core::ports::store_schema` 与 `core_bridge/storage.inc`。

use std::sync::{Arc, MutexGuard};

use wxlike_client_native::SqliteStore;

use super::*;

mod core_events;
mod messages;
mod secret;
// SecretStore / write_private 原定义在本文件，拆分后经此再导出，
// 使 `pub(crate) use store::*`（lib.rs）与 `crate::store::write_private` 路径不变。
pub(crate) use secret::{write_private, SecretStore};

// 备份校验/导入（core_bridge/storage.inc）经 `crate::store::check_backup_schema_version`
// 使用 client-core 共享的统一版本区间判定；v1/v2 旧备份导入后由 SqliteStore 迁移到当前版本。
pub(crate) use wxlike_client_core::ports::store_schema::check_backup_schema_version;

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
///   当前为 `wxlike_client_core::ports::store_schema::UNIFIED_SCHEMA_VERSION`），
///   不是独立的备份文件格式号；
/// - 导入/校验接受共享常量定义的版本区间：v1/v2 旧备份导入后由 `LocalStore::open`
///   自动迁移到当前统一版本；高于当前版本的未来备份明确拒绝。
pub struct LocalStore {
    /// 统一 schema 存储（唯一连接与迁移所有者）。
    store: Arc<SqliteStore>,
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
    /// 打开（或创建）`messages.db`，统一 schema 由 [`SqliteStore::open`] 引导/迁移。
    ///
    /// # Errors
    /// 目录创建、统一存储打开/迁移失败时返回错误（不吞 DB 错误）。
    pub fn open(path: &std::path::Path) -> anyhow::Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // 桌面 messages.db 同时被 `wxlike_core::outbox::Outbox` 以**另一套 outbox 列
        // 结构**打开（发送队列，本切片不改其逻辑）。先借 core Outbox 的构造器建好它
        // 自己的 `outbox` 表并立即关闭，统一 schema 的 `CREATE TABLE IF NOT EXISTS outbox`
        // 才不会在全新库上先建错形状；长连接由 `AppState::local_open` 另行持有。
        let _core_outbox = wxlike_core::outbox::Outbox::open(Some(&path.to_string_lossy()))?;
        let store = Arc::new(SqliteStore::open(path)?);
        Ok(Self {
            store,
            path: path.to_path_buf(),
        })
    }

    /// 库文件路径（备份/导入用）。
    pub(crate) fn path(&self) -> &std::path::Path {
        &self.path
    }

    /// 取得统一存储的同步连接锁（UI 子模块只在同一连接上执行 DML）。
    pub(crate) fn lock(&self) -> MutexGuard<'_, rusqlite::Connection> {
        self.store.lock_connection()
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
