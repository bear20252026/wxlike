//! #684 3B-2b：identity 域 PostgreSQL parity 共享夹具（集成测试与内联单测共用）。
//!
//! 约定（与 platform `WXLIKE_TEST_PG_URL` env-gated 模式一致）：
//!
//! * 仅当 `WXLIKE_TEST_PG_URL` 非空时才连真实 PG；未设置时 [`with_pg`] 返回 `None`，
//!   调用方测试在开头 `let Some(()) = pg::with_pg(...) else { return; };` 直接跳过，
//!   不使用忽略属性、允许属性或 CI 容错开关。
//! * 复用 platform 的 `Db` 门面：identity 域 `*_with` 端口函数与 SQLite 测试走同一个
//!   [`wxlike_identity::sqlport::SqlExec`] trait，后端直接由 `StorageConnection` 实现，
//!   只是后端从 `SqliteExec` 换成 PG。
//! * identity 测试代码本身不写异步阻塞调用、不新建独立 tokio runtime；PG 连接池的
//!   runtime 由 `wxlike_platform::Db` 内部持有（与 platform 自身 PG 测试同一夹具）。
//!
//! 前置条件：PG 库已按 `ci/jobs/build/pg_platform_tests.sh` 迁移到最新 schema
//! （G02/G05 等），`Db::open_profile(Postgres)` 会校验必需对象。

use std::future::Future;
use std::pin::Pin;

use wxlike_identity::sqlport::{SqlExec, SqlParam};
use wxlike_pg_runtime::test_support::PgIsolation;
use wxlike_platform::storage::{StorageConnection, StorageProfile};
use wxlike_platform::Db;

/// 读取 PG DSN；空串视为未设置。
pub fn pg_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

/// 是否启用每测试独立数据库隔离（`WXLIKE_TEST_PG_ISOLATION=database` 或 `1`）。
///
/// 默认关闭：沿用基准共享库 + 唯一 tag 的既有语义；显式开启后每个用例从已迁移
/// 基准库克隆一份独立数据库，用例结束自动回收，用例之间互不污染、可并行。
fn isolation_mode() -> bool {
    match std::env::var("WXLIKE_TEST_PG_ISOLATION").ok().as_deref() {
        Some("database") | Some("1") | Some("true") => true,
        _ => false,
    }
}

/// 用给定 DSN 打开一个 PG 后端 `Db`。
fn open_db_url(url: &str) -> Db {
    Db::open_profile(
        StorageProfile::Postgres {
            url: url.to_owned(),
        },
        None,
    )
    .expect("open pg db")
}

/// 打开一个已迁移的 PG 后端 `Db`（基准共享库）。调用方须先确认 [`pg_url`] 为 `Some`。
pub fn open_db() -> Db {
    let url = pg_url().expect("pg url checked before open");
    open_db_url(&url)
}

/// 在 PG 执行器上运行一段 identity 域脚本；`WXLIKE_TEST_PG_URL` 缺失时返回 `None`。
///
/// 闭包内全部走 `&dyn SqlExec`，与 SQLite 测试里的 `SqliteExec(&conn)` 同一端口。
/// 闭包返回值 `T` 会被原样带回（测试通常返回 `()`）。
///
/// 开启隔离模式时，先用 [`PgIsolation`] 克隆独立数据库并在整个用例期间持有句柄，
/// 用例结束（本函数返回后）drop 句柄即回收克隆库。
pub async fn with_pg<T: 'static>(
    f: impl for<'a> FnOnce(&'a StorageConnection) -> Pin<Box<dyn Future<Output = T> + Send + 'a>>,
) -> Option<T> {
    // 必须先确认 env 存在再连库：缺 `WXLIKE_TEST_PG_URL` 时在此静默返回 `None`，
    // 由调用方 early-return 跳过；绝不能走到 open_db_url 内的 expect 而在无 PG 的
    // 主测试 job 里 panic。
    pg_url()?;
    let isolation = isolation_mode().then(|| PgIsolation::from_env()).flatten();
    let url: String = isolation
        .as_ref()
        .map(|iso| iso.dsn().to_owned())
        .unwrap_or_else(|| pg_url().expect("pg url checked before open"));
    let db = open_db_url(&url);
    let conn = db.acquire();
    let out = f(&conn).await;
    // `isolation` 在此 drop：克隆库被结束时回收。
    Some(out)
}

/// 生成进程内唯一的测试前缀，避免持久 PG 上重复运行互相干扰。
pub fn unique_tag(prefix: &str) -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{prefix}-{}-{nanos}", std::process::id())
}

/// 种 identity 根账户行（`identity_device` / `identity_refresh` 等外键指向它）。
/// 重复运行时唯一 tag 保证不冲突；`ON CONFLICT` 仅为防御性幂等。
pub async fn seed_user<E: SqlExec + ?Sized>(exec: &E, user_id: &str, now: i64) {
    exec.exec(
        "INSERT INTO identity_user(user_id, name, pw_hash, created_at) \
         VALUES(?1, ?2, ?3, ?4) \
         ON CONFLICT (user_id) DO NOTHING",
        &[
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(format!("pg-{user_id}")),
            SqlParam::Text("test-pw-hash".to_string()),
            SqlParam::Int(now),
        ],
    )
    .await
    .expect("seed identity_user on pg");
}

/// 按外键依赖顺序尽力清理一个测试用户的 identity 行。
///
/// 唯一 tag 已保证不与其它运行冲突，这里只做回收；某张表在目标 schema 上不存在或
/// 约束顺序不同都不应让测试失败，因此错误被显式忽略（测试内的尽力清理，而非 CI 容错）。
pub async fn cleanup_user<E: SqlExec + ?Sized>(exec: &E, user_id: &str) {
    let uid = SqlParam::Text(user_id.to_string());
    for sql in [
        "DELETE FROM identity_refresh WHERE user_id = ?1",
        "DELETE FROM identity_device WHERE user_id = ?1",
        "DELETE FROM identity_session_meta WHERE user_id = ?1",
        "DELETE FROM sessions WHERE user_id = ?1",
        "DELETE FROM identity_user_governance WHERE user_id = ?1",
        "DELETE FROM identity_consent WHERE user_id = ?1",
        "DELETE FROM identity_pref WHERE user_id = ?1",
        "DELETE FROM identity_job WHERE user_id = ?1",
        "DELETE FROM identity_user WHERE user_id = ?1",
    ] {
        let _ = exec.exec(sql, std::slice::from_ref(&uid)).await;
    }
}
