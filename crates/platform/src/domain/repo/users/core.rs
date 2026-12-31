//! **仓储层**（`users`）：只干 SQL。双后端统一走 [`StorageConnection`] 的 async 端口。

use wxlike_persistence::{NewUser, UserCredentials, UserProfileRow};

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection, StorageDialect};

/// 这个用户 id 在 `users` 表里存在吗（不区分注销状态，调用方各自再判）。
/// #684 3B-2f：server 关系挂载复用，提升为 `pub`。
pub async fn user_exists(c: &StorageConnection, user_id: &str) -> Result<bool> {
    Ok(c.query_row(
        "SELECT 1 FROM users WHERE id = ?1",
        params![user_id],
        |_| Ok(1i64),
    )
    .await
    .optional()?
    .is_some())
}

pub enum BackendUsersRepo<'a> {
    Inner(&'a StorageConnection),
}

impl<'a> BackendUsersRepo<'a> {
    pub fn new(conn: &'a StorageConnection) -> Self {
        Self::Inner(conn)
    }

    fn conn(&self) -> &StorageConnection {
        match self {
            Self::Inner(c) => c,
        }
    }

    pub async fn find_id_by_name(
        &self,
        name: &str,
        include_deleted: bool,
        exclude_id: Option<&str>,
    ) -> Result<Option<String>> {
        let mut sql = String::from("SELECT id FROM users WHERE name = ?1");
        if !include_deleted {
            sql.push_str(" AND deleted_at IS NULL");
        }
        if exclude_id.is_some() {
            sql.push_str(" AND id <> ?2");
        }
        let row = if let Some(exclude) = exclude_id {
            self.conn()
                .query_row(&sql, params![name, exclude], |r| r.get::<_, String>(0))
                .await
                .optional()?
        } else {
            self.conn()
                .query_row(&sql, params![name], |r| r.get::<_, String>(0))
                .await
                .optional()?
        };
        Ok(row)
    }

    pub async fn load_credentials(&self, name: &str) -> Result<Option<UserCredentials>> {
        Ok(self
            .conn()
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
            .await
            .optional()?)
    }

    pub async fn load_profile(&self, user_id: &str) -> Result<Option<UserProfileRow>> {
        Ok(self
            .conn()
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
            .await
            .optional()?)
    }

    pub async fn active_exists(&self, user_id: &str) -> Result<bool> {
        let exists = self
            .conn()
            .query_row(
                "SELECT 1 FROM users WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id],
                |_| Ok(()),
            )
            .await
            .optional()?
            .is_some();
        Ok(exists)
    }

    pub async fn update_profile(
        &self,
        user_id: &str,
        name: Option<&str>,
        avatar: Option<&str>,
        signature: Option<&str>,
    ) -> Result<usize> {
        let mut changed = 0;
        if let Some(name) = name {
            changed += self
                .conn()
                .execute(
                    "UPDATE users SET name = ?1 WHERE id = ?2",
                    params![name, user_id],
                )
                .await?;
        }
        if let Some(avatar) = avatar {
            changed += self
                .conn()
                .execute(
                    "UPDATE users SET avatar = ?1 WHERE id = ?2",
                    params![avatar, user_id],
                )
                .await?;
        }
        if let Some(signature) = signature {
            changed += self
                .conn()
                .execute(
                    "UPDATE users SET signature = ?1 WHERE id = ?2",
                    params![signature, user_id],
                )
                .await?;
        }
        Ok(changed)
    }

    pub async fn insert(&self, user: &NewUser<'_>) -> Result<()> {
        self.conn()
            .execute(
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
            )
            .await?;
        Ok(())
    }

    pub async fn update_name(&self, user_id: &str, name: &str) -> Result<usize> {
        self.conn()
            .execute(
                "UPDATE users SET name = ?1 WHERE id = ?2",
                params![name, user_id],
            )
            .await
    }

    pub async fn update_avatar(&self, user_id: &str, avatar: &str) -> Result<usize> {
        self.conn()
            .execute(
                "UPDATE users SET avatar = ?1 WHERE id = ?2",
                params![avatar, user_id],
            )
            .await
    }

    pub async fn update_signature(&self, user_id: &str, signature: &str) -> Result<usize> {
        self.conn()
            .execute(
                "UPDATE users SET signature = ?1 WHERE id = ?2",
                params![signature, user_id],
            )
            .await
    }

    pub async fn mark_deleted(&self, user_id: &str, deleted_at: i64) -> Result<usize> {
        self.conn()
            .execute(
                "UPDATE users SET deleted_at = ?2 WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id, deleted_at],
            )
            .await
    }

    pub async fn update_password_hash(&self, user_id: &str, phc: &str) -> Result<usize> {
        self.conn()
            .execute(
                "UPDATE users SET pw_algo = 'argon2id', pw_salt = '', pw_hash = ?2, pw_rounds = 0 WHERE id = ?1",
                params![user_id, phc],
            )
            .await
    }

    pub async fn totp_secret(&self, user_id: &str) -> Result<Option<String>> {
        let secret: Option<Option<String>> = self
            .conn()
            .query_row(
                "SELECT totp_secret FROM users WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id],
                |r| r.get(0),
            )
            .await
            .optional()?;
        Ok(secret.flatten())
    }

    pub async fn totp_enabled(&self, user_id: &str) -> Result<bool> {
        let enabled: Option<i64> = self
            .conn()
            .query_row(
                "SELECT totp_enabled FROM users WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id],
                |r| r.get(0),
            )
            .await
            .optional()?;
        Ok(enabled.map(|v| v != 0).unwrap_or(false))
    }

    pub async fn set_totp_secret(&self, user_id: &str, secret: &str) -> Result<usize> {
        self.conn()
            .execute(
                "UPDATE users SET totp_secret = ?2, totp_enabled = 0 WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id, secret],
            )
            .await
    }

    pub async fn enable_totp(&self, user_id: &str) -> Result<usize> {
        self.conn()
            .execute(
                "UPDATE users SET totp_enabled = 1 WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id],
            )
            .await
    }

    pub async fn disable_totp(&self, user_id: &str) -> Result<usize> {
        self.conn()
            .execute(
                "UPDATE users SET totp_enabled = 0, totp_secret = NULL WHERE id = ?1 AND deleted_at IS NULL",
                params![user_id],
            )
            .await
    }
}

pub(in crate::domain) struct ProfileExtRow {
    pub gender: String,
    pub region: String,
    pub phone: String,
}

/// 读本人扩展资料。行不存在时返回 `None`（调用方按 NotFound 处理）。
pub(in crate::domain) async fn load_profile_ext(
    c: &StorageConnection,
    user_id: &str,
) -> Result<Option<ProfileExtRow>> {
    let map = |r: &crate::storage::StorageRow| {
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
            .await.optional(),
        StorageDialect::Postgres => c
            .query_row(
                "SELECT gender, region, phone FROM identity_user WHERE user_id = ?1",
                crate::storage::params![user_id],
                map,
            )
            .await.optional(),
    }
}

/// 写扩展资料。`None` = 本次补丁不含该字段（保持原值）；`Some("")` = 清空。
/// 用 `COALESCE(?N, 列)` 把"不更新"与"更新成空串"区分开，一条语句完成。
pub(in crate::domain) async fn update_profile_ext(
    c: &StorageConnection,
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
            ).await?;
        }
        StorageDialect::Postgres => {
            c.execute(
                "UPDATE identity_user SET gender = COALESCE(?1, gender), region = COALESCE(?2, region), phone = COALESCE(?3, phone) WHERE user_id = ?4",
                crate::storage::params![gender, region, phone, user_id],
            ).await?;
        }
    }
    Ok(())
}

/// 原子消费 TOTP 时间步（登录校验路径，#669 #11）。
///
/// 条件写 `totp_last_step IS NULL OR totp_last_step < ?step` 是防重放/并发双花的
/// 唯一权威：影响 1 行 = 赢得消费权；0 行 = 同一步已被消费（重放或并发同码）。
/// SQLite 与 PostgreSQL 语义一致（PG 直接写物理表 `identity_user`，不经过视图触发器）。
pub(in crate::domain) async fn consume_totp_step(
    c: &StorageConnection,
    user_id: &str,
    step: u64,
) -> Result<bool> {
    let affected = match c.dialect() {
        StorageDialect::Sqlite => c.execute(
            "UPDATE users SET totp_last_step = ?2
             WHERE id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        ).await?,
        StorageDialect::Postgres => c.execute(
            "UPDATE identity_user SET totp_last_step = ?2
             WHERE user_id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        ).await?,
    };
    Ok(affected == 1)
}

/// 首码确认激活：同一条条件 UPDATE 里把 `totp_enabled=1` 并消费时间步（原子）。
pub(in crate::domain) async fn confirm_totp_step(
    c: &StorageConnection,
    user_id: &str,
    step: u64,
) -> Result<bool> {
    let affected = match c.dialect() {
        StorageDialect::Sqlite => c.execute(
            "UPDATE users SET totp_enabled = 1, totp_last_step = ?2
             WHERE id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        ).await?,
        StorageDialect::Postgres => c.execute(
            "UPDATE identity_user SET totp_enabled = 1, totp_last_step = ?2
             WHERE user_id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        ).await?,
    };
    Ok(affected == 1)
}

/// 关闭 2FA：条件消费当前步后清空密钥与 `totp_last_step`（原子），与 Admin
/// `totp_disable` 的"消费旧步 + 复位"语义对齐。
pub(in crate::domain) async fn disable_totp_step(
    c: &StorageConnection,
    user_id: &str,
    step: u64,
) -> Result<bool> {
    let affected = match c.dialect() {
        StorageDialect::Sqlite => c.execute(
            "UPDATE users SET totp_enabled = 0, totp_secret = NULL, totp_last_step = NULL
             WHERE id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        ).await?,
        StorageDialect::Postgres => c.execute(
            "UPDATE identity_user SET totp_enabled = 0, totp_secret = NULL, totp_last_step = NULL
             WHERE user_id = ?1 AND deleted_at IS NULL
               AND (totp_last_step IS NULL OR totp_last_step < ?2)",
            crate::storage::params![user_id, step as i64],
        ).await?,
    };
    Ok(affected == 1)
}

/// 按归一化手机号查活跃用户 id（手机号加好友解析入口）。
///
/// 只查 `deleted_at IS NULL` 的账号；注销账号不参与好友查找。
pub async fn find_id_by_phone(
    c: &StorageConnection,
    phone: &str,
) -> Result<Option<String>> {
    match c.dialect() {
        StorageDialect::Sqlite => c
            .query_row(
                "SELECT id FROM users WHERE phone = ?1 AND deleted_at IS NULL",
                crate::storage::params![phone],
                |r| r.get::<_, String>(0),
            )
            .await.optional(),
        StorageDialect::Postgres => c
            .query_row(
                "SELECT user_id FROM identity_user WHERE phone = ?1 AND deleted_at IS NULL",
                crate::storage::params![phone],
                |r| r.get::<_, String>(0),
            )
            .await.optional(),
    }
}

#[cfg(test)]
mod tests {
    use super::{
        confirm_totp_step, consume_totp_step, disable_totp_step, BackendUsersRepo, NewUser,
    };
    use crate::error::{PlatformError, Result};
    use crate::storage::{params, StorageProfile};
    use crate::{Db, Platform};

    async fn pg_db() -> Option<Db> {
        let ok = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        Some(Db::open_profile(StorageProfile::Postgres { url: ok }, None).expect("pg db"))
    }

    #[tokio::test]
    async fn sqlite_repo_covers_register_profile_and_delete() {
        let platform = Platform::in_memory().expect("in-memory platform");
        let conn = platform.db().acquire();
        let repo = BackendUsersRepo::new(&conn);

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
        .await
        .expect("insert");
        assert_eq!(
            repo.find_id_by_name("alice", true, None).await.unwrap().as_deref(),
            Some("u1")
        );
        assert_eq!(
            repo.load_credentials("alice").await.unwrap().unwrap().user_id,
            "u1"
        );
        assert_eq!(repo.load_profile("u1").await.unwrap().unwrap().name, "alice");
        assert!(repo.active_exists("u1").await.unwrap());
        assert_eq!(repo.update_name("u1", "alice2").await.unwrap(), 1);
        assert_eq!(repo.update_avatar("u1", "a.png").await.unwrap(), 1);
        assert_eq!(repo.update_signature("u1", "sig").await.unwrap(), 1);
        assert_eq!(
            repo.update_profile("u1", Some("alice3"), Some("a2.png"), Some("sig2"))
                .await
                .unwrap(),
            3
        );
        assert_eq!(repo.load_profile("u1").await.unwrap().unwrap().name, "alice3");
        assert_eq!(repo.set_totp_secret("u1", "sec").await.unwrap(), 1);
        assert_eq!(repo.totp_secret("u1").await.unwrap().as_deref(), Some("sec"));
        assert!(!repo.totp_enabled("u1").await.unwrap());
        assert_eq!(repo.enable_totp("u1").await.unwrap(), 1);
        assert!(repo.totp_enabled("u1").await.unwrap());
        assert_eq!(repo.disable_totp("u1").await.unwrap(), 1);
        assert!(repo.totp_secret("u1").await.unwrap().is_none());
        assert_eq!(repo.mark_deleted("u1", 99).await.unwrap(), 1);
        assert!(!repo.active_exists("u1").await.unwrap());
        assert!(repo.load_credentials("alice3").await.unwrap().is_none());
        assert_eq!(
            repo.find_id_by_name("alice2", false, None).await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn postgres_repo_covers_register_profile_and_delete() {
        let Some(db) = pg_db().await else { return };
        let conn = db.acquire();
        conn.execute("DELETE FROM identity_user WHERE user_id = 'pgtest-u1'", params![])
            .await
            .ok();
        let repo = BackendUsersRepo::new(&conn);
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
        .await
        .expect("insert");
        assert_eq!(
            repo.find_id_by_name("pgtest-alice", true, None).await.unwrap().as_deref(),
            Some("pgtest-u1")
        );
        assert_eq!(
            repo.load_credentials("pgtest-alice").await.unwrap().unwrap().user_id,
            "pgtest-u1"
        );
        assert_eq!(repo.load_profile("pgtest-u1").await.unwrap().unwrap().name, "pgtest-alice");
        assert_eq!(repo.update_name("pgtest-u1", "pgtest-alice2").await.unwrap(), 1);
        assert_eq!(repo.update_avatar("pgtest-u1", "a.png").await.unwrap(), 1);
        assert_eq!(repo.update_signature("pgtest-u1", "sig").await.unwrap(), 1);
        assert_eq!(repo.load_profile("pgtest-u1").await.unwrap().unwrap().name, "pgtest-alice2");
        assert_eq!(repo.mark_deleted("pgtest-u1", 99).await.unwrap(), 1);
        assert!(repo.load_credentials("pgtest-alice2").await.unwrap().is_none());
        assert_eq!(
            repo.find_id_by_name("pgtest-alice2", false, None).await.unwrap(),
            None
        );
        conn.execute("DELETE FROM identity_user WHERE user_id = 'pgtest-u1'", params![])
            .await
            .ok();
    }

    #[tokio::test]
    async fn postgres_totp_step_consume_is_atomic_and_rejects_replay() {
        let Some(db) = pg_db().await else { return };
        let conn = db.acquire();
        conn.execute("DELETE FROM identity_user WHERE user_id = 'pg-totp-u1'", params![])
            .await
            .ok();
        let repo = BackendUsersRepo::new(&conn);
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
        .await
        .expect("insert");
        assert!(consume_totp_step(&conn, "pg-totp-u1", 100).await.expect("first consume wins"));
        assert!(!consume_totp_step(&conn, "pg-totp-u1", 100).await.expect("same step replay loses"));
        assert!(consume_totp_step(&conn, "pg-totp-u1", 101).await.expect("next step wins"));
        assert!(confirm_totp_step(&conn, "pg-totp-u1", 102).await.expect("confirm consumes"));
        assert!(repo.totp_enabled("pg-totp-u1").await.unwrap());
        assert!(disable_totp_step(&conn, "pg-totp-u1", 103).await.expect("disable consumes"));
        assert!(!repo.totp_enabled("pg-totp-u1").await.unwrap());
        conn.execute("DELETE FROM identity_user WHERE user_id = 'pg-totp-u1'", params![])
            .await
            .ok();
    }

    #[tokio::test]
    async fn postgres_backend_users_repo_uses_the_outer_transaction() {
        let Some(db) = pg_db().await else { return };
        let result: Result<()> = db
            .with_tx(|conn| async move {
                let repo = super::BackendUsersRepo::new(&conn);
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
                })
                .await?;
                Err(PlatformError::Storage("forced rollback".into()))
            })
            .await;
        assert!(result.is_err());
        let conn = db.acquire();
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM identity_user WHERE user_id = 'pgtx-u1'",
                params![],
                |r| r.get(0),
            )
            .await
            .expect("count");
        assert_eq!(count, 0);
        conn.execute("DELETE FROM identity_user WHERE user_id = 'pgtx-u1'", params![])
            .await
            .ok();
    }

    #[tokio::test]
    async fn postgres_backend_users_repo_routes_to_postgres() {
        let Some(db) = pg_db().await else { return };
        let conn = db.acquire();
        conn.execute("DELETE FROM identity_user WHERE user_id = 'pgbe-u1'", params![])
            .await
            .ok();
        let repo = BackendUsersRepo::new(&conn);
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
        .await
        .expect("insert through backend");
        assert_eq!(
            repo.find_id_by_name("pgbe-alice", true, None).await.unwrap().as_deref(),
            Some("pgbe-u1")
        );
        assert!(repo.active_exists("pgbe-u1").await.unwrap());
        conn.execute("DELETE FROM identity_user WHERE user_id = 'pgbe-u1'", params![])
            .await
            .ok();
    }
}
