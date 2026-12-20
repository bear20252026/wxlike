//! **仓储层**（`recovery`）：只干 SQL。可见性 `pub(in crate::domain)`——
//! handler 层在编译期看不到这里，绕不过去。

use crate::error::Result;
use crate::storage::{params, OptionalExt as _, StorageConnection};

pub(in crate::domain) fn insert_captcha(
    c: &StorageConnection<'_>,
    id: &str,
    answer_hash: &str,
    now: i64,
    expires_at: i64,
) -> Result<()> {
    c.execute(
        "INSERT INTO captcha(id, answer_hash, created_at, expires_at, used)
         VALUES(?1, ?2, ?3, ?4, 0)",
        params![id, answer_hash, now, expires_at],
    )?;
    Ok(())
}

pub(in crate::domain) struct CaptchaRow {
    pub(crate) answer_hash: String,
    pub(crate) expires_at: i64,
    pub(crate) used: i64,
}

pub(in crate::domain) fn captcha_row(
    c: &StorageConnection<'_>,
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
    .optional()
}

/// 原子消费验证码：仅当 `used = 0` 时置 1，返回是否真正消费成功。
/// 并发双提交只有一个 affected=1，另一个得到 `false`（#654 HIGH 9 非原子复用）。
pub(in crate::domain) fn consume_captcha(c: &StorageConnection<'_>, id: &str) -> Result<bool> {
    let affected = c.execute(
        "UPDATE captcha SET used = 1 WHERE id = ?1 AND used = 0",
        params![id],
    )?;
    Ok(affected > 0)
}

pub(in crate::domain) fn upsert_recovery_code(
    c: &StorageConnection<'_>,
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
    )?;
    Ok(())
}

pub(in crate::domain) struct RecoveryRow {
    pub(crate) code_hash: String,
    pub(crate) created_at: i64,
    pub(crate) used_at: Option<i64>,
}

pub(in crate::domain) fn recovery_row(
    c: &StorageConnection<'_>,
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
    .optional()
}

pub(in crate::domain) fn update_password(
    c: &StorageConnection<'_>,
    user: &str,
    phc: &str,
) -> Result<()> {
    c.execute(
        "UPDATE users SET pw_algo = 'argon2id', pw_salt = '', pw_hash = ?2, pw_rounds = 0
         WHERE id = ?1",
        params![user, phc],
    )?;
    Ok(())
}

pub(in crate::domain) fn delete_sessions(c: &StorageConnection<'_>, user: &str) -> Result<()> {
    c.execute("DELETE FROM sessions WHERE user_id = ?1", params![user])?;
    Ok(())
}

/// 原子占用恢复码：仅当 `used_at IS NULL` 时置位，返回是否占用成功。
/// 并发重置只有一个 affected=1；另一个 `false` 由调用方回滚整个事务
/// （#654 HIGH 9 恢复码 TOCTOU/非原子复用）。
pub(in crate::domain) fn mark_recovery_used(
    c: &StorageConnection<'_>,
    user: &str,
    now: i64,
) -> Result<bool> {
    let affected = c.execute(
        "UPDATE recovery_codes SET used_at = ?2 WHERE user_id = ?1 AND used_at IS NULL",
        params![user, now],
    )?;
    Ok(affected > 0)
}

pub(in crate::domain) fn recovery_used_at(
    c: &StorageConnection<'_>,
    user: &str,
) -> Result<Option<Option<i64>>> {
    c.query_row(
        "SELECT used_at FROM recovery_codes WHERE user_id = ?1",
        params![user],
        |r| r.get::<_, Option<i64>>(0),
    )
    .optional()
}
