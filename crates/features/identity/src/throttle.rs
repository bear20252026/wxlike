//! G02-01 登录/验证码限速：固定窗口 + 封禁。
//!
//! 口径刻意简单（一行一桶），因为它的目的是**挡住暴力枚举**，不是精确计费：
//! 窗口内超过阈值就整桶封禁一段时间，成功一次即清零。桶键由调用方给（IP、
//! 账号、手机号分别一桶），本模块不猜业务。

use crate::sqlport::{ColKind, SqlExec, SqlParam};
use crate::{IdError, Result};

/// 限速参数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    pub max_attempts: i64,
    pub window_ms: i64,
    pub block_ms: i64,
}

/// 5 分钟窗口（登录/轮询共用）。
const WINDOW_SHORT_MS: i64 = 5 * 60 * 1000;
/// 1 小时窗口（短信下发共用）。
const WINDOW_HOUR_MS: i64 = 60 * 60 * 1000;
/// 登录失败封禁时长。
const LOGIN_BLOCK_MS: i64 = 15 * 60 * 1000;
/// 扫码轮询封禁时长。
const POLL_BLOCK_MS: i64 = 60 * 1000;
/// 同 IP 每小时的短信上限。
const SMS_IP_MAX: i64 = 20;
/// 同 challenge 每 5 分钟的轮询上限（约 2 次/秒）。
const QR_POLL_MAX: i64 = 600;

/// 密码登录：同 IP 5 次 / 5 分钟，封 15 分钟。
pub const LOGIN_IP: Limit = Limit {
    max_attempts: 5,
    window_ms: WINDOW_SHORT_MS,
    block_ms: LOGIN_BLOCK_MS,
};
/// 密码登录：同账号 10 次 / 5 分钟，封 15 分钟（比 IP 宽，防误伤共用出口）。
pub const LOGIN_USER: Limit = Limit {
    max_attempts: 10,
    window_ms: WINDOW_SHORT_MS,
    block_ms: LOGIN_BLOCK_MS,
};
/// 短信下发：同号 5 次 / 小时。
pub const SMS_PHONE: Limit = Limit {
    max_attempts: 5,
    window_ms: WINDOW_HOUR_MS,
    block_ms: WINDOW_HOUR_MS,
};
/// 短信下发：同 IP 每小时上限。
pub const SMS_IP: Limit = Limit {
    max_attempts: SMS_IP_MAX,
    window_ms: WINDOW_HOUR_MS,
    block_ms: WINDOW_HOUR_MS,
};
/// 扫码轮询：同 challenge 每 5 分钟上限，防刷。
pub const QR_POLL: Limit = Limit {
    max_attempts: QR_POLL_MAX,
    window_ms: WINDOW_SHORT_MS,
    block_ms: POLL_BLOCK_MS,
};

/// 桶键构造：前缀区分维度，避免不同维度的值互相命中。
pub fn key_ip(ip: &str) -> String {
    format!("ip:{ip}")
}

pub fn key_user(user_id: &str) -> String {
    format!("user:{user_id}")
}

pub fn key_phone(e164: &str) -> String {
    format!("phone:{e164}")
}

pub fn key_challenge(id: &str) -> String {
    format!("challenge:{id}")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub attempts: i64,
    pub blocked_until: i64,
}

// ───────────────────────────────────────────────────────────────────────────
// 重试预算（借 Tinode `server/auth/code/auth_code.go` 与
// `server/validate/email/validate.go` 的计数语义）
//
// 上面那套固定窗口桶管的是「**多久能再发一次**」。这里管的是另一件事：
// 「**这一枚凭据一共能被试错几次**」。两者的生命周期不同，混用必出洞：
//
// - 窗口桶：键是 IP / 账号 / 手机号；窗口滑走或验证成功即重置；到上限封一段时间。
// - 预算桶：键是**凭据本身**（`method:value`）；只有重新下发凭据或验证成功才归零；
//   到上限就随凭据一起死，没有时间窗滑走后自动放行这回事。
//
// 上游 `auth_code.Authenticate` 读的就是 `"code:count:uid"` 这一个值：计数与码
// 同生共死、先比上限再比码、成功即 `Delete`。本平台把它单独做成一张表，是因为
// 我们的码存在 `identity_challenge` 里，而计数若也只存在那一行，**重发**（resend
// 换一行新 id）就会把计数一起洗掉——那正是上游用「key = 凭据」避开的问题。
// ───────────────────────────────────────────────────────────────────────────

/// 上限的两种口径。**上游两处本来就不一样，不许合并成一种**：
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cap {
    /// `auth_code`：`count >= maxRetries` 即拒——到上限就封，最后一次都不给试。
    AtCap,
    /// `validate/email`：`cred.Retries > MaxRetries` 才拒——多给一次机会。
    AfterCap,
}

/// 一枚凭据的重试预算。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    pub max_retries: i64,
    pub cap: Cap,
    /// 预算的存活时长：与凭据本身的 TTL 同量级，过期即随行（可重新下发）。
    pub ttl_ms: i64,
}

/// 默认预算：同一凭据上累计 15 次试错（`AtCap`，按 `auth_code` 的口径）。
///
/// 单枚挑战自己还有 `identity_challenge.max_attempts`（默认 5）这一层，先它触发；
/// 这一层拦的是**跨重发累计**：换 3 枚码各试错 5 次，在上游是一枚码 5 次就到顶，
/// 在我们的 `resend` 语义下如果不加这层，就变成「无限次重发即无限次试」。
pub const CODE_BUDGET: Budget = Budget {
    max_retries: 15,
    cap: Cap::AtCap,
    ttl_ms: 60 * 60 * 1000,
};

/// 预算清扫的批量上限（调用方与测试共用，避免各处写死魔法数）。
pub const SWEEP_LIMIT: i64 = 1_000;

/// 预算桶键：按**凭据**（方法 + 值）而不是按单次挑战。
pub fn key_credential(method: &str, value: &str) -> String {
    format!("budget:{method}:{value}")
}

/// 端口版 `check_budget`。
pub async fn check_budget_with<E: SqlExec + ?Sized>(
    exec: &E,
    bucket: &str,
    budget: Budget,
    now: i64,
) -> Result<()> {
    let Some(values) = exec
        .query(
            "SELECT attempts, expires_at FROM identity_retry WHERE bucket = ?1",
            &[SqlParam::Text(bucket.to_string())],
            &[ColKind::Int, ColKind::Int],
        )
        .await?
    else {
        return Ok(());
    };
    let mut it = values.into_iter();
    let attempts = it
        .next()
        .ok_or(IdError::Corrupt("identity_retry.row width"))?
        .into_int()?;
    let expires_at = it
        .next()
        .ok_or(IdError::Corrupt("identity_retry.row width"))?
        .into_int()?;
    if expires_at <= now {
        // 预算随行（凭据本来也已经作废）：清掉，让下一次下发从 0 开始。
        exec.exec(
            "DELETE FROM identity_retry WHERE bucket = ?1",
            &[SqlParam::Text(bucket.to_string())],
        )
        .await?;
        return Ok(());
    }
    let exhausted = match budget.cap {
        Cap::AtCap => attempts >= budget.max_retries,
        Cap::AfterCap => attempts > budget.max_retries,
    };
    if exhausted {
        return Err(crate::IdError::RateLimited {
            retry_after_ms: expires_at.saturating_sub(now).max(0),
        });
    }
    Ok(())
}

/// 端口版 `spend_failure`。
pub async fn spend_failure_with<E: SqlExec + ?Sized>(
    exec: &E,
    bucket: &str,
    budget: Budget,
    now: i64,
) -> Result<i64> {
    exec.exec(
        "INSERT INTO identity_retry(bucket, attempts, created_at, updated_at, expires_at) VALUES(?1, 1, ?2, ?2, ?3) ON CONFLICT(bucket) DO UPDATE SET attempts = attempts + 1, updated_at = ?2",
        &[
            SqlParam::Text(bucket.to_string()),
            SqlParam::Int(now),
            SqlParam::Int(now.saturating_add(budget.ttl_ms)),
        ],
    ).await?;
    budget_attempts_with(exec, bucket).await
}

/// 端口版 `budget_attempts`。
pub async fn budget_attempts_with<E: SqlExec + ?Sized>(exec: &E, bucket: &str) -> Result<i64> {
    let Some(values) = exec
        .query(
            "SELECT attempts FROM identity_retry WHERE bucket = ?1",
            &[SqlParam::Text(bucket.to_string())],
            &[ColKind::Int],
        )
        .await?
    else {
        return Ok(0);
    };
    values
        .into_iter()
        .next()
        .ok_or(IdError::Corrupt("identity_retry.row width"))?
        .into_int()
}

/// 端口版 `clear_budget`。
pub async fn clear_budget_with<E: SqlExec + ?Sized>(exec: &E, bucket: &str) -> Result<()> {
    exec.exec(
        "DELETE FROM identity_retry WHERE bucket = ?1",
        &[SqlParam::Text(bucket.to_string())],
    )
    .await?;
    Ok(())
}

/// 端口版 `arm_budget`。
pub async fn arm_budget_with<E: SqlExec + ?Sized>(
    exec: &E,
    bucket: &str,
    budget: Budget,
    now: i64,
) -> Result<()> {
    exec.exec(
        "INSERT INTO identity_retry(bucket, attempts, created_at, updated_at, expires_at) VALUES(?1, 0, ?2, ?2, ?3) ON CONFLICT(bucket) DO UPDATE SET updated_at = ?2, expires_at = ?3",
        &[
            SqlParam::Text(bucket.to_string()),
            SqlParam::Int(now),
            SqlParam::Int(now.saturating_add(budget.ttl_ms)),
        ],
    ).await?;
    Ok(())
}

/// 端口版 `sweep`：用主键 `bucket` 的子查询，不依赖 `rowid`（PG 没有）。
pub async fn sweep_with<E: SqlExec + ?Sized>(exec: &E, now: i64, limit: i64) -> Result<usize> {
    exec.exec(
        "DELETE FROM identity_retry WHERE bucket IN \
         (SELECT bucket FROM identity_retry WHERE expires_at <= ?1 LIMIT ?2)",
        &[SqlParam::Int(now), SqlParam::Int(limit)],
    )
    .await
}

/// 端口版 `check`。
pub async fn check_with<E: SqlExec + ?Sized>(
    exec: &E,
    bucket: &str,
    limit: Limit,
    now: i64,
) -> Result<()> {
    let Some(values) = exec
        .query(
            "SELECT window_start, attempts, blocked_until FROM identity_throttle WHERE bucket = ?1",
            &[SqlParam::Text(bucket.to_string())],
            &[ColKind::Int, ColKind::Int, ColKind::Int],
        )
        .await?
    else {
        return Ok(());
    };
    let mut it = values.into_iter();
    let window_start = it
        .next()
        .ok_or(IdError::Corrupt("identity_throttle.row width"))?
        .into_int()?;
    let attempts = it
        .next()
        .ok_or(IdError::Corrupt("identity_throttle.row width"))?
        .into_int()?;
    let blocked_until = it
        .next()
        .ok_or(IdError::Corrupt("identity_throttle.row width"))?
        .into_int()?;
    if blocked_until > now {
        return Err(crate::IdError::RateLimited {
            retry_after_ms: blocked_until - now,
        });
    }
    if now - window_start >= limit.window_ms {
        return Ok(());
    }
    if attempts >= limit.max_attempts {
        return Err(crate::IdError::RateLimited {
            retry_after_ms: limit.block_ms,
        });
    }
    Ok(())
}

/// 失败计数原子 UPSERT 语句：窗口重置、封禁时间与最终状态全部在**单条语句**内
/// 完成并 `RETURNING` 回读（#652 HIGH 7）。
///
/// 无行（INSERT 分支）：window_start=now、attempts=1；有行且仍在窗口内：
/// window_start 不变、attempts+1；有行但窗口已过：window_start=now、attempts
/// 重置为 1；blocked_until 由“新 attempts >= max_attempts”决定。UPDATE SET 右侧
/// 裸列名取旧行值，故 blocked_until 内层 CASE 引用的 attempts 是自增前旧值。
///
/// 溢出饱和：`?2 + ?4`（now + 封禁时长）与 `attempts + 1` 在 i64 边界会回绕成负数，
/// 这里用 CASE 先排除溢出再做真实加法/自增，钳到 `9223372036854775807`。
///
/// `RETURNING attempts, blocked_until` 让 UPSERT 直接返回最终行：旧实现 UPSERT 后
/// 再单独 SELECT，并发下有读错快照与额外往返风险；SQLite（3.35+）与 PG 均支持
/// INSERT ... ON CONFLICT ... RETURNING，平台 `StorageConnection` 的端口实现走 query_row。
const FAILURE_UPSERT_SQL: &str = r#"
INSERT INTO identity_throttle(bucket, window_start, attempts, blocked_until)
VALUES(?1, ?2, 1, CASE WHEN 1 >= ?3 THEN
    CASE WHEN ?2 >= 9223372036854775807 - ?4 THEN 9223372036854775807 ELSE ?2 + ?4 END
  ELSE 0 END)
ON CONFLICT(bucket) DO UPDATE SET
  window_start = CASE WHEN ?2 - window_start < ?5 THEN window_start ELSE ?2 END,
  attempts = CASE WHEN ?2 - window_start < ?5 THEN
    CASE WHEN attempts >= 9223372036854775807 THEN 9223372036854775807 ELSE attempts + 1 END
  ELSE 1 END,
  blocked_until = CASE WHEN
    (CASE WHEN ?2 - window_start < ?5 THEN
       CASE WHEN attempts >= 9223372036854775807 THEN 9223372036854775807 ELSE attempts + 1 END
     ELSE 1 END) >= ?3
    THEN CASE WHEN ?2 >= 9223372036854775807 - ?4 THEN 9223372036854775807 ELSE ?2 + ?4 END
  ELSE 0 END
RETURNING attempts, blocked_until
"#;

/// 构造 [`FAILURE_UPSERT_SQL`] 的绑定参数，顺序与占位符 ?1..?5 严格对应。
fn failure_upsert_params(bucket: &str, now: i64, limit: Limit) -> [SqlParam; 5] {
    [
        SqlParam::Text(bucket.to_string()),
        SqlParam::Int(now),
        SqlParam::Int(limit.max_attempts),
        SqlParam::Int(limit.block_ms),
        SqlParam::Int(limit.window_ms),
    ]
}

/// 端口版 `record_failure`：计数自增、窗口重置与封禁时间在**单条 UPSERT ... RETURNING**
/// 内由数据库原子完成并直接回读最终状态（#635 P1-5、#652 HIGH 7），不再先写后 SELECT
/// ——后者在 PG 并发下会丢更新/读错快照（两个事务都读到 N，各自写 N+1）。调用方仍建议
/// 包在 `Db::with_tx` 里，与同事务的其它写保持一致快照；UPSERT 自身已是原子语句。
pub async fn record_failure_with<E: SqlExec + ?Sized>(
    exec: &E,
    bucket: &str,
    limit: Limit,
    now: i64,
) -> Result<Status> {
    let values = exec
        .query(
            FAILURE_UPSERT_SQL,
            &failure_upsert_params(bucket, now, limit),
            &[ColKind::Int, ColKind::Int],
        )
        .await?
        .ok_or(IdError::Corrupt("identity_throttle missing after upsert"))?;
    let mut it = values.into_iter();
    let attempts = it
        .next()
        .ok_or(IdError::Corrupt("identity_throttle.row width"))?
        .into_int()?;
    let blocked_until = it
        .next()
        .ok_or(IdError::Corrupt("identity_throttle.row width"))?
        .into_int()?;
    Ok(Status {
        attempts,
        blocked_until,
    })
}

/// 端口版 `reset`。
pub async fn reset_with<E: SqlExec + ?Sized>(exec: &E, bucket: &str) -> Result<()> {
    exec.exec(
        "DELETE FROM identity_throttle WHERE bucket = ?1",
        &[SqlParam::Text(bucket.to_string())],
    )
    .await?;
    Ok(())
}

/// 端口版 `status`。
pub async fn status_with<E: SqlExec + ?Sized>(exec: &E, bucket: &str) -> Result<Option<Status>> {
    let Some(values) = exec
        .query(
            "SELECT attempts, blocked_until FROM identity_throttle WHERE bucket = ?1",
            &[SqlParam::Text(bucket.to_string())],
            &[ColKind::Int, ColKind::Int],
        )
        .await?
    else {
        return Ok(None);
    };
    let mut it = values.into_iter();
    Ok(Some(Status {
        attempts: it
            .next()
            .ok_or(IdError::Corrupt("identity_throttle.row width"))?
            .into_int()?,
        blocked_until: it
            .next()
            .ok_or(IdError::Corrupt("identity_throttle.row width"))?
            .into_int()?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::db;

    #[tokio::test]
    async fn blocks_after_threshold_and_recovers_after_window() {
        let conn = db();
        let bucket = key_ip("203.0.113.9");
        for i in 0..LOGIN_IP.max_attempts {
            check_with(
                &crate::sqlport::SqliteExec(&conn),
                &bucket,
                LOGIN_IP,
                1_000 + i,
            )
            .await
            .unwrap();
            record_failure_with(
                &crate::sqlport::SqliteExec(&conn),
                &bucket,
                LOGIN_IP,
                1_000 + i,
            )
            .await
            .unwrap();
        }
        let err = check_with(&crate::sqlport::SqliteExec(&conn), &bucket, LOGIN_IP, 2_000)
            .await
            .unwrap_err();
        assert!(matches!(err, crate::IdError::RateLimited { .. }));
        // 封禁到期后放行（窗口也一起过去了）。
        let later = 1_000 + LOGIN_IP.block_ms + LOGIN_IP.window_ms;
        check_with(&crate::sqlport::SqliteExec(&conn), &bucket, LOGIN_IP, later)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn success_clears_the_bucket() {
        let conn = db();
        let bucket = key_user("u1");
        record_failure_with(
            &crate::sqlport::SqliteExec(&conn),
            &bucket,
            LOGIN_USER,
            1_000,
        )
        .await
        .unwrap();
        assert_eq!(
            status_with(&crate::sqlport::SqliteExec(&conn), &bucket)
                .await
                .unwrap()
                .unwrap()
                .attempts,
            1
        );
        reset_with(&crate::sqlport::SqliteExec(&conn), &bucket)
            .await
            .unwrap();
        assert!(status_with(&crate::sqlport::SqliteExec(&conn), &bucket)
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn new_window_starts_over() {
        let conn = db();
        let bucket = key_phone("+8613800000000");
        for _ in 0..3 {
            record_failure_with(
                &crate::sqlport::SqliteExec(&conn),
                &bucket,
                SMS_PHONE,
                1_000,
            )
            .await
            .unwrap();
        }
        let after = 1_000 + SMS_PHONE.window_ms + 1;
        let s = record_failure_with(
            &crate::sqlport::SqliteExec(&conn),
            &bucket,
            SMS_PHONE,
            after,
        )
        .await
        .unwrap();
        assert_eq!(s.attempts, 1, "窗口过期后计数必须重开，否则用户永远被挡");
    }

    #[tokio::test]
    async fn budget_locks_at_cap_and_does_not_roll_back_like_a_window() {
        let conn = db();
        let bucket = key_credential("email", "a@b.c");
        for i in 0..CODE_BUDGET.max_retries {
            check_budget_with(
                &crate::sqlport::SqliteExec(&conn),
                &bucket,
                CODE_BUDGET,
                1_000 + i,
            )
            .await
            .unwrap();
            let now = 1_000 + i;
            let n = spend_failure_with(
                &crate::sqlport::SqliteExec(&conn),
                &bucket,
                CODE_BUDGET,
                now,
            )
            .await
            .unwrap();
            assert_eq!(n, i + 1);
        }
        // 与窗口桶的关键差别：窗口滑走也不会放行，预算只随凭据寿命走。
        assert!(check_budget_with(
            &crate::sqlport::SqliteExec(&conn),
            &bucket,
            CODE_BUDGET,
            1_000
        )
        .await
        .is_err());
        assert!(check_budget_with(
            &crate::sqlport::SqliteExec(&conn),
            &bucket,
            CODE_BUDGET,
            1_000 + 60_000
        )
        .await
        .is_err());
        // TTL（= 凭据寿命）过去后才清行，之后允许从 0 重新计。
        check_budget_with(
            &crate::sqlport::SqliteExec(&conn),
            &bucket,
            CODE_BUDGET,
            1_000 + CODE_BUDGET.ttl_ms,
        )
        .await
        .unwrap();
        assert_eq!(
            budget_attempts_with(&crate::sqlport::SqliteExec(&conn), &bucket)
                .await
                .unwrap(),
            0
        );
    }

    #[tokio::test]
    async fn after_cap_gives_one_more_try_than_at_cap() {
        let conn = db();
        let at = Budget {
            max_retries: 2,
            cap: Cap::AtCap,
            ttl_ms: 10_000,
        };
        let after = Budget {
            max_retries: 2,
            cap: Cap::AfterCap,
            ttl_ms: 10_000,
        };
        for (method, budget, still_open) in [("m1", at, false), ("m2", after, true)] {
            let bucket = key_credential(method, "same");
            spend_failure_with(&crate::sqlport::SqliteExec(&conn), &bucket, budget, 1_000)
                .await
                .unwrap();
            spend_failure_with(&crate::sqlport::SqliteExec(&conn), &bucket, budget, 1_000)
                .await
                .unwrap();
            assert_eq!(
                check_budget_with(&crate::sqlport::SqliteExec(&conn), &bucket, budget, 1_000)
                    .await
                    .is_ok(),
                still_open,
                "{budget:?}"
            );
        }
    }

    #[tokio::test]
    async fn arm_clear_and_sweep() {
        let conn = db();
        let bucket = key_credential("email", "x@y.z");
        spend_failure_with(
            &crate::sqlport::SqliteExec(&conn),
            &bucket,
            CODE_BUDGET,
            1_000,
        )
        .await
        .unwrap();
        // 上弦：已有行只续期，计数不清零（与上游的分歧点，见 arm_budget 文档）。
        arm_budget_with(
            &crate::sqlport::SqliteExec(&conn),
            &bucket,
            CODE_BUDGET,
            2_000,
        )
        .await
        .unwrap();
        assert_eq!(
            budget_attempts_with(&crate::sqlport::SqliteExec(&conn), &bucket)
                .await
                .unwrap(),
            1
        );
        let fresh = key_credential("email", "brand-new@y.z");
        arm_budget_with(
            &crate::sqlport::SqliteExec(&conn),
            &fresh,
            CODE_BUDGET,
            2_000,
        )
        .await
        .unwrap();
        assert_eq!(
            budget_attempts_with(&crate::sqlport::SqliteExec(&conn), &fresh)
                .await
                .unwrap(),
            0,
            "没有行才从 0 开始"
        );
        spend_failure_with(
            &crate::sqlport::SqliteExec(&conn),
            &bucket,
            CODE_BUDGET,
            3_000,
        )
        .await
        .unwrap();
        assert_eq!(
            budget_attempts_with(&crate::sqlport::SqliteExec(&conn), &bucket)
                .await
                .unwrap(),
            2
        );
        clear_budget_with(&crate::sqlport::SqliteExec(&conn), &bucket)
            .await
            .unwrap();
        assert_eq!(
            budget_attempts_with(&crate::sqlport::SqliteExec(&conn), &bucket)
                .await
                .unwrap(),
            0
        );
        // sweep 只删过期的，活着的行不动。
        let short = Budget {
            max_retries: 5,
            cap: Cap::AtCap,
            ttl_ms: 100,
        };
        spend_failure_with(&crate::sqlport::SqliteExec(&conn), &bucket, short, 4_000)
            .await
            .unwrap();
        let long_bucket = key_credential("email", "keep@y.z");
        spend_failure_with(
            &crate::sqlport::SqliteExec(&conn),
            &long_bucket,
            CODE_BUDGET,
            4_000,
        )
        .await
        .unwrap();
        assert_eq!(
            sweep_with(&crate::sqlport::SqliteExec(&conn), 5_000, SWEEP_LIMIT)
                .await
                .unwrap(),
            1
        );
        assert_eq!(
            budget_attempts_with(&crate::sqlport::SqliteExec(&conn), &long_bucket)
                .await
                .unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn empty_bucket_is_open() {
        let conn = db();
        check_with(&crate::sqlport::SqliteExec(&conn), "ip:none", LOGIN_IP, 1)
            .await
            .unwrap();
        assert!(status_with(&crate::sqlport::SqliteExec(&conn), "ip:none")
            .await
            .unwrap()
            .is_none());
    }

    #[tokio::test]
    async fn failure_upsert_saturates_blocked_until_and_attempts_at_i64_max() {
        let conn = db();
        let exec = crate::sqlport::SqliteExec(&conn);
        let bucket = key_ip("overflow:203.0.113.7");
        // max_attempts=1：首次失败即封禁；now 接近 i64::MAX、block_ms=MAX，
        // blocked_until 必须饱和到 MAX，而不是 now + block 回绕成负数。
        let limit = Limit {
            max_attempts: 1,
            window_ms: 1_000,
            block_ms: i64::MAX,
        };
        let now = i64::MAX - 100;
        let s = record_failure_with(&exec, &bucket, limit, now)
            .await
            .unwrap();
        assert_eq!(s.attempts, 1);
        assert_eq!(s.blocked_until, i64::MAX, "now+block 溢出必须饱和");

        // 把 attempts 直接种到 i64::MAX，窗口内再失败：自增不得回绕，封禁时间仍饱和。
        exec.exec(
            "UPDATE identity_throttle SET attempts = ?2 WHERE bucket = ?1",
            &[SqlParam::Text(bucket.clone()), SqlParam::Int(i64::MAX)],
        )
        .await
        .unwrap();
        let s2 = record_failure_with(&exec, &bucket, limit, now + 1)
            .await
            .unwrap();
        assert_eq!(s2.attempts, i64::MAX, "attempts+1 溢出必须饱和");
        assert_eq!(s2.blocked_until, i64::MAX);
    }

    #[tokio::test]
    async fn concurrent_record_failure_no_lost_updates() {
        // 多线程各自打开同一文件库并发 UPSERT：单条 INSERT ... ON CONFLICT 原子自增，
        // 最终 attempts 必须等于线程数 × 每线程次数（SQLite 写串行 + busy_timeout）。
        let path = std::env::temp_dir().join(format!(
            "wxlike-throttle-concurrent-{}-{}.db",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        {
            let seed = rusqlite::Connection::open(&path).expect("open seed db");
            seed.pragma_update(None, "busy_timeout", 10_000).unwrap();
            crate::migrate(&seed).expect("migrate seed db");
        }
        let bucket = "concurrent:ip:test";
        let limit = Limit {
            max_attempts: 100_000,
            window_ms: 60_000,
            block_ms: 1_000,
        };
        let threads = 8usize;
        let per_thread = 20usize;
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let path = path.clone();
                let bucket = bucket.to_string();
                std::thread::spawn(move || {
                    let conn = rusqlite::Connection::open(&path).expect("open worker db");
                    conn.pragma_update(None, "busy_timeout", 10_000).unwrap();
                    let exec = crate::sqlport::SqliteExec(&conn);
                    crate::test_block_on(async {
                        for _ in 0..per_thread {
                            record_failure_with(&exec, &bucket, limit, 1_700_000_000_000)
                                .await
                                .unwrap();
                        }
                    })
                })
            })
            .collect();
        for h in handles {
            h.join().expect("worker thread panicked");
        }
        let verify = rusqlite::Connection::open(&path).expect("open verify db");
        let exec = crate::sqlport::SqliteExec(&verify);
        let status = status_with(&exec, bucket)
            .await
            .expect("status query")
            .expect("throttle row exists");
        assert_eq!(
            status.attempts,
            (threads * per_thread) as i64,
            "并发 UPSERT 不得丢更新"
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
    }
}
