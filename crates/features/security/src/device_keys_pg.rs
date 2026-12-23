//! G02-03 多设备密钥分发 —— 原生 async PostgreSQL 仓储（#684 3B-2a）。
//!
//! 与 [`super::device_keys`]（rusqlite 同步实现）语义逐字对齐：
//!
//! * 发布/轮换前共用 [`super::device_keys::validate`]（结构 + 验签 + 归属）；
//! * 轮换要求设备已有活跃密钥行（不存在 → [`SecError::NotFound`]），身份公钥
//!   必须变化（不变 → [`SecError::Conflict`]），`epoch + 1` 并写 `security_rotation`
//!   审计；
//! * 并发安全：事务内 `SELECT ... FOR UPDATE` 锁住设备行，UPDATE 再带
//!   `epoch = $old` 条件 CAS（双保险），并发轮换只有一个提交，其余在锁释放后
//!   读到新身份并按 "identity unchanged" 冲突返回，不会丢代次或重复写审计。
//!
//! 本模块**只做原生 async sqlx**：池由 server 经 `wxlike_platform::PgStorage`
//! 注入，函数内不建 tokio Runtime、不 `block_on`、不 `spawn_blocking`。SQLite
//! 后端仍走 [`super::device_keys::rotate`] 同步域函数，由 server 经既有阻塞框架
//! 绑定执行。

use sqlx::PgPool;
use wxlike_core::e2ee::PreKeyBundle;

use crate::device_keys::{
    encode_otks, epoch_from_db, epoch_to_db, merge, pairs_of, parse_otks, validate,
};
use crate::{Result, SecError};

/// 发布/续期一台设备的密钥包（PG）。返回当前 `epoch`。
///
/// 与 SQLite [`super::device_keys::publish`] 同语义：新设备插入 epoch=0；
/// 活跃行同身份只合并 OTK、不抬 epoch；身份变化必须走 [`rotate_pg`]。
/// 已撤销行（`revoked_at IS NOT NULL`）在插入分支经 `ON CONFLICT DO UPDATE`
/// 复活（与 SQLite 一致）。
pub async fn publish_pg(
    pool: &PgPool,
    user: &str,
    device_id: &str,
    bundle: &PreKeyBundle,
    now: i64,
) -> Result<u64> {
    validate(user, bundle)?;
    let mut tx = pool.begin().await?;

    let existing: Option<(String, String, i64)> = sqlx::query_as(
        "SELECT identity, otks, epoch FROM security_device_key \
         WHERE device_id = $1 AND revoked_at IS NULL FOR UPDATE",
    )
    .bind(device_id)
    .fetch_optional(&mut *tx)
    .await?;

    match existing {
        None => {
            let otks = encode_otks(&pairs_of(bundle))?;
            sqlx::query(
                "INSERT INTO security_device_key(device_id, user_id, identity, identity_signing, \
                 signature, otks, epoch, created_at, updated_at, revoked_at) \
                 VALUES($1, $2, $3, $4, $5, $6, 0, $7, $7, NULL) \
                 ON CONFLICT (device_id) DO UPDATE SET user_id = $2, identity = $3, \
                 identity_signing = $4, signature = $5, otks = $6, updated_at = $7, \
                 revoked_at = NULL",
            )
            .bind(device_id)
            .bind(user)
            .bind(&bundle.identity)
            .bind(&bundle.identity_signing)
            .bind(&bundle.signature)
            .bind(otks)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(0)
        }
        Some((identity, otks, epoch_raw)) => {
            let epoch = epoch_from_db(epoch_raw)?;
            if identity != bundle.identity {
                return Err(SecError::Conflict("identity change requires rotate"));
            }
            let merged = merge(&parse_otks(&otks)?, &pairs_of(bundle));
            sqlx::query(
                "UPDATE security_device_key SET signature = $2, otks = $3, updated_at = $4 \
                 WHERE device_id = $1",
            )
            .bind(device_id)
            .bind(&bundle.signature)
            .bind(encode_otks(&merged)?)
            .bind(now)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(epoch)
        }
    }
}

/// 轮换设备身份密钥（PG）：`epoch + 1`，事务内更新设备行并写审计。
///
/// 错误分类（与 SQLite [`super::device_keys::rotate`] 一致，HTTP 层映射状态码）：
/// * 包结构/验签/归属失败 → [`SecError::BadInput`] / [`SecError::Crypto`]（400）；
/// * 设备不存在或已撤销 → [`SecError::NotFound`]（404）；
/// * 身份公钥未变化，或并发 CAS 失败 → [`SecError::Conflict`]（409）；
/// * sqlx/序列化/坏 epoch → 对应错误（HTTP 500，不回显内部细节）。
pub async fn rotate_pg(
    pool: &PgPool,
    user: &str,
    device_id: &str,
    bundle: &PreKeyBundle,
    reason: &str,
    now: i64,
) -> Result<u64> {
    // 验签/结构/归属在开事务前完成：坏包不占行锁、不产生任何写。
    validate(user, bundle)?;

    let mut tx = pool.begin().await?;

    // 锁设备活跃行：并发轮换在同一行上串行化。不存在（含已撤销）→ NotFound，
    // 不静默插入轮换记录（与 SQLite 域函数一致）。
    let current: Option<(String, i64)> = sqlx::query_as(
        "SELECT identity, epoch FROM security_device_key \
         WHERE device_id = $1 AND user_id = $2 AND revoked_at IS NULL FOR UPDATE",
    )
    .bind(device_id)
    .bind(user)
    .fetch_optional(&mut *tx)
    .await?;

    let Some((identity, epoch_raw)) = current else {
        return Err(SecError::NotFound("device key"));
    };
    let epoch = epoch_from_db(epoch_raw)?;
    if identity == bundle.identity {
        // 没换身份密钥不算轮换：回滚（drop tx）并冲突返回，不写审计。
        return Err(SecError::Conflict("identity unchanged"));
    }

    let next = epoch + 1;
    let next_db = epoch_to_db(next)?;
    let otks = encode_otks(&pairs_of(bundle))?;

    // 条件 CAS：FOR UPDATE 已串行化，这里再以 epoch 旧值为条件，显式守住
    // “epoch 必须从读到的代次 +1”的不变量；0 行命中说明被并发改动，按冲突处理。
    let updated = sqlx::query(
        "UPDATE security_device_key SET identity = $3, identity_signing = $4, signature = $5, \
         otks = $6, epoch = $7, updated_at = $8 \
         WHERE device_id = $1 AND user_id = $2 AND epoch = $9 AND revoked_at IS NULL",
    )
    .bind(device_id)
    .bind(user)
    .bind(&bundle.identity)
    .bind(&bundle.identity_signing)
    .bind(&bundle.signature)
    .bind(otks)
    .bind(next_db)
    .bind(now)
    // CAS 旧代次必须以 i64 绑定（sqlx Postgres 不支持 u64）；`epoch_raw` 即
    // `FOR UPDATE` 读出的原始 BIGINT 列值，与 `epoch_from_db(epoch_raw)` 同义。
    .bind(epoch_raw)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(SecError::Conflict("epoch changed concurrently"));
    }

    sqlx::query(
        "INSERT INTO security_rotation(user_id, device_id, epoch, reason, at) \
         VALUES($1, $2, $3, $4, $5)",
    )
    .bind(user)
    .bind(device_id)
    .bind(next_db)
    .bind(reason)
    .bind(now)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(next)
}

/// 当前代次（不存在 → `None`）。与 SQLite [`super::device_keys::epoch_of`] 同口径，
/// 不滤 revoked（运维/测试读取历史代次）。
pub async fn epoch_of_pg(pool: &PgPool, user: &str, device_id: &str) -> Result<Option<u64>> {
    let row: Option<(i64,)> = sqlx::query_as(
        "SELECT epoch FROM security_device_key WHERE device_id = $1 AND user_id = $2",
    )
    .bind(device_id)
    .bind(user)
    .fetch_optional(pool)
    .await?;
    row.map(|(epoch_raw,)| epoch_from_db(epoch_raw)).transpose()
}

/// 某设备的轮换审计行数（测试断言用；生产审计走只读查询面）。
pub async fn rotation_count_pg(pool: &PgPool, device_id: &str) -> Result<i64> {
    let (count,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM security_rotation WHERE device_id = $1")
            .bind(device_id)
            .fetch_one(pool)
            .await?;
    Ok(count)
}

/// 某设备最近一条轮换审计 `(epoch, reason)`（测试断言用）。
pub async fn latest_rotation_pg(pool: &PgPool, device_id: &str) -> Result<Option<(i64, String)>> {
    let row: Option<(i64, String)> = sqlx::query_as(
        "SELECT epoch, reason FROM security_rotation \
         WHERE device_id = $1 ORDER BY seq DESC LIMIT 1",
    )
    .bind(device_id)
    .fetch_optional(pool)
    .await?;
    Ok(row)
}
