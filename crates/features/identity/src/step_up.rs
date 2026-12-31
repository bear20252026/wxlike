//! G02-01 敏感操作二次确认（step-up）。
//!
//! 改密、改手机号、增删设备、导出、注销这些动作，光有访问令牌不够——令牌可能
//! 来自一台已经被借走的设备。这里签发**短时、单次、绑定会话与用途**的授权：
//!
//! * 短时：默认 5 分钟，过期即失效；
//! * 单次：`consume` 成功后立刻作废，重放无效；
//! * 绑定：`(user_id, sid, purpose)` 三元组，A 会话的授权不能给 B 会话用；
//! * 用途封闭：只接受白名单里的 purpose，写错的用途不会意外放行。

use crate::sqlport::{SqlExec, SqlParam};
use crate::{IdError, Result, STEP_UP_TTL_MS};

/// 允许 step-up 的动作。封闭集合：新增动作必须显式加进来。
pub const PURPOSES: [&str; 7] = [
    "password.change",
    "phone.change",
    "device.add",
    "device.revoke",
    "account.export",
    "account.delete",
    "recovery.reset",
];

fn check_purpose(purpose: &str) -> Result<()> {
    if PURPOSES.contains(&purpose) {
        Ok(())
    } else {
        Err(IdError::BadInput("step-up purpose"))
    }
}

/// 端口版 `grant`。
pub async fn grant_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    sid: &str,
    purpose: &str,
    ttl_ms: i64,
    now: i64,
) -> Result<i64> {
    check_purpose(purpose)?;
    let expires_at = now.saturating_add(ttl_ms);
    exec.exec(
        "INSERT INTO identity_step_up(user_id, sid, purpose, granted_at, expires_at, consumed_at) \
         VALUES(?1, ?2, ?3, ?4, ?5, NULL) \
         ON CONFLICT(user_id, sid, purpose) DO UPDATE SET \
             granted_at = ?4, expires_at = ?5, consumed_at = NULL",
        &[
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(sid.to_string()),
            SqlParam::Text(purpose.to_string()),
            SqlParam::Int(now),
            SqlParam::Int(expires_at),
        ],
    )
    .await?;
    Ok(expires_at)
}

/// 端口版 `grant_default`。
pub async fn grant_default_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    sid: &str,
    purpose: &str,
    now: i64,
) -> Result<i64> {
    grant_with(exec, user_id, sid, purpose, STEP_UP_TTL_MS, now).await
}

/// 端口版 `consume`。
pub async fn consume_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    sid: &str,
    purpose: &str,
    now: i64,
) -> Result<()> {
    check_purpose(purpose)?;
    let n = exec
        .exec(
            "UPDATE identity_step_up SET consumed_at = ?4 \
         WHERE user_id = ?1 AND sid = ?2 AND purpose = ?3 \
           AND consumed_at IS NULL AND expires_at > ?4",
            &[
                SqlParam::Text(user_id.to_string()),
                SqlParam::Text(sid.to_string()),
                SqlParam::Text(purpose.to_string()),
                SqlParam::Int(now),
            ],
        )
        .await?;
    if n != 1 {
        return Err(IdError::Unauthorized("step-up required"));
    }
    Ok(())
}

/// 端口版 `require`：只检查不消费，SQLite / PG 同一份 SQL。
pub async fn require_with<E: crate::sqlport::SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    sid: &str,
    purpose: &str,
    now: i64,
) -> Result<()> {
    use crate::sqlport::{ColKind, SqlParam};
    check_purpose(purpose)?;
    let alive = exec
        .query(
            "SELECT 1 FROM identity_step_up \
         WHERE user_id = ?1 AND sid = ?2 AND purpose = ?3 \
           AND consumed_at IS NULL AND expires_at > ?4",
            &[
                SqlParam::Text(user_id.to_string()),
                SqlParam::Text(sid.to_string()),
                SqlParam::Text(purpose.to_string()),
                SqlParam::Int(now),
            ],
            &[ColKind::Int],
        )
        .await?;
    match alive {
        Some(_) => Ok(()),
        None => Err(IdError::Unauthorized("step-up required")),
    }
}

/// 端口版 `revoke_all`。
pub async fn revoke_all_with<E: SqlExec + ?Sized>(exec: &E, user_id: &str) -> Result<usize> {
    exec.exec(
        "DELETE FROM identity_step_up WHERE user_id = ?1",
        &[SqlParam::Text(user_id.to_string())],
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;

    #[tokio::test]
    async fn grant_then_consume_once() {
        let conn = db();
        grant_default_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "password.change",
            1_000,
        )
        .await
        .unwrap();
        require_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "password.change",
            1_100,
        )
        .await
        .unwrap();
        consume_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "password.change",
            1_200,
        )
        .await
        .unwrap();
        assert!(matches!(
            consume_with(
                &crate::sqlport::SqliteExec(&conn),
                "u1",
                "s1",
                "password.change",
                1_300
            )
            .await,
            Err(IdError::Unauthorized(_))
        ));
    }

    #[tokio::test]
    async fn expired_and_wrong_scope_are_rejected() {
        let conn = db();
        grant_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "device.revoke",
            10,
            1_000,
        )
        .await
        .unwrap();
        assert!(matches!(
            consume_with(
                &crate::sqlport::SqliteExec(&conn),
                "u1",
                "s1",
                "device.revoke",
                5_000
            )
            .await,
            Err(IdError::Unauthorized(_))
        ));
        grant_default_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "device.revoke",
            1_000,
        )
        .await
        .unwrap();
        assert!(
            matches!(
                consume_with(
                    &crate::sqlport::SqliteExec(&conn),
                    "u1",
                    "s2",
                    "device.revoke",
                    1_100
                )
                .await,
                Err(IdError::Unauthorized(_))
            ),
            "授权绑定会话，不能跨会话复用"
        );
        assert!(
            matches!(
                consume_with(
                    &crate::sqlport::SqliteExec(&conn),
                    "u1",
                    "s1",
                    "password.change",
                    1_100
                )
                .await,
                Err(IdError::Unauthorized(_))
            ),
            "授权绑定用途"
        );
    }

    #[tokio::test]
    async fn unknown_purpose_is_bad_input() {
        let conn = db();
        assert!(matches!(
            grant_default_with(
                &crate::sqlport::SqliteExec(&conn),
                "u1",
                "s1",
                "transfer.all.money",
                1_000
            )
            .await,
            Err(IdError::BadInput(_))
        ));
    }

    #[tokio::test]
    async fn regrant_after_consume_works() {
        let conn = db();
        grant_default_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "account.export",
            1_000,
        )
        .await
        .unwrap();
        consume_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "account.export",
            1_100,
        )
        .await
        .unwrap();
        grant_default_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "account.export",
            1_200,
        )
        .await
        .unwrap();
        consume_with(
            &crate::sqlport::SqliteExec(&conn),
            "u1",
            "s1",
            "account.export",
            1_300,
        )
        .await
        .unwrap();
        assert_eq!(
            revoke_all_with(&crate::sqlport::SqliteExec(&conn), "u1")
                .await
                .unwrap(),
            1
        );
    }
}
