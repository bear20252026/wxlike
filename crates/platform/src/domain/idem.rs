//! 事务内幂等状态机（通用 `idempotency` 表的**单一实现**）。
//!
//! 占位生命周期判定（`Fresh` / `Replay` / `Conflict` / `InFlight`）、租约
//! 过期接管与失败分类集中在本模块；SQL 全部走
//! [`crate::domain::repo::wallet_idem`]（通用幂等表的唯一 SQL 实现）。
//! 业务处理器（建群/加人等）只负责在拿到 `Claim` 后执行动作，不再内嵌
//! 多分支分类，也不允许再写第二份状态机。
//!
//! 表名由调用方传入（[`IDEM_TABLE_GENERIC`]）；历史钱包专用 `wallet_idem` 表
//! 已随 #684 旧钱包栈删除，列形状一致（`state` / `lease_until_ms` / 可空 `response`）。

use crate::error::{PlatformError, Result};
use crate::storage::StorageConnection;

use super::repo::wallet_idem::{
    claim_insert, complete as repo_complete, fetch, gc as repo_gc, takeover, IdemRow,
};

/// 请求指纹：把会影响结果的参数串起来做一次 SHA-256（风格与
/// `server` 的幂等 msg_id 派生一致）。
///
/// 原 `domain::wallet::request_hash` 随旧钱包栈删除迁到此处：建群/加人等
/// 通用幂等写与钱包无关，指纹纯函数不应留在将被删除的钱包域里。
/// #684 3B-2f：关系域建群/加人幂等迁入 server 后复用，提升为 `pub`。
pub fn request_hash(parts: &[&str]) -> String {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in parts {
        hasher.update(part.as_bytes());
        // NUL 分隔：字段值里出现分隔符也不能拼出同一指纹
        hasher.update([0]);
    }
    hex::encode(hasher.finalize())
}

/// `Idempotency-Key` 的有效期：同键同参在这段时间内重放同一结果。
pub(crate) const IDEMPOTENCY_TTL_MS: i64 = 24 * 60 * 60 * 1000;

/// 通用写操作幂等表（建群/加人等群域写）。
///
/// 旧钱包专用 `wallet_idem` 表随 #684 钱包栈删除；`repo::wallet_idem` 里的
/// SQL 实现仍被本通用状态机复用（表名由调用方传入），故保留该仓储模块。
/// #684 3B-2f：关系域幂等表名常量供 server 挂载复用，提升为 `pub`。
pub const IDEM_TABLE_GENERIC: &str = "idempotency";

/// 事务内幂等占位的判定结果。
pub(crate) enum Claim {
    /// 本次插入占位成功，继续执行业务写。
    Fresh,
    /// 同键同参且已完成：原样回放首次响应（`String` 是首次响应 JSON）。
    Replay(String),
    /// 同键异参：409，不得执行业务写。
    Conflict,
    /// 同键同参但上一笔仍在进行（租约未过期）：409，客户端稍后重试。
    InFlight { retry_after_ms: u64 },
}

/// 幂等键上下文：客户端 `Idempotency-Key` + 影响结果的参数指纹。
/// #684 3B-2f：server 关系挂载的 HTTP 层构造该上下文，提升为 `pub`（字段同 pub）。
pub struct IdemCtx<'a> {
    pub key: &'a str,
    pub request_hash: &'a str,
}

/// 占位租约：`in_progress` 行超过该时长未完成，允许后来者条件接管。
///
/// 单事务提交模型下 SQLite 不会留下持久 `in_progress`（事务回滚占位即消失）；
/// 租约主要服务 PG 连接丢失/进程崩溃后的接管与并发防御。
pub(crate) const IDEM_LEASE_MS: i64 = 30_000;

/// 在**业务事务内、业务写之前**执行幂等占位。
///
/// 插入成功 → [`Claim::Fresh`]；冲突则读已有行按 `request_hash`/`state`/租约
/// 分类。调用方在同一事务内完成业务写后必须调 [`idem_complete`] 把行置为
/// `done`；事务回滚时占位行一并回滚，不会留下半提交状态。
pub(crate) async fn idem_claim(
    port: &StorageConnection,
    table: &str,
    user_id: &str,
    key: &str,
    request_hash: &str,
    now: i64,
) -> Result<Claim> {
    let lease_until = now + IDEM_LEASE_MS;
    if claim_insert(port, table, user_id, key, request_hash, now, lease_until).await? {
        // 顺手清理过期 done 行（与占位同事务，失败一起回滚）。
        idem_gc(port, table, now - IDEMPOTENCY_TTL_MS).await?;
        return Ok(Claim::Fresh);
    }
    let Some(row) = fetch(port, table, user_id, key).await? else {
        // 插入冲突却读不到：并发删除/存储异常，保守让客户端稍后重试。
        return Ok(Claim::InFlight {
            retry_after_ms: 1_000,
        });
    };
    match classify_claim(&row, request_hash, now) {
        ClaimDecision::Claim(claim) => Ok(claim),
        ClaimDecision::Takeover => {
            // 租约过期：条件 UPDATE 接管；输掉并发则退化为 InFlight。
            if takeover(port, table, user_id, key, request_hash, now, lease_until).await? {
                Ok(Claim::Fresh)
            } else {
                Ok(Claim::InFlight {
                    retry_after_ms: 1_000,
                })
            }
        }
    }
}

/// 事务内幂等守卫：执行占位并把 `Claim` 分类转成处理器可直接返回的结果。
///
/// * `Ok(None)`：`Fresh`，处理器继续执行业务写；
/// * `Ok(Some(value))`：命中同键同参的已完成请求，处理器直接回放返回；
/// * `Err(_)`：异参冲突或上一笔仍在进行，事务回滚、不执行业务写。
///
/// #684 3B-2f：server 关系挂载建群幂等复用，提升为 `pub`。
pub async fn idem_guard(
    port: &StorageConnection,
    table: &str,
    user_id: &str,
    ctx: Option<&IdemCtx<'_>>,
    now: i64,
) -> Result<Option<serde_json::Value>> {
    let Some(ctx) = ctx else {
        return Ok(None);
    };
    match idem_claim(port, table, user_id, ctx.key, ctx.request_hash, now).await? {
        Claim::Fresh => Ok(None),
        Claim::Replay(response) => {
            let value = serde_json::from_str(&response).unwrap_or_else(|_| serde_json::json!({}));
            Ok(Some(value))
        }
        Claim::Conflict => Err(PlatformError::Conflict(
            "idempotency key reused with different parameters".into(),
        )),
        Claim::InFlight { retry_after_ms } => Err(PlatformError::Conflict(format!(
            "idempotency key request is still in progress; retry after {retry_after_ms}ms"
        ))),
    }
}

/// 业务成功后在**同一事务**内把占位行置为 `done` 并回写首次响应。
/// #684 3B-2f：server 关系挂载复用，提升为 `pub`。
pub async fn idem_complete(
    port: &StorageConnection,
    table: &str,
    user_id: &str,
    key: &str,
    response_json: &str,
) -> Result<()> {
    repo_complete(port, table, user_id, key, response_json).await
}

/// 过期 `done` 行清理（24h TTL）。`in_progress` 行不删，由租约接管处理。
pub(crate) async fn idem_gc(port: &StorageConnection, table: &str, cutoff: i64) -> Result<()> {
    repo_gc(port, table, cutoff).await
}

/// 纯分类结果：直接给出 `Claim`，或提示调用方对租约过期的 `in_progress`
/// 行执行条件接管 SQL（接管是动作，不放进纯函数）。
enum ClaimDecision {
    Claim(Claim),
    Takeover,
}

/// 纯分类函数：把读到的占位行 + 请求指纹 + 当前时间映射成 [`ClaimDecision`]。
///
/// 不碰数据库，便于单测覆盖 `done`/`in_progress`/租约过期/异参/未知状态。
fn classify_claim(row: &IdemRow, request_hash: &str, now: i64) -> ClaimDecision {
    if row.request_hash != request_hash {
        return ClaimDecision::Claim(Claim::Conflict);
    }
    match row.state.as_str() {
        "done" => ClaimDecision::Claim(Claim::Replay(row.response.clone().unwrap_or_default())),
        "in_progress" => {
            if row.lease_until_ms > now {
                ClaimDecision::Claim(Claim::InFlight {
                    retry_after_ms: (row.lease_until_ms - now).max(0) as u64,
                })
            } else {
                ClaimDecision::Takeover
            }
        }
        // 未知状态保守 409，避免把坏行当成功重放。
        _ => ClaimDecision::Claim(Claim::Conflict),
    }
}

#[cfg(test)]
mod idem_core_tests {
    use super::*;
    use crate::params;
    use crate::Platform;

    async fn claim(
        platform: &Platform,
        table: &str,
        user: &str,
        key: &str,
        hash: &str,
        now: i64,
    ) -> Claim {
        platform
            .db()
            .with_tx(|port| async move { idem_claim(&port, table, user, key, hash, now).await })
            .await
            .expect("claim tx")
    }

    /// 通用表与钱包表共用状态机：Fresh → InFlight → Conflict → 租约接管
    /// → done 后 Replay；`(user_id,key)` 维度隔离。
    #[tokio::test]
    async fn generic_table_state_machine_and_user_isolation() {
        let p = Platform::in_memory().unwrap();
        let now = 1_000_000i64;
        let t = IDEM_TABLE_GENERIC;

        assert!(matches!(
            claim(&p, t, "u", "k", "h", now).await,
            Claim::Fresh
        ));
        assert!(matches!(
            claim(&p, t, "u", "k", "h", now + 1_000).await,
            Claim::InFlight { .. }
        ));
        assert!(matches!(
            claim(&p, t, "u", "k", "h2", now + 1_000).await,
            Claim::Conflict
        ));
        assert!(matches!(
            claim(&p, t, "u", "k", "h", now + IDEM_LEASE_MS + 1).await,
            Claim::Fresh
        ));
        p.db()
            .with_tx(|port| async move { idem_complete(&port, t, "u", "k", "{\"ok\":true}").await })
            .await
            .unwrap();
        assert!(matches!(
            claim(&p, t, "u", "k", "h", now + IDEM_LEASE_MS + 2).await,
            Claim::Replay(_)
        ));
        // 不同 user 维度的同 key 互不影响（S-04 跨用户碰撞回归的状态机层）。
        assert!(matches!(
            claim(&p, t, "u2", "k", "h", now).await,
            Claim::Fresh
        ));
    }

    /// TTL GC：过期 done 行被删，未过期 done 行与 in_progress 行保留。
    #[tokio::test]
    async fn gc_deletes_only_expired_done_rows() {
        let p = Platform::in_memory().unwrap();
        let t = IDEM_TABLE_GENERIC;
        // 用真实量级的毫秒时间戳，避免 24h TTL 把小整数 cutoff 压成负数。
        let now = 1_700_000_000_000i64;
        let expired = now - IDEMPOTENCY_TTL_MS - 1_000;
        p.db()
            .with_tx(|port| async move {
                // 一条过期 done（created_at 早于 cutoff）。
                claim_insert(&port, t, "u", "old", "h", expired, expired + 1)
                    .await
                    .unwrap();
                idem_complete(&port, t, "u", "old", "{}").await.unwrap();
                // 一条新鲜 done。
                claim_insert(&port, t, "u", "new", "h", now, now + 1)
                    .await
                    .unwrap();
                idem_complete(&port, t, "u", "new", "{}").await.unwrap();
                // 一条 in_progress（租约未过），GC 不得删。
                claim_insert(&port, t, "u", "busy", "h", now, now + 60_000)
                    .await
                    .unwrap();
                Ok(())
            })
            .await
            .unwrap();

        p.db()
            .with_tx(|port| async move { idem_gc(&port, t, now - IDEMPOTENCY_TTL_MS).await })
            .await
            .unwrap();

        async fn count(p: &Platform, key: &str) -> i64 {
            p.db()
                .acquire()
                .query_row(
                    "SELECT COUNT(*) FROM idempotency WHERE user_id = 'u' AND key = ?1",
                    params![key],
                    |r| r.get::<_, i64>(0),
                )
                .await
                .unwrap()
        }
        assert_eq!(count(&p, "old").await, 0, "过期 done 行必须被 GC");
        assert_eq!(count(&p, "new").await, 1, "未过期 done 行保留");
        assert_eq!(
            count(&p, "busy").await,
            1,
            "in_progress 行不被 GC（租约接管负责）"
        );
    }
}
