//! 本地消息库版本化迁移（`PRAGMA user_version`）。
//!
//! 0.6.0 Task 2：`local_messages` 从「应用层 append 去重 + 非唯一索引」升级为
//! 「数据库部分唯一索引 + 可重复执行的确定性去重迁移」。
//!
//! 老库升级与新建库走**同一条路径**：`store.rs` 的引导批只负责 `CREATE TABLE IF
//! NOT EXISTS`，建表后统一调用 [`run_local_migrations`]，按 `user_version` 逐级推进；
//! 每一级在一个事务内完成，重复执行幂等（二次执行删 0 行、索引 `IF NOT EXISTS`）。
//!
//! 去重保留规则（同 `(conv_id, msg_id)` 组内，确定性、可在测试里钉死）：
//! 1. 保留 `sent_at_ms` 最大（发送时间最新）的一条；
//! 2. 时间并列时保留 `seq` 最大；
//! 3. 再并列时保留 `rowid` 最大（最后物理写入）。
//! 其余重复行删除。空 `msg_id`（本地草稿/占位行）不参与去重，也不进唯一索引——
//! 否则多条空 id 草稿会互相冲突，部分唯一索引无法建立。

use std::path::Path;

use rusqlite::{Connection, Transaction};

/// 当前本地库表结构版本（写入 `PRAGMA user_version`）。
///
/// 备份信封的 `schema_version` 字段记录的就是导出时源库的这个版本
/// （见 `core_bridge/storage.inc` 的 `act_backup_create`）；它与加密信封格式
/// `BACKUP_FORMAT`/`BACKUP_VERSION`（外层 JSON + ChaCha20-Poly1305）是两个独立维度。
pub(crate) const SCHEMA_VERSION: i64 = 2;

/// 可导入/校验的最早 DB 结构版本：1 = 0.6.0 版本化迁移之前的旧备份。
/// v1 备份导入后由 `LocalStore::open` → [`run_local_migrations`] 自动升到
/// [`SCHEMA_VERSION`]（确定性去重 + 部分唯一索引）。
pub(crate) const MIN_IMPORT_SCHEMA_VERSION: i64 = 1;

/// 备份信封头 / 解密后 DB 的结构版本是否可被当前客户端校验或导入。
///
/// 接受闭区间 `[MIN_IMPORT_SCHEMA_VERSION, SCHEMA_VERSION]`：
/// - `1`：迁移前旧备份，接受并在导入时跑迁移；
/// - `2`：当前版本；
/// - `> SCHEMA_VERSION`：未来版本，明确拒绝（不静默当成功）；
/// - `< MIN_IMPORT_SCHEMA_VERSION`：过旧/非法，拒绝。
pub(crate) fn check_backup_schema_version(version: i64) -> Result<(), String> {
    if (MIN_IMPORT_SCHEMA_VERSION..=SCHEMA_VERSION).contains(&version) {
        return Ok(());
    }
    if version > SCHEMA_VERSION {
        Err(format!(
            "备份结构版本 {version} 高于当前支持的 {SCHEMA_VERSION}，请升级客户端后再恢复"
        ))
    } else {
        Err(format!(
            "备份结构版本 {version} 过旧或无法识别（当前最早支持 {MIN_IMPORT_SCHEMA_VERSION}）"
        ))
    }
}

/// 迁移前库文件备份后缀（仅在确实升级且备份不存在时创建，绝不覆盖旧备份）。
const PRE_V2_BACKUP_SUFFIX: &str = ".bak-pre-v2";

/// 历史重复行确定性归并。相关子查询为每组选出唯一胜者，外层删除非胜者；
/// 归并后每组只剩一行，子查询命中该行自身，因此二次执行删除 0 行（幂等）。
const DEDUP_DUPLICATE_MESSAGES_SQL: &str = r#"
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

/// 0.5.0 引导批创建的旧非唯一索引必须先下线（同列新索引语义不同，不能并存）。
const DROP_LEGACY_NON_UNIQUE_INDEX_SQL: &str =
    "DROP INDEX IF EXISTS idx_local_messages_conv_msg";

/// 部分唯一索引：只约束有真实 `msg_id` 的消息；空 `msg_id` 的本地草稿/占位行豁免。
const CREATE_UNIQUE_MSG_INDEX_SQL: &str = r#"
CREATE UNIQUE INDEX IF NOT EXISTS idx_local_messages_conv_msg_uniq
    ON local_messages(conv_id, msg_id)
    WHERE msg_id <> ''
"#;

/// 打开库后调用：按 `user_version` 把库推进到 [`SCHEMA_VERSION`]。
/// 版本高于本程序支持时显式报错（不静默降级、不猜结构）。
pub(crate) fn run_local_migrations(conn: &mut Connection, path: &Path) -> anyhow::Result<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if current > SCHEMA_VERSION {
        anyhow::bail!(
            "本地库结构版本 {current} 高于本程序支持的 {SCHEMA_VERSION}，请升级客户端"
        );
    }
    if current >= SCHEMA_VERSION {
        return Ok(());
    }
    // current < SCHEMA_VERSION：v1→v2 的「去重 + 建唯一索引 + 版本推进」全部在
    // migrate_to_v2 的**同一事务**内完成（见 apply_v2_steps）。版本号绝不能在事务外
    // 单独推进，否则中途崩溃会留下「索引已建/版本未推」或「版本已推/数据没去重」的半成品。
    migrate_to_v2(conn, path, current)?;
    Ok(())
}

/// v1 → v2：备份 → 确定性去重 → 下线旧非唯一索引 → 建部分唯一索引 → 推进版本（同事务提交）。
fn migrate_to_v2(conn: &mut Connection, path: &Path, from_version: i64) -> anyhow::Result<()> {
    backup_before_upgrade(conn, path, from_version)?;
    let tx = conn.transaction()?;
    apply_v2_steps(&tx)?;
    tx.commit()?;
    Ok(())
}

/// v1→v2 事务体：确定性去重 → 下线旧非唯一索引 → 建部分唯一索引 → 推进 `user_version`。
///
/// 四步必须在**同一个事务**内、且版本推进紧贴 `commit()` 之前执行，使「数据去重 +
/// 索引 DDL + 版本号」同生共死：任一步失败或事务回滚，`user_version` 不前移、唯一索引
/// 不建一半、去重 DELETE 也一并撤销。rusqlite 0.41（bundled SQLite）下 `PRAGMA user_version`
/// 写的是库头页，属于事务内写操作，可随 `ROLLBACK` 回滚（由本模块单测钉死）。
fn apply_v2_steps(tx: &Transaction<'_>) -> anyhow::Result<()> {
    tx.execute_batch(DEDUP_DUPLICATE_MESSAGES_SQL)?;
    tx.execute_batch(DROP_LEGACY_NON_UNIQUE_INDEX_SQL)?;
    tx.execute_batch(CREATE_UNIQUE_MSG_INDEX_SQL)?;
    tx.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;
    Ok(())
}

/// 升级前把主库文件复制一份：先 `wal_checkpoint(TRUNCATE)` 让 WAL 落盘，
/// 再复制主文件，保证备份是一致快照。全新空库（user_version=0 且无消息行）不备份；
/// 已有备份文件时不覆盖（保留最早的升级前现场）。
fn backup_before_upgrade(
    conn: &Connection,
    path: &Path,
    from_version: i64,
) -> anyhow::Result<()> {
    if !path.is_file() {
        return Ok(());
    }
    let table_exists: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'local_messages'",
        [],
        |r| r.get(0),
    )?;
    let row_count = if table_exists > 0 {
        conn.query_row("SELECT COUNT(*) FROM local_messages", [], |r| {
            r.get::<_, i64>(0)
        })?
    } else {
        0
    };
    if from_version < 1 && row_count == 0 {
        return Ok(());
    }
    let backup_path = format!("{}{}", path.display(), PRE_V2_BACKUP_SUFFIX);
    let backup = Path::new(&backup_path);
    if backup.exists() {
        return Ok(());
    }
    conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
    std::fs::copy(path, &backup).map_err(|e| {
        anyhow::anyhow!("迁移前备份本地库失败（{}）：{e}", backup.display())
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// 造一个 v1 老库：旧非唯一索引 + 同 `(conv_id, msg_id)` 重复行 + `user_version=1`。
    fn build_legacy_v1_db(path: &Path) {
        let conn = Connection::open(path).expect("open legacy db");
        conn.execute_batch(
            r#"
            CREATE TABLE local_messages (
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
            CREATE INDEX idx_local_messages_conv_msg ON local_messages(conv_id, msg_id);
            INSERT INTO local_messages (conv_id, seq, msg_id, sender, kind, text, sent_at_ms)
                VALUES ('c1', 1, 'dup', 'me', 'text', 'a', 100),
                       ('c1', 2, 'dup', 'me', 'text', 'b', 200);
            PRAGMA user_version = 1;
            "#,
        )
        .expect("build legacy v1 schema");
    }

    fn unique_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "wxlike-store-migrate-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn user_version(conn: &Connection) -> i64 {
        conn.query_row("PRAGMA user_version", [], |r| r.get(0))
            .expect("read user_version")
    }

    fn index_exists(conn: &Connection, name: &str) -> bool {
        conn.query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [name],
            |r| r.get::<_, i64>(0),
        )
        .map(|n| n > 0)
        .unwrap_or(false)
    }

    fn dup_count(conn: &Connection) -> i64 {
        conn.query_row(
            "SELECT COUNT(*) FROM local_messages WHERE conv_id = 'c1' AND msg_id = 'dup'",
            [],
            |r| r.get(0),
        )
        .expect("count duplicate rows")
    }

    /// 原子性核心回归：v2 迁移事务体（含 `PRAGMA user_version`）在 commit 前被回滚时，
    /// 重开库必须看到 `user_version` 仍为 1、部分唯一索引未建立、旧索引与重复行都还在。
    ///
    /// 改前（版本推进在 `migrate_to_v2` 事务外、`tx.commit()` 之后单独执行）不满足该不变量：
    /// 旧实现先提交「去重 + 建索引」事务，再在事务外推进版本，两者之间崩溃会留下
    /// 「索引已建 / 版本未推」的半成品。改后版本号紧贴 `commit()` 写入同一事务，回滚即全撤。
    #[test]
    fn v2_steps_rollback_reverts_version_index_and_dedup() {
        let dir = unique_dir("atomic-rollback");
        let db = dir.join("messages.db");
        build_legacy_v1_db(&db);

        // 同一连接内执行完整迁移事务体（含版本推进），模拟中途失败：不 commit，直接 rollback。
        let mut conn = Connection::open(&db).unwrap();
        let tx = conn.transaction().unwrap();
        apply_v2_steps(&tx).expect("apply v2 steps inside transaction");
        // 事务内（未提交）版本推进已对本连接可见，证明 PRAGMA user_version 确实在事务内执行。
        let in_tx_version: i64 = tx
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(in_tx_version, SCHEMA_VERSION, "版本推进必须在事务内生效");
        tx.rollback().expect("rollback migration transaction");
        drop(conn);

        // 重开数据库：回滚必须把版本、索引 DDL、去重 DELETE 全部撤销。
        let reopened = Connection::open(&db).unwrap();
        assert_eq!(user_version(&reopened), 1, "回滚后 user_version 不得前移");
        assert!(
            !index_exists(&reopened, "idx_local_messages_conv_msg_uniq"),
            "回滚后部分唯一索引不得建一半"
        );
        assert!(
            index_exists(&reopened, "idx_local_messages_conv_msg"),
            "旧非唯一索引应随事务回滚而保留（DROP 也被撤销）"
        );
        assert_eq!(
            dup_count(&reopened),
            2,
            "去重 DELETE 必须随事务回滚，重复行仍在"
        );
        drop(reopened);

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 提交路径：`apply_v2_steps` + `commit` 后版本=2、唯一索引存在、旧索引下线、重复行被去重。
    #[test]
    fn v2_steps_commit_advances_version_and_builds_index() {
        let dir = unique_dir("atomic-commit");
        let db = dir.join("messages.db");
        build_legacy_v1_db(&db);

        let mut conn = Connection::open(&db).unwrap();
        let tx = conn.transaction().unwrap();
        apply_v2_steps(&tx).expect("apply v2 steps");
        tx.commit().expect("commit migration transaction");
        drop(conn);

        let reopened = Connection::open(&db).unwrap();
        assert_eq!(user_version(&reopened), SCHEMA_VERSION);
        assert!(
            index_exists(&reopened, "idx_local_messages_conv_msg_uniq"),
            "提交后必须建立部分唯一索引"
        );
        assert!(
            !index_exists(&reopened, "idx_local_messages_conv_msg"),
            "提交后旧非唯一索引必须下线"
        );
        assert_eq!(dup_count(&reopened), 1, "提交后重复行必须被确定性去重");
        drop(reopened);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
