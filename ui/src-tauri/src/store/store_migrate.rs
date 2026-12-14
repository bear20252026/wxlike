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

use rusqlite::Connection;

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
    if current < 2 {
        migrate_to_v2(conn, path, current)?;
    }
    conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION};"))?;
    Ok(())
}

/// v1 → v2：备份 → 确定性去重 → 下线旧非唯一索引 → 建部分唯一索引。
fn migrate_to_v2(conn: &mut Connection, path: &Path, from_version: i64) -> anyhow::Result<()> {
    backup_before_upgrade(conn, path, from_version)?;
    let tx = conn.transaction()?;
    tx.execute_batch(DEDUP_DUPLICATE_MESSAGES_SQL)?;
    tx.execute_batch(DROP_LEGACY_NON_UNIQUE_INDEX_SQL)?;
    tx.execute_batch(CREATE_UNIQUE_MSG_INDEX_SQL)?;
    tx.commit()?;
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
