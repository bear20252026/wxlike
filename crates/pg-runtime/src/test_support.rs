//! Test-only PostgreSQL isolation helper (feature `test-support`).
//!
//! 目标：让服务端 PG 集成测试在真实 PostgreSQL 17 上彼此隔离、可并行运行，而不
//! 引入新的 SQL 方言改写器或第二套后端抽象。每个测试用例从已迁移好的基准库
//! 克隆一份独立数据库（`CREATE DATABASE ... TEMPLATE <base>`），用例结束时在
//! [`Drop`] 里把该库回收掉；用例之间不共享表行、不共享唯一 tag 冲突面。
//!
//! 约定与仓内其它 PG 测试一致：
//!
//! * DSN 取自 `WXLIKE_TEST_PG_URL`；未设置/空串时 [`PgIsolation::from_env`] 返回
//!   `Ok(None)`，调用方直接跳过，不用 `#[ignore]`、不设容错开关；若已请求隔离但
//!   建库/连接失败，必须把 `Err` 上抛并由调用方 fail-closed，禁止静默退回共享库。
//! * 基准库必须已经由 `scripts/pg_apply_root_migrations.sh` 应用完全部根迁移；
//!   克隆库继承基准库的表/视图/索引/触发器/函数。
//! * 本模块只负责“独立库 + 回收”，不包装仓储、不重写 SQL；业务端口仍走既有
//!   `SharedPg` / `sqlx::PgPool`。

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::SharedPg;

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// 从环境读取基准 PG DSN；空串视为未设置。
pub fn base_url() -> Option<String> {
    std::env::var("WXLIKE_TEST_PG_URL")
        .ok()
        .filter(|s| !s.is_empty())
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

/// 生成一个进程内唯一、可安全作为 PG 标识符的隔离库名。
///
/// PG 标识符仅允许字母/数字/下划线且不能以数字开头；这里统一加 `t_` 前缀，
/// 把非法字符替换为下划线，再拼 pid + 纳秒 + 进程内计数器，保证并发用例不撞名。
fn unique_db_name() -> String {
    let pid = std::process::id();
    let nanos = now_nanos();
    let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
    let raw = format!("t_{pid}_{nanos}_{counter}");
    raw.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// 从 DSN 中解析基准库名（`scheme://user:pass@host:port/dbname?params` 中的
/// `dbname`）。无法解析时返回 `None`。
fn dbname_from_url(url: &str) -> Option<&str> {
    let after_scheme = url
        .strip_prefix("postgresql://")
        .or_else(|| url.strip_prefix("postgres://"))?;
    let after_at = after_scheme.rsplit('@').next()?;
    let path = after_at.split('/').nth(1)?;
    let db = path.split('?').next()?;
    if db.is_empty() {
        None
    } else {
        Some(db)
    }
}

/// 把 DSN 中的库名替换为 `new_db`，保留用户/密码/主机/端口/查询参数。
fn with_database(url: &str, new_db: &str) -> Option<String> {
    let scheme = url
        .strip_prefix("postgresql://")
        .map(|rest| ("postgresql://", rest))
        .or_else(|| {
            url.strip_prefix("postgres://")
                .map(|rest| ("postgres://", rest))
        })?;
    let (auth, rest) = scheme.1.split_once('@')?;
    let (hostport, path) = rest.split_once('/')?;
    let params = path.split_once('?').map(|(_, q)| q);
    let mut out = String::with_capacity(url.len() + new_db.len());
    out.push_str(scheme.0);
    out.push_str(auth);
    out.push('@');
    out.push_str(hostport);
    out.push('/');
    out.push_str(new_db);
    if let Some(q) = params {
        out.push('?');
        out.push_str(q);
    }
    Some(out)
}

/// 把标识符转成带双引号的安全形式（内部双引号加倍转义）。
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// 一份独立于其它测试用例的 PG 数据库句柄。
///
/// 持有基准库的管理员连接（用于结束时回收克隆库）与克隆库的 [`SharedPg`]。
/// 句柄被 drop 时会先终止克隆库上的其余后端连接，再 `DROP DATABASE`。
/// 刻意不实现 `Clone`：两份句柄指向同一隔离库，先 drop 的那份会把库删掉，
/// 另一份随即失效。
pub struct PgIsolation {
    admin: SharedPg,
    shared: SharedPg,
    db_name: String,
    dsn: String,
}

impl PgIsolation {
    /// 从 `WXLIKE_TEST_PG_URL` 打开一份克隆隔离库；env 未设置时返回 `Ok(None)`。
    /// 一旦设置了 DSN 但建库/连接失败，返回 `Err`，由调用方 fail-closed，绝不静默
    /// 退回共享基准库。
    ///
    /// 基准库必须已应用完全部根迁移。克隆通过 `CREATE DATABASE ... TEMPLATE`
    /// 完成，继承全部表/视图/索引/触发器/函数。
    pub fn from_env() -> Result<Option<Self>, sqlx::Error> {
        match base_url() {
            Some(url) => Self::open(url).map(Some),
            None => Ok(None),
        }
    }

    /// 用给定基准 DSN 打开一份克隆隔离库。
    pub fn open(base: impl AsRef<str>) -> Result<Self, sqlx::Error> {
        let base_url = base.as_ref();
        let base_db = dbname_from_url(base_url).ok_or_else(|| {
            sqlx::Error::Io(std::io::Error::other(
                "cannot parse database name from WXLIKE_TEST_PG_URL",
            ))
        })?;
        let db_name = unique_db_name();

        // 管理员连接挂在基准库上：建库需要对基准库的连接权限，结束时也用它回收克隆库。
        let admin = SharedPg::open(base_url)?;

        let create_sql = format!(
            "CREATE DATABASE {} TEMPLATE {}",
            quote_ident(&db_name),
            quote_ident(base_db),
        );
        admin.startup_block_on(async {
            sqlx::query(sqlx::AssertSqlSafe(create_sql))
                .execute(admin.pool())
                .await?;
            Ok::<(), sqlx::Error>(())
        })?;

        let isolated_url = with_database(base_url, &db_name).ok_or_else(|| {
            sqlx::Error::Io(std::io::Error::other(
                "cannot rewrite DSN for isolated database",
            ))
        })?;
        let shared = SharedPg::open(&isolated_url)?;

        Ok(Self {
            admin,
            shared,
            db_name,
            dsn: isolated_url,
        })
    }

    /// 克隆库上的共享池/runtime，业务端口直接用它的 [`PgPool`]。
    #[must_use]
    pub fn shared(&self) -> &SharedPg {
        &self.shared
    }

    /// 克隆库的连接 DSN。
    #[must_use]
    pub fn dsn(&self) -> &str {
        &self.dsn
    }

    /// 隔离库名。
    #[must_use]
    pub fn db_name(&self) -> &str {
        &self.db_name
    }
}

impl Drop for PgIsolation {
    fn drop(&mut self) {
        // 结束时尽力回收克隆库：先终止其上除当前连接外的后端，再 DROP。
        // 任一失败都不 panic（测试内回收，而非 CI 容错）；连接已断时自然静默跳过。
        let _ = self.admin.startup_block_on(async {
            let pool = self.admin.pool();
            let _ = sqlx::query(
                "SELECT pg_terminate_backend(pid) FROM pg_stat_activity \
                 WHERE datname = $1 AND pid <> pg_backend_pid()",
            )
            .bind(&self.db_name)
            .execute(pool)
            .await;
            let drop_sql = format!("DROP DATABASE IF EXISTS {}", quote_ident(&self.db_name));
            sqlx::query(sqlx::AssertSqlSafe(drop_sql))
                .execute(pool)
                .await?;
            Ok::<(), sqlx::Error>(())
        });
    }
}
