//! **仓储层**（`sessions`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。
//!
//! # 端口化现状（G00-04 S2，2026-12-03）
//!
//! `SessionsRepo` 单一端口定义在 `wxlike-persistence`；本文件提供
//! `SqliteSessionsRepo`（rusqlite）与 `PostgresSessionsRepo`（sqlx，物理表
//! `identity_session_token`），由 `BackendSessionsRepo` 按 `StorageConnection`
//! 后端选择；identity 刷新链 / step-up 的端口适配（`issue_refresh`、
//! `grant_step_up` 等）也在本文件。crates/platform 共 38 个 repo 文件已接
//! `StorageConnection`。PG 集成测试是普通 `#[test]`：开头读 `WXLIKE_TEST_PG_URL`，
//! 未设置时直接 return（无 PG 即跳过）；设置后连真实 PostgreSQL 跑，CI 入口见
//! `ci/jobs/build/pg_platform_tests.sh`。

use wxlike_persistence::{NewSession, SessionRecord};

use crate::error::{PlatformError, Result};
use crate::storage::{params, OptionalExt as _, StorageConnection, StorageDialect, StorageRow};
use wxlike_identity::refresh;
use wxlike_identity::sqlport::{ColKind, SqlExec as _, SqlParam, SqlValue};

/// 会话仓储：双后端统一走 [`StorageConnection`] 的 async 端口。
pub(in crate::domain) struct BackendSessionsRepo<'a> {
    conn: &'a StorageConnection,
}

#[allow(dead_code)] // repo 方法由会话域与 PG 集成测试共用，部分仅在 test 目标调用
impl<'a> BackendSessionsRepo<'a> {
    pub(in crate::domain) fn new(conn: &'a StorageConnection) -> Self {
        Self { conn }
    }

    fn table(&self) -> &'static str {
        session_table(self.conn)
    }

    pub(in crate::domain) async fn insert(&self, s: &NewSession<'_>) -> Result<()> {
        let sql = format!(
            "INSERT INTO {}(token, user_id, created_at, expires_at, sid, device_id, device_name, ip, last_seen, audience)
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            self.table()
        );
        self.conn
            .execute(
                &sql,
                params![
                    s.token,
                    s.user_id,
                    s.created_at,
                    s.expires_at,
                    s.sid,
                    s.device_id,
                    s.device_name,
                    s.ip,
                    s.last_seen,
                    s.audience
                ],
            )
            .await?;
        Ok(())
    }

    pub(in crate::domain) async fn find_by_token(
        &self,
        token: &str,
    ) -> Result<Option<SessionRecord>> {
        let sql = format!(
            "SELECT token, user_id, sid, device_id, device_name, ip, created_at, expires_at, last_seen, audience
             FROM {} WHERE token = ?1",
            self.table()
        );
        self.conn
            .query_row(&sql, params![token], row_record)
            .await
            .optional()
    }

    pub(in crate::domain) async fn sid_by_token(&self, token: &str) -> Result<Option<String>> {
        let sql = format!("SELECT sid FROM {} WHERE token = ?1", self.table());
        let sid: Option<Option<String>> = self
            .conn
            .query_row(&sql, params![token], |r| r.get(0))
            .await
            .optional()?;
        Ok(sid.flatten())
    }

    pub(in crate::domain) async fn device_id_by_token(
        &self,
        token: &str,
    ) -> Result<Option<Option<String>>> {
        let sql = format!("SELECT device_id FROM {} WHERE token = ?1", self.table());
        let device: Option<Option<String>> = self
            .conn
            .query_row(&sql, params![token], |r| r.get(0))
            .await
            .optional()?;
        Ok(device)
    }

    pub(in crate::domain) async fn count_for_user(&self, user_id: &str) -> Result<i64> {
        let sql = format!("SELECT COUNT(*) FROM {} WHERE user_id = ?1", self.table());
        let n = self
            .conn
            .query_row(&sql, params![user_id], |r| r.get(0))
            .await?;
        Ok(n)
    }

    pub(in crate::domain) async fn device_name_by_sid(&self, sid: &str) -> Result<Option<String>> {
        let sql = format!("SELECT device_name FROM {} WHERE sid = ?1", self.table());
        let name: Option<String> = self
            .conn
            .query_row(&sql, params![sid], |r| r.get(0))
            .await
            .optional()?;
        Ok(name.filter(|v| !v.is_empty()))
    }

    pub(in crate::domain) async fn list_for_user(
        &self,
        user_id: &str,
        now: i64,
    ) -> Result<Vec<SessionRecord>> {
        let t = self.table();
        self.conn
            .execute(
                &format!("DELETE FROM {t} WHERE user_id = ?1 AND expires_at <= ?2"),
                params![user_id, now],
            )
            .await?;
        let stmt = self
            .conn
            .prepare(&format!(
                "SELECT token, user_id, sid, device_id, device_name, ip, created_at, expires_at, last_seen, audience
                 FROM {t} WHERE user_id = ?1 ORDER BY last_seen DESC, created_at DESC"
            ))
            ?;
        let rows = stmt
            .query_map(params![user_id], row_record)
            .await?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub(in crate::domain) async fn delete_by_token(&self, token: &str) -> Result<usize> {
        self.conn
            .execute(
                &format!("DELETE FROM {} WHERE token = ?1", self.table()),
                params![token],
            )
            .await
    }

    pub(in crate::domain) async fn delete_by_user(&self, user_id: &str) -> Result<usize> {
        self.conn
            .execute(
                &format!("DELETE FROM {} WHERE user_id = ?1", self.table()),
                params![user_id],
            )
            .await
    }

    pub(in crate::domain) async fn delete_expired_batch(
        &self,
        now: i64,
        limit: i64,
    ) -> Result<usize> {
        let t = self.table();
        self.conn
            .execute(
                &format!(
                    "DELETE FROM {t} WHERE token IN (
                         SELECT token FROM {t} WHERE expires_at <= ?1 LIMIT ?2)"
                ),
                params![now, limit],
            )
            .await
    }

    pub(in crate::domain) async fn revoke_by_sid(&self, user_id: &str, sid: &str) -> Result<usize> {
        self.conn
            .execute(
                &format!(
                    "DELETE FROM {} WHERE user_id = ?1 AND sid = ?2",
                    self.table()
                ),
                params![user_id, sid],
            )
            .await
    }

    pub(in crate::domain) async fn revoke_others(
        &self,
        user_id: &str,
        keep_token: &str,
    ) -> Result<usize> {
        self.conn
            .execute(
                &format!(
                    "DELETE FROM {} WHERE user_id = ?1 AND token <> ?2",
                    self.table()
                ),
                params![user_id, keep_token],
            )
            .await
    }

    pub(in crate::domain) async fn update_sid(&self, token: &str, sid: &str) -> Result<usize> {
        self.conn
            .execute(
                &format!("UPDATE {} SET sid = ?2 WHERE token = ?1", self.table()),
                params![token, sid],
            )
            .await
    }

    pub(in crate::domain) async fn delete_by_sid_except_token(
        &self,
        sid: &str,
        token: &str,
    ) -> Result<usize> {
        self.conn
            .execute(
                &format!(
                    "DELETE FROM {} WHERE sid = ?1 AND token <> ?2",
                    self.table()
                ),
                params![sid, token],
            )
            .await
    }

    pub(in crate::domain) async fn delete_by_device(
        &self,
        user_id: &str,
        device_id: &str,
    ) -> Result<usize> {
        self.conn
            .execute(
                &format!(
                    "DELETE FROM {} WHERE user_id = ?1 AND device_id = ?2",
                    self.table()
                ),
                params![user_id, device_id],
            )
            .await
    }

    pub(in crate::domain) async fn touch(&self, token: &str, now: i64) -> Result<usize> {
        self.conn
            .execute(
                &format!(
                    "UPDATE {} SET last_seen = ?2 WHERE token = ?1",
                    self.table()
                ),
                params![token, now],
            )
            .await
    }
}

/// 治理闸门的双后端版本：PG 直接读 `identity_user_governance`，SQLite 仍走
/// identity 的既有实现。无行 = active；`disabled` 或未到期的 `suspended` 拒绝。
pub(in crate::domain) async fn ensure_active_port(
    c: &StorageConnection,
    user_id: &str,
    now: i64,
) -> Result<()> {
    wxlike_identity::governance::ensure_user_active_with(c, user_id, now)
        .await
        .map_err(|err| match err {
            wxlike_identity::IdError::Forbidden(_) => PlatformError::Forbidden,
            other => other.into(),
        })
}

/// 认证入口专用查询：会话有效且账号未注销，才返回 `user_id`。
///
/// 与 `find_by_token` 分开：后者是设备管理面的纯会话读取，不关心账号状态；
/// 认证咽喉必须把 `users.deleted_at` 和过期判定放进**同一条 SQL**，避免
/// "先查会话、再查账号"之间被注销事务插队。过期行顺手删除，和旧实现一致。
///
/// #636 P1 两处收紧：
/// * `s.audience = 'user'`：平台会话咽喉只接受 user audience；admin audience
///   会话走独立的 admin 认证面，不能被普通 `actor_or_response`/`Authed` 当成用户身份。
/// * 有效期内再过 `ensure_active_port` 治理闸门：`disabled`/未到期 `suspended`
///   账号的既有会话一律认证失败（`Ok(None)` → 401），不能只在登录签发时拦。
pub(in crate::domain) async fn lookup_live(
    c: &crate::storage::StorageConnection,
    token: &str,
    now: i64,
) -> Result<Option<String>> {
    let row: Option<(String, i64)> = c
        .query_row(
            "SELECT s.user_id, s.expires_at FROM sessions s
             JOIN users u ON u.id = s.user_id
             WHERE s.token = ?1 AND u.deleted_at IS NULL AND s.audience = 'user'",
            crate::storage::params![token],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )
        .await
        .optional()?;
    match row {
        Some((user_id, expires)) if expires > now => {
            // 封禁按认证失败处理（不回 500）；其余存储错误继续上抛。
            match ensure_active_port(c, &user_id, now).await {
                Ok(()) => Ok(Some(user_id)),
                Err(PlatformError::Forbidden) => Ok(None),
                Err(err) => Err(err),
            }
        }
        Some(_) => {
            c.execute(
                "DELETE FROM sessions WHERE token = ?1",
                crate::storage::params![token],
            )
            .await?;
            Ok(None)
        }
        None => Ok(None),
    }
}

fn row_record(r: &StorageRow) -> Result<SessionRecord> {
    Ok(SessionRecord {
        token: r.get(0)?,
        user_id: r.get(1)?,
        sid: r.get(2)?,
        device_id: r.get(3)?,
        device_name: r.get(4)?,
        ip: r.get(5)?,
        created_at: r.get(6)?,
        expires_at: r.get(7)?,
        last_seen: r.get(8)?,
        audience: r.get(9)?,
    })
}

/// 首枚刷新令牌（默认 user audience）：SQL 在 identity `refresh::issue_with`，
/// 这里只做端口适配。
// 生产门面走 `issue_refresh_audience`（可指定 user/admin）；本默认 audience 适配
// 目前仅同文件测试调用，保留以维持端口对称，故对 lib 构建的 dead_code 定向豁免。
#[allow(dead_code)]
pub(in crate::domain) async fn issue_refresh(
    conn: &StorageConnection,
    user_id: &str,
    sid: &str,
    device_id: &str,
    now: i64,
) -> Result<String> {
    issue_refresh_audience(
        conn,
        user_id,
        sid,
        device_id,
        wxlike_identity::Audience::User,
        now,
    )
    .await
}

/// 首枚刷新令牌，audience 可参数化（`user` / `admin`）；同一 `identity_refresh` 表。
pub(in crate::domain) async fn issue_refresh_audience(
    conn: &StorageConnection,
    user_id: &str,
    sid: &str,
    device_id: &str,
    audience: wxlike_identity::Audience,
    now: i64,
) -> Result<String> {
    Ok(refresh::issue_default_with(conn, user_id, sid, device_id, audience, now).await?)
}

/// 作废一台设备的刷新链。
pub(in crate::domain) async fn revoke_device_refresh(
    conn: &StorageConnection,
    user_id: &str,
    device_id: &str,
    now: i64,
) -> Result<usize> {
    Ok(refresh::revoke_device_with(conn, user_id, device_id, now).await?)
}

/// 作废一个 sid 的刷新链。
pub(in crate::domain) async fn revoke_sid_refresh(
    conn: &StorageConnection,
    sid: &str,
    now: i64,
) -> Result<usize> {
    Ok(refresh::revoke_sid_with(conn, sid, now).await?)
}

/// 授予一次 step-up（SQL 在 identity `step_up::grant_with`）。
pub(in crate::domain) async fn grant_step_up(
    conn: &StorageConnection,
    user_id: &str,
    sid: &str,
    purpose: &str,
    now: i64,
) -> Result<i64> {
    Ok(wxlike_identity::step_up::grant_default_with(conn, user_id, sid, purpose, now).await?)
}

/// 消费一次 step-up。
pub(in crate::domain) async fn consume_step_up(
    conn: &StorageConnection,
    user_id: &str,
    sid: &str,
    purpose: &str,
    now: i64,
) -> Result<()> {
    Ok(wxlike_identity::step_up::consume_with(conn, user_id, sid, purpose, now).await?)
}

/// 清空一个账号的全部 step-up。
// 保留理由（G00-04 S5–S6）：这是 identity `step_up::revoke_all_with` 的
// StorageConnection 端口适配，供 domain 层在「登出 / 改密清空 step-up」链路接入；
// 截至 2026-12-03 `cargo check --all-targets` 确认 domain 调用点尚未迁移（零引用）。
// 仅对本 item 显式允许 dead_code，不恢复模块级 `#![allow(dead_code)]`；
// 待 domain 接入后删除本属性，若确认废弃则连同本函数一并删除。
#[allow(dead_code)]
pub(in crate::domain) async fn revoke_all_step_up(
    conn: &StorageConnection,
    user_id: &str,
) -> Result<usize> {
    Ok(wxlike_identity::step_up::revoke_all_with(conn, user_id).await?)
}

/// 会话的设备名：SQL 与行宽度在本函数；只做存储端口翻译。
pub(in crate::domain) async fn device_name_by_sid(
    conn: &StorageConnection,
    sid: &str,
) -> Result<Option<String>> {
    let sql = format!(
        "SELECT device_name FROM {} WHERE sid = ?1",
        session_table(conn)
    );
    let row = conn
        .query(
            &sql,
            &[SqlParam::Text(sid.to_string())],
            &[ColKind::OptText],
        )
        .await?;
    let Some(values) = row else {
        return Ok(None);
    };
    let name = values
        .into_iter()
        .next()
        .ok_or(PlatformError::Storage("device_name row width".into()))?
        .into_text()?;
    Ok(Some(name).filter(|v| !v.is_empty()))
}

/// 会话表的物理名：SQLite 用平台 `sessions`，PG 用 M014 的 `identity_session_token`。
fn session_table(conn: &StorageConnection) -> &'static str {
    match conn.dialect() {
        StorageDialect::Sqlite => "sessions",
        StorageDialect::Postgres => "identity_session_token",
    }
}

/// 会话行里的设备 id；`None` = 行不存在，`Some(None)` = 行在但字段为空。
pub(in crate::domain) async fn device_id_by_token(
    conn: &StorageConnection,
    token: &str,
) -> Result<Option<Option<String>>> {
    let sql = format!(
        "SELECT device_id FROM {} WHERE token = ?1",
        session_table(conn)
    );
    let row = conn
        .query(
            &sql,
            &[SqlParam::Text(token.to_string())],
            &[ColKind::OptText],
        )
        .await?;
    let Some(values) = row else {
        return Ok(None);
    };
    let value = values
        .into_iter()
        .next()
        .ok_or(PlatformError::Storage("device_id row width".into()))?;
    Ok(Some(match value {
        SqlValue::Null => None,
        other => Some(other.into_text()?),
    }))
}

/// 新访问会话沿用链上的 sid。
pub(in crate::domain) async fn update_sid(
    conn: &StorageConnection,
    token: &str,
    sid: &str,
) -> Result<usize> {
    let sql = format!(
        "UPDATE {} SET sid = ?2 WHERE token = ?1",
        session_table(conn)
    );
    Ok(conn
        .exec(
            &sql,
            &[
                SqlParam::Text(token.to_string()),
                SqlParam::Text(sid.to_string()),
            ],
        )
        .await?)
}

/// 同一 sid 只保留当前 token，其余会话行清掉。
pub(in crate::domain) async fn delete_by_sid_except_token(
    conn: &StorageConnection,
    sid: &str,
    token: &str,
) -> Result<usize> {
    let sql = format!(
        "DELETE FROM {} WHERE sid = ?1 AND token <> ?2",
        session_table(conn)
    );
    Ok(conn
        .exec(
            &sql,
            &[
                SqlParam::Text(sid.to_string()),
                SqlParam::Text(token.to_string()),
            ],
        )
        .await?)
}

#[cfg(test)]
mod tests {
    use super::{lookup_live, BackendSessionsRepo};
    use crate::error::{PlatformError, Result};
    use crate::storage::{params, StorageConnection, StorageProfile};
    use crate::{Db, Platform};
    use wxlike_persistence::NewSession;

    async fn count(conn: &StorageConnection, sql: &str) -> i64 {
        conn.query_row(sql, params![], |r| r.get(0))
            .await
            .expect("count")
    }

    async fn fresh_sessions_platform() -> (Platform, String) {
        let platform = Platform::in_memory().expect("in-memory platform");
        let user_id = platform
            .register("sessions-tester", "pw123456")
            .await
            .expect("register");
        (platform, user_id)
    }

    async fn seed_session(
        repo: &BackendSessionsRepo<'_>,
        user_id: &str,
        token: &str,
        expires_at: i64,
        device_id: &str,
    ) {
        repo.insert(&NewSession {
            token,
            user_id,
            created_at: 1,
            expires_at,
            sid: Some(token),
            device_id,
            device_name: "phone",
            ip: "127.0.0.1",
            last_seen: 1,
            audience: "user",
        })
        .await
        .expect("seed session");
    }

    #[tokio::test]
    async fn sqlite_repo_covers_insert_list_touch_and_revoke() {
        let platform = Platform::in_memory().expect("in-memory platform");
        let user_id = platform
            .register("alice", "pw123456")
            .await
            .expect("register");
        let conn = platform.db().acquire();
        let repo = BackendSessionsRepo::new(&conn);

        repo.insert(&NewSession {
            token: "t1",
            user_id: &user_id,
            created_at: 1,
            expires_at: 100,
            sid: Some("s1"),
            device_id: "d1",
            device_name: "phone",
            ip: "127.0.0.1",
            last_seen: 1,
            audience: "user",
        })
        .await
        .expect("insert");

        assert_eq!(
            repo.find_by_token("t1")
                .await
                .unwrap()
                .unwrap()
                .sid
                .as_deref(),
            Some("s1")
        );
        assert_eq!(
            repo.sid_by_token("t1").await.unwrap().as_deref(),
            Some("s1")
        );
        assert_eq!(
            repo.device_name_by_sid("s1").await.unwrap().as_deref(),
            Some("phone")
        );
        assert_eq!(
            repo.device_id_by_token("t1").await.unwrap(),
            Some(Some("d1".to_string()))
        );
        assert_eq!(repo.count_for_user(&user_id).await.unwrap(), 1);
        assert_eq!(repo.list_for_user(&user_id, 0).await.unwrap().len(), 1);
        conn.execute(
            "INSERT INTO identity_session_meta(
                sid, user_id, auth_level, features, serial, issued_at, expires_at
             ) VALUES('s1', ?1, 'auth', '', 0, 1, 100)",
            params![user_id],
        )
        .await
        .expect("insert meta");
        assert_eq!(repo.touch("t1", 50).await.unwrap(), 1);
        assert_eq!(
            repo.find_by_token("t1").await.unwrap().unwrap().last_seen,
            50
        );
        assert_eq!(repo.revoke_by_sid(&user_id, "s1").await.unwrap(), 1);
        assert!(repo.find_by_token("t1").await.unwrap().is_none());
        let meta = count(
            &conn,
            "SELECT COUNT(*) FROM identity_session_meta WHERE sid = 's1'",
        )
        .await;
        assert_eq!(meta, 0, "revoke must clean the sidecar");
        assert_eq!(repo.count_for_user(&user_id).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn lookup_live_accepts_user_audience_and_rejects_admin_audience() {
        let platform = Platform::in_memory().expect("in-memory platform");
        let user_id = platform
            .register("audience-tester", "pw123456")
            .await
            .expect("register");
        let conn = platform.db().acquire();
        let repo = BackendSessionsRepo::new(&conn);
        for (token, audience) in [("user-token", "user"), ("admin-token", "admin")] {
            repo.insert(&NewSession {
                token,
                user_id: &user_id,
                created_at: 1,
                expires_at: 10_000,
                sid: Some(token),
                device_id: "d1",
                device_name: "phone",
                ip: "127.0.0.1",
                last_seen: 1,
                audience,
            })
            .await
            .expect("seed session");
        }

        assert_eq!(
            lookup_live(&conn, "user-token", 100)
                .await
                .unwrap()
                .as_deref(),
            Some(user_id.as_str())
        );
        assert_eq!(lookup_live(&conn, "admin-token", 100).await.unwrap(), None);
    }

    #[tokio::test]
    async fn delete_expired_batch_limit_zero_deletes_nothing() {
        let (platform, user_id) = fresh_sessions_platform().await;
        let conn = platform.db().acquire();
        let repo = BackendSessionsRepo::new(&conn);
        seed_session(&repo, &user_id, "z1", 10, "d1").await;
        seed_session(&repo, &user_id, "z2", 20, "d2").await;
        seed_session(&repo, &user_id, "z3", 30, "d3").await;
        seed_session(&repo, &user_id, "live", 200, "d4").await;
        assert_eq!(repo.delete_expired_batch(100, 0).await.unwrap(), 0);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions").await, 4);
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM sessions WHERE expires_at <= 100"
            )
            .await,
            3
        );
    }

    #[tokio::test]
    async fn delete_expired_batch_limit_one_caps_each_batch() {
        let (platform, user_id) = fresh_sessions_platform().await;
        let conn = platform.db().acquire();
        let repo = BackendSessionsRepo::new(&conn);
        seed_session(&repo, &user_id, "e1", 10, "d1").await;
        seed_session(&repo, &user_id, "e2", 20, "d2").await;
        seed_session(&repo, &user_id, "e3", 30, "d3").await;
        for want in [2, 1, 0] {
            assert_eq!(repo.delete_expired_batch(100, 1).await.unwrap(), 1);
            assert_eq!(
                count(
                    &conn,
                    "SELECT COUNT(*) FROM sessions WHERE expires_at <= 100"
                )
                .await,
                want
            );
        }
        assert_eq!(repo.delete_expired_batch(100, 1).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn delete_expired_batch_limit_above_count_deletes_all_expired_keeps_live() {
        let (platform, user_id) = fresh_sessions_platform().await;
        let conn = platform.db().acquire();
        let repo = BackendSessionsRepo::new(&conn);
        seed_session(&repo, &user_id, "e1", 10, "d1").await;
        seed_session(&repo, &user_id, "e2", 20, "d2").await;
        seed_session(&repo, &user_id, "live", 200, "d3").await;
        assert_eq!(repo.delete_expired_batch(100, 1000).await.unwrap(), 2);
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM sessions WHERE expires_at <= 100"
            )
            .await,
            0
        );
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions").await, 1);
        assert!(repo.find_by_token("live").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn delete_expired_batch_repeated_batches_drain_all_without_stuck_rows() {
        let (platform, user_id) = fresh_sessions_platform().await;
        let conn = platform.db().acquire();
        let repo = BackendSessionsRepo::new(&conn);
        const EXPIRED: i64 = 20;
        for i in 0..EXPIRED {
            seed_session(&repo, &user_id, &format!("e{i:02}"), 10 + i, "d").await;
        }
        seed_session(&repo, &user_id, "live-a", 200, "d").await;
        seed_session(&repo, &user_id, "live-b", 300, "d").await;
        let mut total = 0usize;
        for _ in 0..100 {
            let n = repo.delete_expired_batch(100, 3).await.unwrap();
            assert!(n <= 3);
            total += n;
            if n == 0 {
                break;
            }
        }
        assert_eq!(total, EXPIRED as usize);
        assert_eq!(count(&conn, "SELECT COUNT(*) FROM sessions").await, 2);
        assert!(repo.find_by_token("live-a").await.unwrap().is_some());
        assert!(repo.find_by_token("live-b").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn sqlite_sessions_repo_failed_transaction_rolls_back_without_half_row() {
        let (platform, user_id) = fresh_sessions_platform().await;
        let db = platform.db();
        let outcome: Result<()> = db
            .with_tx(|port| async move {
                let repo = BackendSessionsRepo::new(&port);
                let session = NewSession {
                    token: "tx-half-1",
                    user_id: &user_id,
                    created_at: 1,
                    expires_at: 100,
                    sid: Some("tx-sid"),
                    device_id: "d1",
                    device_name: "phone",
                    ip: "127.0.0.1",
                    last_seen: 1,
                    audience: "user",
                };
                repo.insert(&session).await?;
                let duplicate = repo.insert(&session).await;
                assert!(duplicate.is_err(), "重复 token 必须触发唯一约束错误");
                Err(PlatformError::Storage(
                    "forced rollback after constraint failure".into(),
                ))
            })
            .await;
        assert!(outcome.is_err(), "with_tx 必须把事务失败传出");
        let conn = db.acquire();
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM sessions WHERE token = 'tx-half-1'"
            )
            .await,
            0
        );
    }

    #[tokio::test]
    async fn device_id_by_token_outer_none_when_token_row_absent() {
        let (platform, _user_id) = fresh_sessions_platform().await;
        let conn = platform.db().acquire();
        let repo = BackendSessionsRepo::new(&conn);
        assert!(repo
            .device_id_by_token("no-such-token")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn device_id_by_token_existing_empty_device_id_is_preserved_as_some_some_empty() {
        let (platform, user_id) = fresh_sessions_platform().await;
        let conn = platform.db().acquire();
        let repo = BackendSessionsRepo::new(&conn);
        seed_session(&repo, &user_id, "empty-dev", 100, "").await;
        let got = repo.device_id_by_token("empty-dev").await.unwrap();
        assert_eq!(got, Some(Some(String::new())));
    }

    #[tokio::test]
    async fn free_device_id_by_token_distinguishes_absent_and_empty_row() {
        let (platform, user_id) = fresh_sessions_platform().await;
        let db = platform.db();
        let absent = super::device_id_by_token(&db.acquire(), "missing-token")
            .await
            .expect("query");
        assert!(absent.is_none());
        let conn = db.acquire();
        seed_session(
            &BackendSessionsRepo::new(&conn),
            &user_id,
            "free-empty",
            100,
            "",
        )
        .await;
        let present = super::device_id_by_token(&conn, "free-empty")
            .await
            .expect("query");
        assert_eq!(present, Some(Some(String::new())));
    }

    async fn pg_db() -> Option<Db> {
        let ok = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        Some(Db::open_profile(StorageProfile::Postgres { url: ok }, None).expect("pg db"))
    }

    #[tokio::test]
    async fn postgres_repo_covers_insert_list_touch_and_revoke() {
        let Some(db) = pg_db().await else { return };
        let conn = db.acquire();
        for sql in [
            "DELETE FROM identity_session_token WHERE user_id = 'pgtest-s1'",
            "DELETE FROM identity_user WHERE user_id = 'pgtest-s1'",
            "DELETE FROM identity_session_token WHERE expires_at <= 200",
            "INSERT INTO identity_user(user_id, name, pw_hash, created_at)
             VALUES('pgtest-s1', 'pgtest-session', 'phc', 1)",
        ] {
            conn.execute(sql, params![]).await.expect(sql);
        }
        let repo = BackendSessionsRepo::new(&conn);
        repo.insert(&NewSession {
            token: "pgtest-t1",
            user_id: "pgtest-s1",
            created_at: 1,
            expires_at: 100,
            sid: Some("pgtest-sid1"),
            device_id: "d1",
            device_name: "phone",
            ip: "127.0.0.1",
            last_seen: 1,
            audience: "user",
        })
        .await
        .expect("insert");
        assert_eq!(
            repo.find_by_token("pgtest-t1")
                .await
                .unwrap()
                .unwrap()
                .sid
                .as_deref(),
            Some("pgtest-sid1")
        );
        assert_eq!(repo.list_for_user("pgtest-s1", 0).await.unwrap().len(), 1);
        assert_eq!(repo.touch("pgtest-t1", 50).await.unwrap(), 1);
        conn.execute(
            "INSERT INTO identity_session_meta(
                 sid, user_id, auth_level, features, serial, issued_at, expires_at
             ) VALUES('pgtest-sid1', 'pgtest-s1', 'auth', '', 0, 1, 100)
             ON CONFLICT (sid) DO NOTHING",
            params![],
        )
        .await
        .expect("seed meta");
        assert_eq!(repo.delete_expired_batch(200, 10).await.unwrap(), 1);
        assert!(repo.find_by_token("pgtest-t1").await.unwrap().is_none());
        let meta = count(
            &conn,
            "SELECT COUNT(*) FROM identity_session_meta WHERE sid = 'pgtest-sid1'",
        )
        .await;
        assert_eq!(meta, 0);
        conn.execute(
            "DELETE FROM identity_session_token WHERE user_id = 'pgtest-s1'",
            params![],
        )
        .await
        .ok();
        conn.execute(
            "DELETE FROM identity_user WHERE user_id = 'pgtest-s1'",
            params![],
        )
        .await
        .ok();
    }

    #[tokio::test]
    async fn postgres_backend_sessions_repo_uses_the_outer_transaction() {
        let Some(db) = pg_db().await else { return };
        let conn = db.acquire();
        conn.execute(
            "INSERT INTO identity_user(user_id, name, pw_hash, created_at)
             VALUES ('pgtx-s1', 'pgtx-session', 'x', 1)",
            params![],
        )
        .await
        .expect("seed user");
        drop(conn);
        let result: Result<()> = db
            .with_tx(|conn| async move {
                let repo = super::BackendSessionsRepo::new(&conn);
                repo.insert(&NewSession {
                    token: "pgtx-t1",
                    user_id: "pgtx-s1",
                    created_at: 1,
                    expires_at: 100,
                    sid: Some("pgtx-sid1"),
                    device_id: "d1",
                    device_name: "phone",
                    ip: "127.0.0.1",
                    last_seen: 1,
                    audience: "user",
                })
                .await?;
                Err(PlatformError::Storage("forced rollback".into()))
            })
            .await;
        assert!(result.is_err());
        let conn = db.acquire();
        assert_eq!(
            count(
                &conn,
                "SELECT COUNT(*) FROM identity_session_token WHERE user_id = 'pgtx-s1'"
            )
            .await,
            0
        );
        conn.execute(
            "DELETE FROM identity_session_token WHERE user_id = 'pgtx-s1'",
            params![],
        )
        .await
        .ok();
        conn.execute(
            "DELETE FROM identity_user WHERE user_id = 'pgtx-s1'",
            params![],
        )
        .await
        .ok();
    }

    #[tokio::test]
    async fn postgres_backend_sessions_repo_routes_to_postgres() {
        let Some(db) = pg_db().await else { return };
        let conn = db.acquire();
        conn.execute(
            "INSERT INTO identity_user(user_id, name, pw_hash, created_at)
             VALUES ('pgbe-s1', 'pgbe-session', 'x', 1)",
            params![],
        )
        .await
        .ok();
        let repo = BackendSessionsRepo::new(&conn);
        repo.insert(&NewSession {
            token: "pgbe-t1",
            user_id: "pgbe-s1",
            created_at: 1,
            expires_at: 100,
            sid: Some("pgbe-sid1"),
            device_id: "d1",
            device_name: "phone",
            ip: "127.0.0.1",
            last_seen: 1,
            audience: "user",
        })
        .await
        .expect("insert");
        assert!(repo.find_by_token("pgbe-t1").await.unwrap().is_some());
        conn.execute(
            "DELETE FROM identity_session_token WHERE user_id = 'pgbe-s1'",
            params![],
        )
        .await
        .ok();
        conn.execute(
            "DELETE FROM identity_user WHERE user_id = 'pgbe-s1'",
            params![],
        )
        .await
        .ok();
    }
}
