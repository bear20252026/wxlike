//! 会话生命周期操作：`touch` / `list` / `logout` / `logout_all` / `purge_expired`
//! 的端口实现。SQL、错误码、字段映射与拆分前的 `session.rs` 逐字一致；
//! 本文件只做职责拆分，不改变任何行为。

use crate::sqlport::{ColKind, SqlExec, SqlParam};
use crate::{Audience, IdError, Result};

use super::{int, text, CacheEvent, LogoutOutcome, SessionRow, PURGE_LIMIT};

/// 端口版 `touch`。
pub async fn touch_with<E: SqlExec + ?Sized>(exec: &E, sid: &str, now: i64) -> Result<()> {
    exec.exec(
        "UPDATE sessions SET last_seen = ?2 WHERE sid = ?1",
        &[SqlParam::Text(sid.to_string()), SqlParam::Int(now)],
    )
    .await?;
    Ok(())
}

/// 端口版 `list`。
pub async fn list_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    now: i64,
) -> Result<Vec<SessionRow>> {
    exec.exec(
        "DELETE FROM sessions WHERE user_id = ?1 AND expires_at <= ?2",
        &[SqlParam::Text(user_id.to_string()), SqlParam::Int(now)],
    )
    .await?;
    let rows = exec
        .query_many(
            "SELECT sid, device_id, device_name, ip, created_at, expires_at, last_seen, audience \
         FROM sessions WHERE user_id = ?1 ORDER BY last_seen DESC, created_at DESC",
            &[SqlParam::Text(user_id.to_string())],
            &[
                ColKind::OptText,
                ColKind::Text,
                ColKind::Text,
                ColKind::Text,
                ColKind::Int,
                ColKind::Int,
                ColKind::Int,
                ColKind::Text,
            ],
        )
        .await?;
    rows.into_iter().map(decode_values).collect()
}

fn decode_values(row: Vec<crate::sqlport::SqlValue>) -> Result<SessionRow> {
    let mut it = row.into_iter();
    let sid = match it.next() {
        Some(crate::sqlport::SqlValue::Text(v)) => v,
        Some(crate::sqlport::SqlValue::Null) => String::new(),
        _ => return Err(IdError::Corrupt("session sid column")),
    };
    Ok(SessionRow {
        sid,
        device_id: text(it.next())?,
        device_name: text(it.next())?,
        ip: text(it.next())?,
        created_at: int(it.next())?,
        expires_at: int(it.next())?,
        last_seen: int(it.next())?,
        audience: Audience::parse(&text(it.next())?).ok_or(IdError::Corrupt("audience"))?,
    })
}

/// 端口版 `logout`：**调用方负责事务**（删会话/侧车/刷新链/step-up 必须一起成功）。
pub async fn logout_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    sid: &str,
    now: i64,
) -> Result<LogoutOutcome> {
    let Some(values) = exec
        .query(
            "SELECT device_id FROM sessions WHERE user_id = ?1 AND sid = ?2",
            &[
                SqlParam::Text(user_id.to_string()),
                SqlParam::Text(sid.to_string()),
            ],
            &[ColKind::Text],
        )
        .await?
    else {
        return Err(IdError::NotFound("session"));
    };
    let device_id = values
        .into_iter()
        .next()
        .ok_or(IdError::Corrupt("sessions.row width"))?
        .into_text()?;
    exec.exec(
        "DELETE FROM sessions WHERE user_id = ?1 AND sid = ?2",
        &[
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(sid.to_string()),
        ],
    )
    .await?;
    // 侧车行一并删掉：留着的话同一 sid 复用时（理论上不会，但主键冲突比
    // 残留鉴权数据好排查）会撞 PRIMARY KEY，而更糟的是它继续参与序列号判定。
    exec.exec(
        "DELETE FROM identity_session_meta WHERE sid = ?1",
        &[SqlParam::Text(sid.to_string())],
    )
    .await?;
    let refresh_revoked = crate::refresh::revoke_sid_with(exec, sid, now).await?;
    exec.exec(
        "DELETE FROM identity_step_up WHERE user_id = ?1 AND sid = ?2",
        &[
            SqlParam::Text(user_id.to_string()),
            SqlParam::Text(sid.to_string()),
        ],
    )
    .await?;
    Ok(LogoutOutcome {
        sid: sid.to_string(),
        user_id: user_id.to_string(),
        device_id,
        refresh_revoked,
        cache_events: vec![
            CacheEvent {
                scope: "session",
                key: sid.to_string(),
            },
            CacheEvent {
                scope: "user",
                key: user_id.to_string(),
            },
        ],
    })
}

/// 端口版 `logout_all`：**调用方负责事务**，四张表必须一起成功。
pub async fn logout_all_with<E: SqlExec + ?Sized>(
    exec: &E,
    user_id: &str,
    now: i64,
) -> Result<usize> {
    let revoked = exec
        .exec(
            "DELETE FROM sessions WHERE user_id = ?1",
            &[SqlParam::Text(user_id.to_string())],
        )
        .await?;
    exec.exec(
        "DELETE FROM identity_session_meta WHERE user_id = ?1",
        &[SqlParam::Text(user_id.to_string())],
    )
    .await?;
    crate::refresh::revoke_user_with(exec, user_id, now).await?;
    exec.exec(
        "DELETE FROM identity_step_up WHERE user_id = ?1",
        &[SqlParam::Text(user_id.to_string())],
    )
    .await?;
    Ok(revoked)
}

/// 端口版 `purge_expired`：**调用方负责事务**。
///
/// 用主键 `token` / `sid` 的子查询限量删除，不依赖 `rowid`（PG 视图没有）。
pub async fn purge_expired_with<E: SqlExec + ?Sized>(exec: &E, now: i64) -> Result<usize> {
    let removed = exec
        .exec(
            "DELETE FROM sessions WHERE token IN ( \
             SELECT token FROM sessions WHERE expires_at <= ?1 LIMIT ?2)",
            &[SqlParam::Int(now), SqlParam::Int(PURGE_LIMIT)],
        )
        .await?;
    // 只留"会话已删、侧车还在"的状态会让 `token_record` 返回一条指向不存在的
    // 会话的行；同一批量上限内一起清，两张表不会长期错位。
    exec.exec(
        "DELETE FROM identity_session_meta WHERE sid IN ( \
             SELECT sid FROM identity_session_meta WHERE expires_at <= ?1 LIMIT ?2)",
        &[SqlParam::Int(now), SqlParam::Int(PURGE_LIMIT)],
    )
    .await?;
    Ok(removed)
}
