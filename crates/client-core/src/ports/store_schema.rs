//! 统一本地库 schema 描述：原生 SQLite（`client-native::SqliteStore`）与浏览器
//! IndexedDB（`client-web::IdbStore`）共用同一份版本号与对象/表命名。
//!
//! # 版本语义
//!
//! 历史上三处本地库各自演进：
//!
//! * 桌面 UI `messages.db`（`local_messages` / `secret_ttls` / `core_kv` /
//!   `core_event_journal` / `core_cursor_watermark`，`PRAGMA user_version` 1→2，
//!   v2 做过 `(conv_id, msg_id)` 去重 + 部分唯一索引）；
//! * 原生核心 `client.db`（`outbox` / `events` / `meta` / `cache`）；
//! * 移动 FFI `wxlike.db`（`messages` / `conversations` / `meta`）。
//!
//! 本切片把三者合并为**唯一版本化 schema**：原生侧用 `PRAGMA user_version`
//! 逐级迁移（见 `wxlike_client_native::store::migrate`），Web 侧用 IndexedDB
//! `DB_VERSION` 触发 `onupgradeneeded`。两边版本号必须一致：
//!
//! * `1`：桌面 UI 旧版（去重前）；
//! * `2`：桌面 UI v2（去重 + 部分唯一索引）；
//! * `3`：统一 schema（合并三源全部表/对象库，新增缺失表并保留已有行）。
//!
//! 迁移只增不改、逐级推进；高于本程序支持的版本明确拒绝（不静默降级）。

/// 当前统一 schema 版本（原生 `PRAGMA user_version` 与 IndexedDB `DB_VERSION` 共用）。
pub const UNIFIED_SCHEMA_VERSION: u32 = 3;

/// 备份信封可导入/校验的最早 DB 结构版本：1 = 桌面 v1 旧备份。
///
/// v1/v2 备份导入后由 `SqliteStore::open` 自动迁移到 [`UNIFIED_SCHEMA_VERSION`]；
/// 高于当前版本的未来备份明确拒绝。
pub const MIN_IMPORT_SCHEMA_VERSION: u32 = 1;

// ---- 原生 SQLite 统一表名（三源合并后的 11 张表） ---------------------------

/// 发送队列（client-core `LocalStore` 端口的 outbox 记录，key 形状）。
///
/// #698 起与 `outbox_kernel` 的任务队列表 `outbox`（`task_id/conv_id/...` 形状）
/// 分表：端口实现使用独立的 `outbox_records`，避免同文件两套同名表结构冲突。
pub const TABLE_OUTBOX: &str = "outbox_records";
/// 核心事件流（`events` 表，按 `event_id` 幂等）。
pub const TABLE_EVENTS: &str = "events";
/// 通用键值（事件游标、FFI user_id 等）。
pub const TABLE_META: &str = "meta";
/// 渲染缓存字节（`cache` 表，敏感标记列）。
pub const TABLE_CACHE: &str = "cache";
/// FFI 移动渲染缓存消息（`messages` 表，主键 `(conv_id, msg_id)`）。
pub const TABLE_MESSAGES: &str = "messages";
/// FFI 移动会话列表缓存（`conversations` 表）。
pub const TABLE_CONVERSATIONS: &str = "conversations";
/// 桌面 UI 本地消息镜像（`local_messages` 表）。
pub const TABLE_LOCAL_MESSAGES: &str = "local_messages";
/// 桌面 UI 消失消息 TTL 设置（`secret_ttls` 表；TTL 数据保留，密钥加密另一切片负责）。
pub const TABLE_SECRET_TTLS: &str = "secret_ttls";
/// 桌面 UI core 桥轻量键值（`core_kv` 表）。
pub const TABLE_CORE_KV: &str = "core_kv";
/// 桌面 UI core 桥事件 journal（`core_event_journal` 表）。
pub const TABLE_CORE_EVENT_JOURNAL: &str = "core_event_journal";
/// 桌面 UI core 桥游标水位（`core_cursor_watermark` 表）。
pub const TABLE_CORE_CURSOR_WATERMARK: &str = "core_cursor_watermark";

/// 统一 schema 覆盖的全部原生表名（顺序即建表顺序，供文档/静态校验使用）。
pub const UNIFIED_TABLES: &[&str] = &[
    TABLE_OUTBOX,
    TABLE_EVENTS,
    TABLE_META,
    TABLE_CACHE,
    TABLE_MESSAGES,
    TABLE_CONVERSATIONS,
    TABLE_LOCAL_MESSAGES,
    TABLE_SECRET_TTLS,
    TABLE_CORE_KV,
    TABLE_CORE_EVENT_JOURNAL,
    TABLE_CORE_CURSOR_WATERMARK,
];

// ---- 浏览器 IndexedDB 对象库名（与原生语义对应） -----------------------------

/// IndexedDB 键值对象库：outbox 记录、事件游标、渲染缓存字节。
pub const IDB_STORE_KV: &str = "kv";
/// IndexedDB 事件对象库：事件信封 JSON（附 `_seq` 排序字段）。
pub const IDB_STORE_EVENTS: &str = "events";
/// 事件按 seq 修剪用的索引名（keyPath = 值里的 `_seq` 排序字段）。
pub const IDB_INDEX_BY_SEQ: &str = "by_seq";

/// IndexedDB 对象库名（Web 侧只实现端口所需的 kv/events 两个库；其余原生表
/// 是桌面/移动专属关系表，不进入浏览器 schema）。
pub const IDB_STORES: &[&str] = &[IDB_STORE_KV, IDB_STORE_EVENTS];

/// 备份信封头 / 解密后 DB 的结构版本是否可被当前客户端校验或导入。
///
/// 接受闭区间 `[MIN_IMPORT_SCHEMA_VERSION, UNIFIED_SCHEMA_VERSION]`：
/// * `1`/`2`：迁移前旧备份，接受并在导入时跑迁移；
/// * `3`：当前统一版本；
/// * `> UNIFIED_SCHEMA_VERSION`：未来版本，明确拒绝（不静默当成功）；
/// * `< MIN_IMPORT_SCHEMA_VERSION`：过旧/非法，拒绝。
///
/// # Errors
/// 版本越界时返回面向用户的中文原因（调用方直接展示/回传）。
pub fn check_backup_schema_version(version: i64) -> Result<(), String> {
    let current = i64::from(UNIFIED_SCHEMA_VERSION);
    let minimum = i64::from(MIN_IMPORT_SCHEMA_VERSION);
    if (minimum..=current).contains(&version) {
        return Ok(());
    }
    if version > current {
        Err(format!(
            "备份结构版本 {version} 高于当前支持的 {current}，请升级客户端后再恢复"
        ))
    } else {
        Err(format!(
            "备份结构版本 {version} 过旧或无法识别（当前最早支持 {minimum}）"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backup_version_window_accepts_legacy_and_current_rejects_future() {
        assert!(check_backup_schema_version(1).is_ok());
        assert!(check_backup_schema_version(2).is_ok());
        assert!(check_backup_schema_version(3).is_ok());
        assert!(check_backup_schema_version(4).is_err());
        assert!(check_backup_schema_version(0).is_err());
    }

    #[test]
    fn unified_table_list_covers_three_historical_sources() {
        for name in [
            "outbox_records",
            "events",
            "meta",
            "cache",
            "messages",
            "conversations",
            "local_messages",
            "secret_ttls",
            "core_kv",
            "core_event_journal",
            "core_cursor_watermark",
        ] {
            assert!(UNIFIED_TABLES.contains(&name), "缺少统一表 {name}");
        }
        assert_eq!(UNIFIED_TABLES.len(), 11);
    }
}
