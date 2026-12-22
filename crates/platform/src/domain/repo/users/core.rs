//! **仓储层**（`users`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。
//!
//! # 端口化现状（G00-04 S2，2026-12-03）
//!
//! `UsersRepo` 单一端口定义在 `wxlike-persistence`；本文件同时提供
//! `SqliteUsersRepo`（rusqlite）与 `PostgresUsersRepo`（sqlx，物理表
//! `identity_user`），并由 `BackendUsersRepo` 按 `StorageConnection` 后端选择。
//! crates/platform 共 38 个 repo 文件已接 `StorageConnection` 双后端端口，
//! identity 域裸 `&Connection` 生产入口已清零并统一走 `*_with`/`SqliteExec`。
//! PG 集成测试是普通 `#[test]`：开头读 `WXLIKE_TEST_PG_URL`，未设置时直接
//! return（无 PG 即跳过）；设置后连真实 PostgreSQL 跑，CI 入口见
//! `ci/jobs/build/pg_platform_tests.sh`。

use rusqlite::{params, Connection, OptionalExtension as _};
use sqlx::Row;
use wxlike_persistence::{NewUser, UserCredentials, UserProfileRow, UsersRepo};

use crate::error::{PlatformError, Result};
use crate::storage::{OptionalExt as _, PgRef, StorageConnection, StorageDialect};

/// `users` 表的跨 crate 端口定义在 `wxlike-persistence`，SQLite 实现留在
/// 本 crate。这样身份 feature 后续接 PostgreSQL 时复用同一份 trait，不需要
/// 在 platform 与 identity 之间复制端口。
///
/// SQLite 实现。SQL 与 `domain::users` / `domain::security` 里的既有语句
/// 逐字一致；迁移调用点时先换端口，再换 SQL。
/// 这个用户 id 在 `users` 表里存在吗（不区分注销状态，调用方各自再判）。
/// #684 3B-2f：server 关系挂载复用，提升为 `pub`。
pub fn user_exists(c: &StorageConnection<'_>, user_id: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT 1 FROM users WHERE id = ?1",
        crate::storage::params![user_id],
        |_| Ok(1i64),
    )
    .optional()?
    .is_some())
}

pub(in crate::domain) struct SqliteUsersRepo<'a> {
    conn: &'a Connection,
}

impl<'a> SqliteUsersRepo<'a> {
    pub(in crate::domain) fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }
}

impl UsersRepo for SqliteUsersRepo<'_> {
    type Error = PlatformError;

    fn find_id_by_name(
        &self,
        name: &str,
        include_deleted: bool,
        exclude_id: Option<&str>,
    ) -> Result<Option<String>> {
        // 动态拼的是**静态片段**，用户输入全部走绑定。
        let mut sql = String::from("SELECT id FROM users WHERE name = ?1");
        if !include_deleted {
            sql.push_str(" AND deleted_at IS NULL");
        }
        if exclude_id.is_some() {
            sql.push_str(" AND id <> ?2");
        }
        let row = if let Some(exclude) = exclude_id {
            self.conn
                .query_row(&sql, params![name, exclude], |r| r.get::<_, String>(0))
                .optional()?
        } else {
            self.conn
                .query_row(&sql, params![name], |r| r.get::<_, String>(0))
                .optional()?
        };
        Ok(row)
    }

    fn load_credentials(&self, name: &str) -> Result<Option<UserCredentials>> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, pw_salt, pw_hash, pw_rounds, pw_algo FROM users WHERE name = ?1 AND deleted_at IS NULL",
                params![name],
                |r| {
                    Ok(UserCredentials {
                        user_id: r.get(0)?,
                        pw_salt: r.get(1)?,
                        pw_hash: r.get(2)?,
                        pw_rounds: r.get(3)?,
                        pw_algo: r.get(4)?,
                    })
                },
            )
            .optional()?)
    }

    fn load_profile(&self, user_id: &str) -> Result<Option<UserProfileRow>> {
        Ok(self
            .conn
            .query_row(
                "SELECT name, avatar, signature FROM users WHERE id = ?1",
                params![user_id],
                |r| {
                    Ok(UserProfileRow {
                        name: r.get(0)?,
                        avatar: r.get(1)?,
                        signature: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    fn active_exists(&self, user_id: &str) -> Result<bool> {
        let exists = self
            .conn
            .query_row(
                "SELECT 1 FROM users WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        Ok(exists)
    }

    fn update_profile(
        &self,
        user_id: &str,
        name: Option<&str>,
        avatar: Option<&str>,
        signature: Option<&str>,
    ) -> Result<usize> {
        // 三条 UPDATE 必须同事务：旧实现逐字段写，`signature` 校验失败会
        // 留下已经改掉的 `name`。这里把原子性收进仓储层，domain 只负责校验。
        let tx = self.conn.unchecked_transaction()?;
        let mut changed = 0;
        if let Some(name) = name {
            changed += tx.execute(
                "UPDATE users SET name = ?1 WHERE id = ?2",
                params![name, user_id],
            )?;
        }
        if let Some(avatar) = avatar {
            changed += tx.execute(
                "UPDATE users SET avatar = ?1 WHERE id = ?2",
                params![avatar, user_id],
            )?;
        }
        if let Some(signature) = signature {
            changed += tx.execute(
                "UPDATE users SET signature = ?1 WHERE id = ?2",
                params![signature, user_id],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }

    fn insert(&self, user: &NewUser<'_>) -> Result<()> {
        self.conn.execute(
            "INSERT INTO users(id, name, pw_salt, pw_hash, pw_rounds, pw_algo, avatar, signature, created_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                user.id,
                user.name,
                user.pw_salt,
                user.pw_hash,
                user.pw_rounds,
                user.pw_algo,
                user.avatar,
                user.signature,
                user.created_at
            ],
        )?;
        Ok(())
    }

    fn update_name(&self, user_id: &str, name: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE users SET name = ?1 WHERE id = ?2",
            params![name, user_id],
        )?)
    }

    fn update_avatar(&self, user_id: &str, avatar: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE users SET avatar = ?1 WHERE id = ?2",
            params![avatar, user_id],
        )?)
    }

    fn update_signature(&self, user_id: &str, signature: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE users SET signature = ?1 WHERE id = ?2",
            params![signature, user_id],
        )?)
    }

    fn mark_deleted(&self, user_id: &str, deleted_at: i64) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE users SET deleted_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
            params![user_id, deleted_at],
        )?)
    }

    fn update_password_hash(&self, user_id: &str, phc: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE users SET pw_algo = 'argon2id', pw_salt = '', pw_hash = ?2, pw_rounds = 0 WHERE id = ?1",
            params![user_id, phc],
        )?)
    }

    fn totp_secret(&self, user_id: &str) -> Result<Option<String>> {
        let secret: Option<Option<String>> = self
            .conn
            .query_row(
                "SELECT totp_secret FROM users WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(secret.flatten())
    }

    fn totp_enabled(&self, user_id: &str) -> Result<bool> {
        let enabled: Option<i64> = self
            .conn
            .query_row(
                "SELECT totp_enabled FROM users WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(enabled.map(|v| v != 0).unwrap_or(false))
    }

    fn set_totp_secret(&self, user_id: &str, secret: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE users SET totp_secret = ?2, totp_enabled = 0 WHERE id = ?1 AND deleted_at IS NULL",
            params![user_id, secret],
        )?)
    }

    fn enable_totp(&self, user_id: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE users SET totp_enabled = 1 WHERE id = ?1 AND deleted_at IS NULL",
            params![user_id],
        )?)
    }

    fn disable_totp(&self, user_id: &str) -> Result<usize> {
        Ok(self.conn.execute(
            "UPDATE users SET totp_enabled = 0, totp_secret = NULL WHERE id = ?1 AND deleted_at IS NULL",
            params![user_id],
        )?)
    }
}

/// PostgreSQL 实现。物理表是 `identity_user`，不是 `users` 视图；写路径
/// 不依赖视图触发器，读路径也不依赖视图的列别名。
pub(in crate::domain) struct PostgresUsersRepo<'a> {
    pg: PgRef<'a>,
}

impl<'a> PostgresUsersRepo<'a> {
    pub(in crate::domain) fn new(pg: PgRef<'a>) -> Self {
        Self { pg }
    }
}

fn pg_error(e: sqlx::Error) -> PlatformError {
    if let Some(db) = e.as_database_error() {
        if db.code().as_deref() == Some("23505") {
            return PlatformError::Conflict("name".into());
        }
    }
    PlatformError::Storage(format!("postgres users: {e}"))
}

impl UsersRepo for PostgresUsersRepo<'_> {
    type Error = PlatformError;

    fn find_id_by_name(
        &self,
        name: &str,
        include_deleted: bool,
        exclude_id: Option<&str>,
    ) -> Result<Option<String>> {
        let mut sql = String::from("SELECT user_id FROM identity_user WHERE name = $1");
        if !include_deleted {
            sql.push_str(" AND deleted_at IS NULL");
        }
        if exclude_id.is_some() {
            sql.push_str(" AND user_id <> $2");
        }
        let mut query = sqlx::query_scalar::<_, String>(sqlx::AssertSqlSafe(sql)).bind(name);
        if let Some(exclude) = exclude_id {
            query = query.bind(exclude);
        }
        self.pg
            .with_conn(|conn| self.pg.block_on(query.fetch_optional(conn)))
            .map_err(pg_error)
    }

    fn load_credentials(&self, name: &str) -> Result<Option<UserCredentials>> {
        let row = self.pg
            .with_conn(|conn| self.pg.block_on(sqlx::query(
                        "SELECT user_id, pw_salt, pw_hash, pw_rounds, pw_algo FROM identity_user WHERE name = $1 AND deleted_at IS NULL",
                    )
                    .bind(name)
                    .fetch_optional(conn)))
            .map_err(pg_error)?;
        Ok(row.map(|r| UserCredentials {
            user_id: r.get("user_id"),
            pw_salt: r.get("pw_salt"),
            pw_hash: r.get("pw_hash"),
            // PG 的 INTEGER 是 i32，端口 DTO 沿用 SQLite 的 i64；显式转换，
            // 不让 sqlx 的 INT8/INT4 类型检查在运行时才炸。
            pw_rounds: i64::from(r.get::<i32, _>("pw_rounds")),
            pw_algo: r.get("pw_algo"),
        }))
    }

    fn load_profile(&self, user_id: &str) -> Result<Option<UserProfileRow>> {
        let row = self
            .pg
            .with_conn(|conn| {
                self.pg.block_on(
                    sqlx::query(
                        "SELECT name, avatar, signature FROM identity_user WHERE user_id = $1",
                    )
                    .bind(user_id)
                    .fetch_optional(conn),
                )
            })
            .map_err(pg_error)?;
        Ok(row.map(|r| UserProfileRow {
            name: r.get("name"),
            avatar: r.get("avatar"),
            signature: r.get("signature"),
        }))
    }

    fn active_exists(&self, user_id: &str) -> Result<bool> {
        let row = self
            .pg
            .with_conn(|conn| {
                self.pg.block_on(
                    sqlx::query_scalar::<_, i32>(
                        "SELECT 1 FROM identity_user WHERE user_id = $1 AND deleted_at IS NULL",
                    )
                    .bind(user_id)
                    .fetch_optional(conn),
                )
            })
            .map_err(pg_error)?;
        Ok(row.is_some())
    }

    fn update_profile(
        &self,
        user_id: &str,
        name: Option<&str>,
        avatar: Option<&str>,
        signature: Option<&str>,
    ) -> Result<usize> {
        // 三条 UPDATE 必须同事务：旧实现逐字段写，`signature` 校验失败会
        // 留下已经改掉的 `name`。事务内复用外层事务，事务外由 `with_conn_atomic`
        // 自己开 BEGIN/COMMIT；不能再 `pool.begin()` 嵌套。
        let changed = self
            .pg
            .with_conn_atomic(|conn| {
                self.pg.block_on(async {
                    let mut changed = 0u64;
                    if let Some(name) = name {
                        changed +=
                            sqlx::query("UPDATE identity_user SET name = $1 WHERE user_id = $2")
                                .bind(name)
                                .bind(user_id)
                                .execute(&mut *conn)
                                .await?
                                .rows_affected();
                    }
                    if let Some(avatar) = avatar {
                        changed +=
                            sqlx::query("UPDATE identity_user SET avatar = $1 WHERE user_id = $2")
                                .bind(avatar)
                                .bind(user_id)
                                .execute(&mut *conn)
                                .await?
                                .rows_affected();
                    }
                    if let Some(signature) = signature {
                        changed += sqlx::query(
                            "UPDATE identity_user SET signature = $1 WHERE user_id = $2",
                        )
                        .bind(signature)
                        .bind(user_id)
                        .execute(&mut *conn)
                        .await?
                        .rows_affected();
                    }
                    Ok::<u64, sqlx::Error>(changed)
                })
            })
            .map_err(pg_error)?;
        Ok(changed as usize)
    }

    fn insert(&self, user: &NewUser<'_>) -> Result<()> {
        self.pg
            .with_conn(|conn| self.pg.block_on(sqlx::query(
                        "INSERT INTO identity_user( user_id, name, pw_salt, pw_hash, pw_rounds, pw_algo, avatar, signature, created_at ) VALUES($1, $2, $3, $4, $5, $6, $7, $8, $9)",
                    )
                    .bind(user.id)
                    .bind(user.name)
                    .bind(user.pw_salt)
                    .bind(user.pw_hash)
                    .bind(user.pw_rounds)
                    .bind(user.pw_algo)
                    .bind(user.avatar)
                    .bind(user.signature)
                    .bind(user.created_at)
                    .execute(conn)))
            .map_err(pg_error)?;
        Ok(())
    }

    fn update_name(&self, user_id: &str, name: &str) -> Result<usize> {
        let result = self
            .pg
            .with_conn(|conn| {
                self.pg.block_on(
                    sqlx::query("UPDATE identity_user SET name = $1 WHERE user_id = $2")
                        .bind(name)
                        .bind(user_id)
                        .execute(conn),
                )
            })
            .map_err(pg_error)?;
        Ok(result.rows_affected() as usize)
    }

    fn update_avatar(&self, user_id: &str, avatar: &str) -> Result<usize> {
        let result = self
            .pg
            .with_conn(|conn| {
                self.pg.block_on(
                    sqlx::query("UPDATE identity_user SET avatar = $1 WHERE user_id = $2")
                        .bind(avatar)
                        .bind(user_id)
                        .execute(conn),
                )
            })
            .map_err(pg_error)?;
        Ok(result.rows_affected() as usize)
    }

    fn update_signature(&self, user_id: &str, signature: &str) -> Result<usize> {
        let result = self
            .pg
            .with_conn(|conn| {
                self.pg.block_on(
                    sqlx::query("UPDATE identity_user SET signature = $1 WHERE user_id = $2")
                        .bind(signature)
                        .bind(user_id)
                        .execute(conn),
                )
            })
            .map_err(pg_error)?;
        Ok(result.rows_affected() as usize)
    }

    fn mark_deleted(&self, user_id: &str, deleted_at: i64) -> Result<usize> {
        let result = self.pg
            .with_conn(|conn| self.pg.block_on(sqlx::query(
                        "UPDATE identity_user SET deleted_at = $2 WHERE user_id = $1 AND deleted_at IS NULL",
                    )
                    .bind(user_id)
                    .bind(deleted_at)
                    .execute(conn)))
            .map_err(pg_error)?;
        Ok(result.rows_affected() as usize)
    }

    fn update_password_hash(&self, user_id: &str, phc: &str) -> Result<usize> {
        let result = self.pg
            .with_conn(|conn| self.pg.block_on(sqlx::query(
                        "UPDATE identity_user SET pw_algo = 'argon2id', pw_salt = '', pw_hash = $2, pw_rounds = 0 WHERE user_id = $1",
                    )
                    .bind(user_id)
                    .bind(phc)
                    .execute(conn)))
            .map_err(pg_error)?;
        Ok(result.rows_affected() as usize)
    }

    fn totp_secret(&self, user_id: &str) -> Result<Option<String>> {
        let secret: Option<Option<String>> = self
            .pg
            .with_conn(|conn| {
                self.pg.block_on(
                    sqlx::query_scalar::<_, Option<String>>(
                        "SELECT totp_secret FROM identity_user WHERE user_id = $1 AND deleted_at IS NULL",
                    )
                    .bind(user_id)
                    .fetch_optional(conn),
                )
            })
            .map_err(pg_error)?;
        Ok(secret.flatten())
    }

    fn totp_enabled(&self, user_id: &str) -> Result<bool> {
        let enabled: Option<i32> = self
            .pg
            .with_conn(|conn| {
                self.pg.block_on(
                    sqlx::query_scalar::<_, i32>(
                        "SELECT totp_enabled FROM identity_user WHERE user_id = $1 AND deleted_at IS NULL",
                    )
                    .bind(user_id)
                    .fetch_optional(conn),
                )
            })
            .map_err(pg_error)?;
        Ok(enabled.map(|v| v != 0).unwrap_or(false))
    }

    fn set_totp_secret(&self, user_id: &str, secret: &str) -> Result<usize> {
        let result = self.pg
            .with_conn(|conn| self.pg.block_on(sqlx::query(
                        "UPDATE identity_user SET totp_secret = $2, totp_enabled = 0 WHERE user_id = $1 AND deleted_at IS NULL",
                    )
                    .bind(user_id)
                    .bind(secret)
                    .execute(conn)))
            .map_err(pg_error)?;
        Ok(result.rows_affected() as usize)
    }

    fn enable_totp(&self, user_id: &str) -> Result<usize> {
        let result = self
            .pg
            .with_conn(|conn| {
                self.pg.block_on(
                    sqlx::query("UPDATE identity_user SET totp_enabled = 1 WHERE user_id = $1 AND deleted_at IS NULL")
                        .bind(user_id)
                        .execute(conn),
                )
            })
            .map_err(pg_error)?;
        Ok(result.rows_affected() as usize)
    }

    fn disable_totp(&self, user_id: &str) -> Result<usize> {
        let result = self.pg
            .with_conn(|conn| self.pg.block_on(sqlx::query(
                        "UPDATE identity_user SET totp_enabled = 0, totp_secret = NULL WHERE user_id = $1 AND deleted_at IS NULL",
                    )
                    .bind(user_id)
                    .execute(conn)))
            .map_err(pg_error)?;
        Ok(result.rows_affected() as usize)
    }
}

/// 按 `Db` 后端选择 `users` 实现：SQLite 走旧守卫，PostgreSQL 走
/// `PostgresUsersRepo`。domain 只认这一层，不再直接构造 `SqliteUsersRepo`。
/// #684 3B-2f：server 关系挂载好友目标解析复用，提升为 `pub`。
pub enum BackendUsersRepo<'a> {
    Sqlite(SqliteUsersRepo<'a>),
    Postgres(PostgresUsersRepo<'a>),
}

impl<'a> BackendUsersRepo<'a> {
    pub fn new(conn: &'a StorageConnection<'_>) -> Result<Self> {
        Ok(match crate::storage::backend_ref(conn)? {
            crate::storage::BackendRef::Sqlite(c) => Self::Sqlite(SqliteUsersRepo::new(c)),
            crate::storage::BackendRef::Postgres(p) => Self::Postgres(PostgresUsersRepo::new(p)),
        })
    }
}

impl UsersRepo for BackendUsersRepo<'_> {
    type Error = PlatformError;

    crate::domain::repo::forward_backend! {
        fn find_id_by_name(name: &str, include_deleted: bool, exclude_id: Option<&str>) -> Option<String>;
        fn load_credentials(name: &str) -> Option<UserCredentials>;
        fn load_profile(user_id: &str) -> Option<UserProfileRow>;
        fn active_exists(user_id: &str) -> bool;
        fn update_profile(user_id: &str, name: Option<&str>, avatar: Option<&str>, signature: Option<&str>) -> usize;
        fn insert(user: &NewUser<'_>) -> ();
        fn update_name(user_id: &str, name: &str) -> usize;
        fn update_avatar(user_id: &str, avatar: &str) -> usize;
        fn update_signature(user_id: &str, signature: &str) -> usize;
        fn mark_deleted(user_id: &str, deleted_at: i64) -> usize;
        fn update_password_hash(user_id: &str, phc: &str) -> usize;
        fn totp_secret(user_id: &str) -> Option<String>;
        fn totp_enabled(user_id: &str) -> bool;
        fn set_totp_secret(user_id: &str, secret: &str) -> usize;
        fn enable_totp(user_id: &str) -> usize;
        fn disable_totp(user_id: &str) -> usize;
    }
}

/// 移动端资料扩展列（gender/region/phone）。
///
/// 这三列不在 `wxlike-persistence` 的 `UsersRepo` 端口上（端口属于跨 crate
/// 契约，本轮不允许改 `crates/persistence`），因此由 platform 仓储层直接走
/// `StorageConnection` 双后端 SQL；SQLite 物理表是 `users`，PG 物理表是
/// `identity_user`（主键列名分别是 `id` / `user_id`）。
pub(in crate::domain) struct ProfileExtRow {
    pub gender: String,
    pub region: String,
    pub phone: String,
}

/// 读本人扩展资料。行不存在时返回 `None`（调用方按 NotFound 处理）。
pub(in crate::domain) fn load_profile_ext(
    c: &StorageConnection<'_>,
    user_id: &str,
) -> Result<Option<ProfileExtRow>> {
    let map = |r: &crate::storage::StorageRow<'_>| {
        Ok(ProfileExtRow {
            gender: r.get(0)?,
            region: r.get(1)?,
            phone: r.get(2)?,
        })
    };
    match c.dialect() {
        StorageDialect::Sqlite => c
            .query_row(
                "SELECT gender, region, phone FROM users WHERE id = ?1",
                crate::storage::params![user_id],
                map,
            )
            .optional(),
        StorageDialect::Postgres => c
            .query_row(
                "SELECT gender, region, phone FROM identity_user WHERE user_id = ?1",
                crate::storage::params![user_id],
                map,
            )
            .optional(),
    }
}

/// 写扩展资料。`None` = 本次补丁不含该字段（保持原值）；`Some("")` = 清空。
/// 用 `COALESCE(?N, 列)` 把"不更新"与"更新成空串"区分开，一条语句完成。
pub(in crate::domain) fn update_profile_ext(
    c: &StorageConnection<'_>,
    user_id: &str,
    gender: Option<&str>,
    region: Option<&str>,
    phone: Option<&str>,
) -> Result<()> {
    match c.dialect() {
        StorageDialect::Sqlite => {
            c.execute(
                "UPDATE users SET gender = COALESCE(?1, gender), region = COALESCE(?2, region), phone = COALESCE(?3, phone) WHERE id = ?4",
                crate::storage::params![gender, region, phone, user_id],
            )?;
        }
        StorageDialect::Postgres => {
            c.execute(
                "UPDATE identity_user SET gender = COALESCE(?1, gender), region = COALESCE(?2, region), phone = COALESCE(?3, phone) WHERE user_id = ?4",
                crate::storage::params![gender, region, phone, user_id],
            )?;
        }
    }
    Ok(())
}

/// 原子消费 TOTP 时间步（登录校验路径，#669 #11）。
///
/// 条件写 `totp_last_step IS NULL OR totp_last_step < ?step` 是防重放/并发双花的
/// 唯一权威：影响 1 行 = 赢得消费权；0 行 = 同一步已被消费（重放或并发同码）。
/// SQLite 与 PostgreSQL 语义一致（PG 直接写物理表 `identity_user`，不经过视图触发器）。
pub(in crate::domain) fn consume_totp_step(
    c: &StorageConnection<'_>,
    user_id: &str,
    step: u64,
) -> Result<bool> {
    let affected = match c.dialect() {
        StorageDialect::Sqlite => c.execute(
            "UPDATE users SET totp_last_step = ?2
             WHERE id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        )?,
        StorageDialect::Postgres => c.execute(
            "UPDATE identity_user SET totp_last_step = ?2
             WHERE user_id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        )?,
    };
    Ok(affected == 1)
}

/// 首码确认激活：同一条条件 UPDATE 里把 `totp_enabled=1` 并消费时间步（原子）。
pub(in crate::domain) fn confirm_totp_step(
    c: &StorageConnection<'_>,
    user_id: &str,
    step: u64,
) -> Result<bool> {
    let affected = match c.dialect() {
        StorageDialect::Sqlite => c.execute(
            "UPDATE users SET totp_enabled = 1, totp_last_step = ?2
             WHERE id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        )?,
        StorageDialect::Postgres => c.execute(
            "UPDATE identity_user SET totp_enabled = 1, totp_last_step = ?2
             WHERE user_id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        )?,
    };
    Ok(affected == 1)
}

/// 关闭 2FA：条件消费当前步后清空密钥与 `totp_last_step`（原子），与 Admin
/// `totp_disable` 的"消费旧步 + 复位"语义对齐。
pub(in crate::domain) fn disable_totp_step(
    c: &StorageConnection<'_>,
    user_id: &str,
    step: u64,
) -> Result<bool> {
    let affected = match c.dialect() {
        StorageDialect::Sqlite => c.execute(
            "UPDATE users SET totp_enabled = 0, totp_secret = NULL, totp_last_step = NULL
             WHERE id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        )?,
        StorageDialect::Postgres => c.execute(
            "UPDATE identity_user SET totp_enabled = 0, totp_secret = NULL, totp_last_step = NULL
             WHERE user_id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        )?,
    };
    Ok(affected == 1)
}

/// 按归一化手机号查活跃用户 id（手机号加好友解析入口）。
///
/// 只查 `deleted_at IS NULL` 的账号；注销账号不参与好友查找。
pub(in crate::domain) fn find_id_by_phone(
    c: &StorageConnection<'_>,
    phone: &str,
) -> Result<Option<String>> {
    match c.dialect() {
        StorageDialect::Sqlite => c
            .query_row(
                "SELECT id FROM users WHERE phone = ?1 AND deleted_at IS NULL",
                crate::storage::params![phone],
                |r| r.get::<_, String>(0),
            )
            .optional(),
        StorageDialect::Postgres => c
            .query_row(
                "SELECT user_id FROM identity_user WHERE phone = ?1 AND deleted_at IS NULL",
                crate::storage::params![phone],
                |r| r.get::<_, String>(0),
            )
            .optional(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        confirm_totp_step, consume_totp_step, disable_totp_step, NewUser, PostgresUsersRepo,
        SqliteUsersRepo, UsersRepo,
    };
    use crate::error::{PlatformError, Result};
    use crate::{storage::PostgresPool, Platform};

    #[test]
    fn sqlite_repo_covers_register_profile_and_delete() {
        let platform = Platform::in_memory().expect("in-memory platform");
        let db = platform.db().lock().expect("db lock");
        let repo = SqliteUsersRepo::new(&db);

        repo.insert(&NewUser {
            id: "u1",
            name: "alice",
            pw_salt: "",
            pw_hash: "phc",
            pw_rounds: 0,
            pw_algo: "argon2id",
            avatar: "",
            signature: "",
            created_at: 1,
        })
        .expect("insert");

        assert_eq!(
            repo.find_id_by_name("alice", true, None)
                .unwrap()
                .as_deref(),
            Some("u1")
        );
        assert_eq!(
            repo.load_credentials("alice").unwrap().unwrap().user_id,
            "u1"
        );
        assert_eq!(repo.load_profile("u1").unwrap().unwrap().name, "alice");
        assert!(repo.active_exists("u1").unwrap());

        assert_eq!(repo.update_name("u1", "alice2").unwrap(), 1);
        assert_eq!(repo.update_avatar("u1", "a.png").unwrap(), 1);
        assert_eq!(repo.update_signature("u1", "sig").unwrap(), 1);
        assert_eq!(
            repo.update_profile("u1", Some("alice3"), Some("a2.png"), Some("sig2"))
                .unwrap(),
            3
        );
        assert_eq!(repo.load_profile("u1").unwrap().unwrap().name, "alice3");

        assert_eq!(repo.set_totp_secret("u1", "sec").unwrap(), 1);
        assert_eq!(repo.totp_secret("u1").unwrap().as_deref(), Some("sec"));
        assert!(!repo.totp_enabled("u1").unwrap());
        assert_eq!(repo.enable_totp("u1").unwrap(), 1);
        assert!(repo.totp_enabled("u1").unwrap());
        assert_eq!(repo.disable_totp("u1").unwrap(), 1);
        assert!(repo.totp_secret("u1").unwrap().is_none());

        assert_eq!(repo.mark_deleted("u1", 99).unwrap(), 1);
        assert!(!repo.active_exists("u1").unwrap());
        assert!(repo.load_credentials("alice3").unwrap().is_none());
        assert_eq!(
            repo.find_id_by_name("alice2", false, None).unwrap(),
            None,
            "已注销行不参与活跃查询"
        );
    }

    #[test]
    fn postgres_repo_covers_register_profile_and_delete() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let pg = PostgresPool::open(&url).expect("postgres pool");
        let cleanup = || {
            pg.block_on(
                sqlx::query("DELETE FROM identity_user WHERE user_id = 'pgtest-u1'")
                    .execute(pg.pool()),
            )
            .expect("cleanup");
        };
        cleanup();

        let repo = PostgresUsersRepo::new(crate::storage::PgRef::Pool(&pg));
        repo.insert(&NewUser {
            id: "pgtest-u1",
            name: "pgtest-alice",
            pw_salt: "",
            pw_hash: "phc",
            pw_rounds: 0,
            pw_algo: "argon2id",
            avatar: "",
            signature: "",
            created_at: 1,
        })
        .expect("insert");

        assert_eq!(
            repo.find_id_by_name("pgtest-alice", true, None)
                .unwrap()
                .as_deref(),
            Some("pgtest-u1")
        );
        assert_eq!(
            repo.load_credentials("pgtest-alice")
                .unwrap()
                .unwrap()
                .user_id,
            "pgtest-u1"
        );
        assert_eq!(
            repo.load_profile("pgtest-u1").unwrap().unwrap().name,
            "pgtest-alice"
        );
        assert_eq!(repo.update_name("pgtest-u1", "pgtest-alice2").unwrap(), 1);
        assert_eq!(repo.update_avatar("pgtest-u1", "a.png").unwrap(), 1);
        assert_eq!(repo.update_signature("pgtest-u1", "sig").unwrap(), 1);
        assert_eq!(
            repo.load_profile("pgtest-u1").unwrap().unwrap().name,
            "pgtest-alice2"
        );
        assert_eq!(repo.mark_deleted("pgtest-u1", 99).unwrap(), 1);
        assert!(repo.load_credentials("pgtest-alice2").unwrap().is_none());
        assert_eq!(
            repo.find_id_by_name("pgtest-alice2", false, None).unwrap(),
            None
        );

        cleanup();
    }

    /// #669 #11：PG 条件写 `WHERE totp_last_step IS NULL OR totp_last_step < $step`
    /// 必须原子消费：同一步第二次影响 0 行（并发同码只成功一次），下一步可继续；
    /// confirm/disable 与状态翻转在同一条 UPDATE 内完成。
    #[test]
    fn postgres_totp_step_consume_is_atomic_and_rejects_replay() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let pg = PostgresPool::open(&url).expect("postgres pool");
        let cleanup = || {
            pg.block_on(
                sqlx::query("DELETE FROM identity_user WHERE user_id = 'pg-totp-u1'")
                    .execute(pg.pool()),
            )
            .expect("cleanup");
        };
        cleanup();

        let repo = PostgresUsersRepo::new(crate::storage::PgRef::Pool(&pg));
        repo.insert(&NewUser {
            id: "pg-totp-u1",
            name: "pg-totp-alice",
            pw_salt: "",
            pw_hash: "phc",
            pw_rounds: 0,
            pw_algo: "argon2id",
            avatar: "",
            signature: "",
            created_at: 1,
        })
        .expect("insert");

        let conn = crate::storage::StorageConnection::Postgres(&pg);
        assert!(consume_totp_step(&conn, "pg-totp-u1", 100).expect("first consume wins"));
        assert!(
            !consume_totp_step(&conn, "pg-totp-u1", 100).expect("same step replay loses"),
            "同一步重放必须影响 0 行"
        );
        assert!(consume_totp_step(&conn, "pg-totp-u1", 101).expect("next step wins"));

        assert!(confirm_totp_step(&conn, "pg-totp-u1", 102).expect("confirm consumes"));
        assert!(
            repo.totp_enabled("pg-totp-u1").unwrap(),
            "confirm 后必须启用"
        );
        assert!(disable_totp_step(&conn, "pg-totp-u1", 103).expect("disable consumes"));
        assert!(
            !repo.totp_enabled("pg-totp-u1").unwrap(),
            "disable 后必须关闭"
        );

        cleanup();
    }

    #[test]
    fn postgres_backend_users_repo_uses_the_outer_transaction() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let pg = PostgresPool::open(&url).expect("postgres pool");
        let cleanup = || {
            pg.block_on(
                sqlx::query("DELETE FROM identity_user WHERE user_id = 'pgtx-u1'")
                    .execute(pg.pool()),
            )
            .expect("cleanup");
        };
        cleanup();

        let result: Result<()> = pg.with_tx(|conn| {
            let repo = super::BackendUsersRepo::new(conn)?;
            repo.insert(&NewUser {
                id: "pgtx-u1",
                name: "pgtx-alice",
                pw_salt: "",
                pw_hash: "phc",
                pw_rounds: 0,
                pw_algo: "argon2id",
                avatar: "",
                signature: "",
                created_at: 1,
            })?;
            // 外层事务必须能回滚 repo 的写入；如果 repo 逃到池连接上，
            // 这条 INSERT 已经独立提交，下面的 COUNT 会是 1。
            Err(PlatformError::Storage("forced rollback".into()))
        });
        assert!(result.is_err(), "with_tx 必须把错误传出来");

        let count: i64 = pg
            .block_on(
                sqlx::query_scalar::<_, i64>(
                    "SELECT COUNT(*) FROM identity_user WHERE user_id = 'pgtx-u1'",
                )
                .fetch_one(pg.pool()),
            )
            .expect("count");
        assert_eq!(count, 0, "users repo 的写入必须跟随外层事务回滚");
        cleanup();
    }

    #[test]
    fn postgres_backend_users_repo_routes_to_postgres() {
        let Ok(url) = std::env::var("WXLIKE_TEST_PG_URL") else {
            return;
        };
        let pg = PostgresPool::open(&url).expect("postgres pool");
        let cleanup = || {
            pg.block_on(
                sqlx::query("DELETE FROM identity_user WHERE user_id = 'pgbe-u1'")
                    .execute(pg.pool()),
            )
            .expect("cleanup");
        };
        cleanup();

        let conn = crate::storage::StorageConnection::Postgres(&pg);
        let repo = super::BackendUsersRepo::new(&conn).expect("backend users repo");
        repo.insert(&NewUser {
            id: "pgbe-u1",
            name: "pgbe-alice",
            pw_salt: "",
            pw_hash: "phc",
            pw_rounds: 0,
            pw_algo: "argon2id",
            avatar: "",
            signature: "",
            created_at: 1,
        })
        .expect("insert through backend");
        assert_eq!(
            repo.find_id_by_name("pgbe-alice", true, None)
                .unwrap()
                .as_deref(),
            Some("pgbe-u1")
        );
        assert!(repo.active_exists("pgbe-u1").unwrap());
        assert_eq!(repo.update_name("pgbe-u1", "pgbe-alice2").unwrap(), 1);
        assert_eq!(repo.mark_deleted("pgbe-u1", 99).unwrap(), 1);
        assert!(!repo.active_exists("pgbe-u1").unwrap());

        cleanup();
    }
}
