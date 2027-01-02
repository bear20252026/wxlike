//! 刷新链的「发后继」与「宽限补发」。
//!
//! 从 [`crate::refresh`] 拆出：轮换的主流程读起来应该是"判断—签发—收敛"三步，
//! 而落行、算代数、宽限闸门这些细节只在这里出现一次，被两处签发路径共用。
//!
//! 两处签发入口的差别只有闸门条件：
//!
//! * [`mint_successor_with`]：`used_at IS NULL` —— 正常轮换，一枚令牌只能换一次；
//! * [`mint_grace_successor_with`]：`grace_at IS NULL` —— 响应丢失后的补发，
//!   同一枚旧令牌只补一次，抢输的一方按重放处理（安全侧，不放大窗口）。

use crate::refresh::{ChainRow, Rotated};
use crate::sqlport::{ColKind, SqlExec, SqlParam};
use crate::{digest, random_hex, IdError, Result, REFRESH_TTL_MS, TOKEN_BYTES};

/// 轮换成功后客户端迟迟没收到响应时，允许旧令牌再换一次的时间窗。
///
/// 120 秒够覆盖一次正常的客户端重试，又短到不给盗用者留下可持续的窗口。
pub const REFRESH_GRACE_MS: i64 = 120_000;

/// `used_at` 是否落在宽限窗口内（时钟回拨时按"不在窗口内"处理，安全侧）。
pub(crate) fn within_grace(used_at: i64, now: i64) -> bool {
    now >= used_at && now.saturating_sub(used_at) <= REFRESH_GRACE_MS
}

/// 落一枚后继行（旧行状态由调用方先行条件更新），返回对外可用的 [`Rotated`]。
///
/// 过期时间取 **`now + REFRESH_TTL_MS`（滑动续期）**，不再继承旧行的 `expires_at`：
/// 继承会让"天天使用"的用户在第 30 天被动掉线，与"一直用就一直登录"的产品口径矛盾。
pub(crate) async fn insert_successor<E: SqlExec + ?Sized>(
    exec: &E,
    row: &ChainRow,
    now: i64,
) -> Result<Rotated> {
    let raw = random_hex(TOKEN_BYTES);
    let expires_at = now.saturating_add(REFRESH_TTL_MS);
    let generation = next_generation_with(exec, &row.sid, row.generation).await?;
    exec.exec(
        "INSERT INTO identity_refresh(token_hash, sid, user_id, device_id, audience, \
         generation, created_at, expires_at, used_at, revoked_at) \
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, NULL)",
        &[
            SqlParam::Text(digest(&raw)),
            SqlParam::Text(row.sid.clone()),
            SqlParam::Text(row.user_id.clone()),
            SqlParam::Text(row.device_id.clone()),
            SqlParam::Text(row.audience.as_str().to_string()),
            SqlParam::Int(generation),
            SqlParam::Int(now),
            SqlParam::Int(expires_at),
        ],
    )
    .await?;
    Ok(Rotated {
        sid: row.sid.clone(),
        user_id: row.user_id.clone(),
        device_id: row.device_id.clone(),
        audience: row.audience,
        generation,
        refresh_token: raw,
        expires_at,
    })
}

/// 链上 `generation` 的下一页：`MAX(generation) + 1`。
///
/// 不能简单用 `row.generation + 1`：宽限补发时被重试的旧行不是链头，
/// 直接 +1 会和已经发出的后继撞号，让"代数递增"这个不变量失真。
async fn next_generation_with<E: SqlExec + ?Sized>(
    exec: &E,
    sid: &str,
    fallback: i64,
) -> Result<i64> {
    let rows = exec
        .query(
            "SELECT MAX(generation) FROM identity_refresh WHERE sid = ?1",
            &[SqlParam::Text(sid.to_string())],
            &[ColKind::OptInt],
        )
        .await?;
    let max = rows
        .map(|values| {
            values
                .into_iter()
                .next()
                .ok_or(IdError::Corrupt("identity_refresh.max width"))?
                .into_opt_int()
        })
        .transpose()?
        .flatten();
    Ok(max.map_or(fallback + 1, |m| m + 1))
}

/// 标记旧令牌已用 + 落新令牌；条件更新输给并发时返回 `None`。
pub(crate) async fn mint_successor_with<E: SqlExec + ?Sized>(
    exec: &E,
    row: &ChainRow,
    now: i64,
) -> Result<Option<Rotated>> {
    let n = exec
        .exec(
            "UPDATE identity_refresh SET used_at = ?2 WHERE token_hash = ?1 AND used_at IS NULL",
            &[SqlParam::Text(row.token_hash.clone()), SqlParam::Int(now)],
        )
        .await?;
    if n != 1 {
        return Ok(None);
    }
    insert_successor(exec, row, now).await.map(Some)
}

/// 宽限补发：给"已消费但响应丢失"的旧令牌再发一枚后继。
///
/// `grace_at IS NULL` 的条件更新是并发闸门：同一枚旧令牌只有一次补发机会，
/// 抢输的那次返回 `None`，调用方按重放处理（安全侧，不放大窗口）。
pub(crate) async fn mint_grace_successor_with<E: SqlExec + ?Sized>(
    exec: &E,
    row: &ChainRow,
    now: i64,
) -> Result<Option<Rotated>> {
    let n = exec
        .exec(
            "UPDATE identity_refresh SET grace_at = ?2 WHERE token_hash = ?1 AND grace_at IS NULL",
            &[SqlParam::Text(row.token_hash.clone()), SqlParam::Int(now)],
        )
        .await?;
    if n != 1 {
        return Ok(None);
    }
    insert_successor(exec, row, now).await.map(Some)
}
