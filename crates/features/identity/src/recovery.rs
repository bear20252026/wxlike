//! G02-01 找回流程：**不泄漏账号是否存在**。
//!
//! 这个模块的形状本身就是契约：对外只有一个固定响应。调用方必须先调
//! `should_issue` 判断是否要真的发信/发短信，然后**无论如何**返回同一个
//! [`response`]。账号不存在、被限速、刚发过——用户看到的完全一样。
//!
//! 唯一的差别是后台有没有真的发一封邮件，这个差别不能出现在响应体、状态码
//! 或响应时间上（发送走异步队列，不在请求路径里等）。

use crate::{digest, random_hex, Result, TOKEN_BYTES};

/// 找回链接有效期：30 分钟。
pub const RESET_TTL_MS: i64 = 30 * 60 * 1000;
/// 重发间隔：60 秒。
pub const RESET_RESEND_MS: i64 = 60 * 1000;

/// 对外唯一响应。**字段不随账号是否存在变化。**
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetResponse {
    pub accepted: bool,
    pub retry_after_ms: i64,
}

/// 固定响应：永远"已受理"。
pub fn response() -> ResetResponse {
    ResetResponse {
        accepted: true,
        retry_after_ms: RESET_RESEND_MS,
    }
}

/// 端口版 `should_issue`：限速桶的读写走同一后端。
pub async fn should_issue_with<E: crate::sqlport::SqlExec + ?Sized>(
    exec: &E,
    bucket: &str,
    limit: crate::throttle::Limit,
    now: i64,
) -> Result<bool> {
    match crate::throttle::check_with(exec, bucket, limit, now).await {
        Ok(()) => {
            crate::throttle::record_failure_with(exec, bucket, limit, now).await?;
            Ok(true)
        }
        Err(crate::IdError::RateLimited { .. }) => Ok(false),
        Err(other) => Err(other),
    }
}

/// 端口版 `issue_token`。
pub async fn issue_token_with<E: crate::sqlport::SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    now: i64,
) -> Result<String> {
    use crate::sqlport::SqlParam;
    let raw = random_hex(TOKEN_BYTES);
    exec.exec(
        "INSERT INTO identity_reset_token(token_hash, user_id, created_at, expires_at, used_at) \
         VALUES(?1, ?2, ?3, ?4, NULL)",
        &[
            SqlParam::Text(digest(&raw)),
            SqlParam::Text(user_id.to_string()),
            SqlParam::Int(now),
            SqlParam::Int(now.saturating_add(RESET_TTL_MS)),
        ],
    )
    .await?;
    Ok(raw)
}

/// 端口版 `consume_token`：**调用方负责事务**（标记已用与作废旧令牌必须一起成功）。
pub async fn consume_token_with<E: crate::sqlport::SqlExec + ?Sized>(
    exec: &E,
    raw: &str,
    now: i64,
) -> Result<String> {
    use crate::sqlport::{ColKind, SqlParam};
    let hash = digest(raw);
    let n = exec
        .exec(
            "UPDATE identity_reset_token SET used_at = ?2 \
         WHERE token_hash = ?1 AND used_at IS NULL AND expires_at > ?2",
            &[SqlParam::Text(hash.clone()), SqlParam::Int(now)],
        )
        .await?;
    if n != 1 {
        return Err(crate::IdError::Unauthorized(
            "invalid or expired reset token",
        ));
    }
    let user_id = exec
        .query(
            "SELECT user_id FROM identity_reset_token WHERE token_hash = ?1",
            &[SqlParam::Text(hash)],
            &[ColKind::Text],
        )
        .await?
        .ok_or(crate::IdError::NotFound("reset token"))?
        .into_iter()
        .next()
        .ok_or(crate::IdError::Corrupt("identity_reset_token.row width"))?
        .into_text()?;
    exec.exec(
        "UPDATE identity_reset_token SET used_at = ?2 \
         WHERE user_id = ?1 AND used_at IS NULL",
        &[SqlParam::Text(user_id.clone()), SqlParam::Int(now)],
    )
    .await?;
    Ok(user_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;

    #[tokio::test]
    async fn response_is_identical_for_unknown_accounts() {
        let conn = db();
        let known = should_issue_with(
            &crate::sqlport::SqliteExec(&conn),
            "id:alice",
            crate::throttle::SMS_PHONE,
            1_000,
        )
        .await
        .unwrap();
        let unknown = should_issue_with(
            &crate::sqlport::SqliteExec(&conn),
            "id:nobody",
            crate::throttle::SMS_PHONE,
            1_000,
        )
        .await
        .unwrap();
        assert!(known && unknown);
        assert_eq!(response(), response());
        assert!(response().accepted);
    }

    #[tokio::test]
    async fn throttled_still_looks_accepted() {
        let conn = db();
        let limit = crate::throttle::Limit {
            max_attempts: 1,
            window_ms: 60_000,
            block_ms: 60_000,
        };
        assert!(
            should_issue_with(&crate::sqlport::SqliteExec(&conn), "id:alice", limit, 1_000)
                .await
                .unwrap()
        );
        assert!(
            !should_issue_with(&crate::sqlport::SqliteExec(&conn), "id:alice", limit, 2_000)
                .await
                .unwrap()
        );
        // 对外仍是"已受理"。
        assert!(response().accepted);
    }

    #[tokio::test]
    async fn token_is_single_use_and_short_lived() {
        let conn = db();
        let raw = issue_token_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000)
            .await
            .unwrap();
        assert_eq!(
            consume_token_with(&crate::sqlport::SqliteExec(&conn), &raw, 1_100)
                .await
                .unwrap(),
            "u1"
        );
        assert!(
            consume_token_with(&crate::sqlport::SqliteExec(&conn), &raw, 1_200)
                .await
                .is_err()
        );

        let stale = issue_token_with(&crate::sqlport::SqliteExec(&conn), "u1", 2_000)
            .await
            .unwrap();
        assert!(consume_token_with(
            &crate::sqlport::SqliteExec(&conn),
            &stale,
            2_000 + RESET_TTL_MS + 1
        )
        .await
        .is_err());
        assert!(
            consume_token_with(&crate::sqlport::SqliteExec(&conn), "forged", 2_100)
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn consuming_one_token_kills_the_others() {
        let conn = db();
        let a = issue_token_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000)
            .await
            .unwrap();
        let b = issue_token_with(&crate::sqlport::SqliteExec(&conn), "u1", 1_000)
            .await
            .unwrap();
        consume_token_with(&crate::sqlport::SqliteExec(&conn), &a, 1_100)
            .await
            .unwrap();
        assert!(
            consume_token_with(&crate::sqlport::SqliteExec(&conn), &b, 1_200)
                .await
                .is_err()
        );
    }
}
