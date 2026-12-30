//! 桌面端秘密聊天快照（`SecretStore`）与 0600 原子写辅助（`write_private`）。
//!
//! 本地消息镜像、core 桥事件 journal、kv/TTL 等持久化统一落在共享核心
//! `wxlike_client_native::SqliteStore`（`client.db`），本模块不再保留第二份
//! 消息库包装层；这里只保留与消息库无关的 E2EE 账户快照文件与私有文件写。

mod secret;

pub(crate) use secret::{write_private, SecretStore};

// 备份校验/导入经 `crate::store::check_backup_schema_version` 使用 client-core
// 共享的统一版本区间判定；v1/v2 旧备份导入后由 SqliteStore 迁移到当前版本。
pub(crate) use wxlike_client_core::ports::store_schema::check_backup_schema_version;

#[cfg(test)]
mod issue653_kv_delete_wal_purge {
    //! issue #653 问题3：kv_delete 删敏感行后必须 checkpoint(TRUNCATE)+VACUUM，
    //! 明文不得残留在 -wal / 主库空闲页。用真实 rusqlite + 临时文件验证。
    use super::*;
    use wxlike_client_native::SqliteStore;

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
            let store = SqliteStore::open(&db).expect("open store");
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
