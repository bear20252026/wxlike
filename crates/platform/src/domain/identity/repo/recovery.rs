//! **仓储层**（`recovery`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

pub(in crate::domain) async fn insert_captcha(
    c: &StorageConnection,
    id: &str,
    answer_hash: &str,
    now: i64,
    expires_at: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO captcha(id, answer_hash, created_at, expires_at, used)
         VALUES(?1, ?2, ?3, ?4, 0)",
        params![id, answer_hash, now, expires_at],
    )
    .await?;
    Ok(())
}

pub(in crate::domain) struct CaptchaRow {
    pub(crate) answer_hash: String,
    pub(crate) expires_at: i64,
    pub(crate) used: i64,
}

pub(in crate::domain) async fn captcha_row(
    c: &StorageConnection,
    id: &str,
) -> Result<Option<CaptchaRow>> {
    c.query_row(
        "SELECT answer_hash, expires_at, used FROM captcha WHERE id = ?1",
        params![id],
        |r| {
            Ok(CaptchaRow {
                answer_hash: r.get(0)?,
                expires_at: r.get(1)?,
                used: r.get(2)?,
            })
        },
    )
    .await
    .optional()
}

/// 原子消费验证码：仅当 `used = 0` 时置 1，返回是否真正消费成功。
/// 并发双提交只有一个 affected=1，另一个得到 `false`（#654 HIGH 9 非原子复用）。
pub(in crate::domain) async fn consume_captcha(c: &StorageConnection, id: &str) -> Result<bool> {
    let affected = c
        .execute(
            "UPDATE captcha SET used = 1 WHERE id = ?1 AND used = 0",
            params![id],
        )
        .await?;
    Ok(affected > 0)
}

pub(in crate::domain) async fn upsert_recovery_code(
    c: &StorageConnection,
    user: &str,
    code_hash: &str,
    now: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO recovery_codes(user_id, code_hash, created_at, used_at)
         VALUES(?1, ?2, ?3, NULL)
         ON CONFLICT(user_id) DO UPDATE SET
           code_hash = excluded.code_hash,
           created_at = excluded.created_at,
           used_at = NULL",
        params![user, code_hash, now],
    )
    .await?;
    Ok(())
}

pub(in crate::domain) struct RecoveryRow {
    pub(crate) code_hash: String,
    pub(crate) created_at: i64,
    pub(crate) used_at: Option<i64>,
}

pub(in crate::domain) async fn recovery_row(
    c: &StorageConnection,
    user: &str,
) -> Result<Option<RecoveryRow>> {
    c.query_row(
        "SELECT code_hash, created_at, used_at FROM recovery_codes WHERE user_id = ?1",
        params![user],
        |r| {
            Ok(RecoveryRow {
                code_hash: r.get(0)?,
                created_at: r.get(1)?,
                used_at: r.get(2)?,
            })
        },
    )
    .await
    .optional()
}

pub(in crate::domain) async fn update_password(
    c: &StorageConnection,
    user: &str,
    phc: &str,
) -> Result<()> {
    c.execute(
        "UPDATE users SET pw_algo = 'argon2id', pw_salt = '', pw_hash = ?2, pw_rounds = 0
         WHERE id = ?1",
        params![user, phc],
    )
    .await?;
    Ok(())
}

pub(in crate::domain) async fn delete_sessions(c: &StorageConnection, user: &str) -> Result<()> {
    c.execute("DELETE FROM sessions WHERE user_id = ?1", params![user])
        .await?;
    Ok(())
}

/// 原子占用恢复码：仅当 `used_at IS NULL` 时置位，返回是否占用成功。
/// 并发重置只有一个 affected=1；另一个 `false` 由调用方回滚整个事务
/// （#654 HIGH 9 恢复码 TOCTOU/非原子复用）。
pub(in crate::domain) async fn mark_recovery_used(
    c: &StorageConnection,
    user: &str,
    now: i64,
) -> Result<bool> {
    let affected = c
        .execute(
            "UPDATE recovery_codes SET used_at = ?2 WHERE user_id = ?1 AND used_at IS NULL",
            params![user, now],
        )
        .await?;
    Ok(affected > 0)
}

pub(in crate::domain) async fn recovery_used_at(
    c: &StorageConnection,
    user: &str,
) -> Result<Option<Option<i64>>> {
    c.query_row(
        "SELECT used_at FROM recovery_codes WHERE user_id = ?1",
        params![user],
        |r| r.get::<_, Option<i64>>(0),
    )
    .await
    .optional()
}

#[cfg(test)]
mod pg_tests {
    use super::{
        captcha_row, consume_captcha, delete_sessions, insert_captcha, mark_recovery_used,
        recovery_row, recovery_used_at, update_password, upsert_recovery_code,
    };
    use crate::storage::{params, StorageConnection, StorageProfile};
    use crate::Db;

    const PREFIX: &str = "pgtest-rec-";

    fn pg_db() -> Option<Db> {
        let url = std::env::var("WXLIKE_TEST_PG_URL").ok()?;
        Some(Db::open_profile(StorageProfile::Postgres { url }, None).expect("pg db"))
    }

    async fn cleanup(conn: &StorageConnection) {
        conn.execute(
            "DELETE FROM identity_session_token WHERE user_id LIKE ?1",
            params![format!("{PREFIX}%")],
        )
        .await
        .expect("cleanup sessions");
        conn.execute(
            "DELETE FROM recovery_codes WHERE user_id LIKE ?1",
            params![format!("{PREFIX}%")],
        )
        .await
        .expect("cleanup recovery_codes");
        conn.execute(
            "DELETE FROM captcha WHERE id LIKE ?1",
            params![format!("{PREFIX}%")],
        )
        .await
        .expect("cleanup captcha");
        conn.execute(
            "DELETE FROM identity_user WHERE user_id LIKE ?1",
            params![format!("{PREFIX}%")],
        )
        .await
        .expect("cleanup identity_user");
    }

    /// 原生 PG 读写：验证码原子消费、恢复码 UPSERT/占用/重签、
    /// users 视图 UPDATE 触发器与 sessions 视图 DELETE 触发器。
    #[tokio::test]
    async fn postgres_recovery_captcha_code_password_and_sessions() {
        let Some(db) = pg_db() else { return };
        let conn = db.acquire();
        cleanup(&conn).await;

        // 验证码：首次消费成功，第二次因 used=1 失败。
        let cid = format!("{PREFIX}cap1");
        insert_captcha(&conn, &cid, "hash", 100, 200)
            .await
            .expect("insert captcha");
        assert_eq!(
            captcha_row(&conn, &cid)
                .await
                .expect("row")
                .expect("some")
                .used,
            0
        );
        assert!(consume_captcha(&conn, &cid).await.expect("consume"));
        assert!(!consume_captcha(&conn, &cid).await.expect("consume again"));
        assert_eq!(
            captcha_row(&conn, &cid)
                .await
                .expect("row")
                .expect("some")
                .used,
            1
        );

        // 恢复码：UPSERT 写入、原子占用、重签清空 used_at。
        let user = format!("{PREFIX}u1");
        upsert_recovery_code(&conn, &user, "code-hash-1", 100)
            .await
            .expect("upsert");
        let row = recovery_row(&conn, &user)
            .await
            .expect("row")
            .expect("some");
        assert_eq!(row.code_hash, "code-hash-1");
        assert_eq!(row.used_at, None);
        assert!(mark_recovery_used(&conn, &user, 200).await.expect("mark"));
        assert_eq!(
            recovery_used_at(&conn, &user).await.expect("q"),
            Some(Some(200))
        );
        assert!(!mark_recovery_used(&conn, &user, 300)
            .await
            .expect("mark again"));
        upsert_recovery_code(&conn, &user, "code-hash-2", 300)
            .await
            .expect("re-upsert");
        let row2 = recovery_row(&conn, &user)
            .await
            .expect("row2")
            .expect("some");
        assert_eq!(row2.code_hash, "code-hash-2");
        assert_eq!(row2.used_at, None);
        assert_eq!(
            recovery_used_at(&conn, &user).await.expect("q2"),
            Some(None)
        );

        // users 是 PG 视图：UPDATE 经 INSTEAD OF 触发器落到 identity_user。
        conn.execute(
            "INSERT INTO identity_user(user_id, name, pw_hash, created_at) VALUES(?1, ?2, ?3, ?4)",
            params![user, "pgtest-rec", "phc-old", 1_i64],
        )
        .await
        .expect("seed user");
        update_password(&conn, &user, "phc-new")
            .await
            .expect("update password");
        let (pw_hash, algo, rounds): (String, String, i64) = conn
            .query_row(
                "SELECT pw_hash, pw_algo, pw_rounds FROM users WHERE id = ?1",
                params![user],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .await
            .expect("read users view");
        assert_eq!(pw_hash, "phc-new");
        assert_eq!(algo, "argon2id");
        assert_eq!(rounds, 0);

        // sessions 是 PG 视图：DELETE 经 INSTEAD OF 触发器删 identity_session_token。
        conn.execute(
            "INSERT INTO identity_session_token(token, user_id, created_at, expires_at) \
             VALUES(?1, ?2, ?3, ?4)",
            params![format!("{PREFIX}tok1"), &user, 1_i64, 200_i64],
        )
        .await
        .expect("seed session");
        delete_sessions(&conn, &user)
            .await
            .expect("delete sessions");
        let remaining: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM identity_session_token WHERE user_id = ?1",
                params![user],
                |r| r.get(0),
            )
            .await
            .expect("count sessions");
        assert_eq!(remaining, 0);

        cleanup(&conn).await;
    }
}
