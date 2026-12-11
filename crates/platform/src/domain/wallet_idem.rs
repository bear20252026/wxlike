//! 钱包写接口的事务内幂等状态机。
//!
//! 占位生命周期判定（`Fresh` / `Replay` / `Conflict` / `InFlight`）、租约
//! 过期接管与失败分类集中在本模块；SQL 全部走
//! [`crate::domain::repo::wallet_idem`]，业务处理器（转账/红包）只负责在
//! 拿到 [`Claim`] 后执行动作，不再内嵌多分支分类。

use crate::error::{PlatformError, Result};
use crate::storage::StorageConnection;

use super::repo::wallet_idem::{idem_claim_insert, idem_fetch, idem_gc, idem_takeover, IdemRow};

/// `Idempotency-Key` 的有效期：同键同参在这段时间内重放同一结果。
pub const IDEMPOTENCY_TTL_MS: i64 = 24 * 60 * 60 * 1000;

/// 带幂等键的钱包写操作结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalletIdemOutcome {
    /// 本次请求真正执行，`String` 是新业务 id（`transfer_id` / `redpacket_id`）。
    Done(String),
    /// 命中同键同参的已完成请求，`serde_json::Value` 是首次响应的原样回放。
    Replay(serde_json::Value),
}

/// 事务内幂等占位的判定结果。
pub(crate) enum Claim {
    /// 本次插入占位成功，继续执行业务写。
    Fresh,
    /// 同键同参且已完成：原样回放首次响应（不再动钱）。
    Replay(String),
    /// 同键异参：409，不得动钱。
    Conflict,
    /// 同键同参但上一笔仍在进行（租约未过期）：409，客户端稍后重试。
    InFlight { retry_after_ms: u64 },
}

/// 幂等键上下文：客户端 `Idempotency-Key` + 影响结果的参数指纹。
pub(crate) struct IdemCtx<'a> {
    pub(crate) key: &'a str,
    pub(crate) request_hash: &'a str,
}

/// 占位租约：`in_progress` 行超过该时长未完成，允许后来者条件接管。
///
/// 单事务提交模型下 SQLite 不会留下持久 `in_progress`（事务回滚占位即消失）；
/// 租约主要服务 PG 连接丢失/进程崩溃后的接管与并发防御。
const IDEM_LEASE_MS: i64 = 30_000;

/// 在**业务事务内、业务写之前**执行幂等占位。
///
/// 插入成功 → [`Claim::Fresh`]；冲突则读已有行按 `request_hash`/`state`/租约
/// 分类。调用方在同一事务内完成业务写后必须调 `idem_complete` 把行置为
/// `done`；事务回滚时占位行一并回滚，不会留下半提交状态。
pub(crate) fn idem_claim(
    port: &StorageConnection<'_>,
    user_id: &str,
    key: &str,
    request_hash: &str,
    now: i64,
) -> Result<Claim> {
    let lease_until = now + IDEM_LEASE_MS;
    if idem_claim_insert(port, user_id, key, request_hash, now, lease_until)? {
        // 顺手清理过期 done 行（与占位同事务，失败一起回滚）。
        idem_gc(port, now - IDEMPOTENCY_TTL_MS)?;
        return Ok(Claim::Fresh);
    }
    let Some(row) = idem_fetch(port, user_id, key)? else {
        // 插入冲突却读不到：并发删除/存储异常，保守让客户端稍后重试。
        return Ok(Claim::InFlight {
            retry_after_ms: 1_000,
        });
    };
    match classify_claim(&row, request_hash, now) {
        ClaimDecision::Claim(claim) => Ok(claim),
        ClaimDecision::Takeover => {
            // 租约过期：条件 UPDATE 接管；输掉并发则退化为 InFlight。
            if idem_takeover(port, user_id, key, request_hash, now, lease_until)? {
                Ok(Claim::Fresh)
            } else {
                Ok(Claim::InFlight {
                    retry_after_ms: 1_000,
                })
            }
        }
    }
}

/// 事务内幂等守卫：执行占位并把 [`Claim`] 分类转成处理器可直接返回的结果。
///
/// * `Ok(None)`：`Fresh`，处理器继续执行业务写；
/// * `Ok(Some(outcome))`：命中同键同参的已完成请求，处理器直接回放返回；
/// * `Err(_)`：异参冲突或上一笔仍在进行，事务回滚、不动钱。
///
/// 转账与红包创建共用这一段，避免两个处理器各写一份四分支分发。
pub(crate) fn idem_guard(
    port: &StorageConnection<'_>,
    user_id: &str,
    ctx: Option<&IdemCtx<'_>>,
    now: i64,
) -> Result<Option<WalletIdemOutcome>> {
    let Some(ctx) = ctx else {
        return Ok(None);
    };
    match idem_claim(port, user_id, ctx.key, ctx.request_hash, now)? {
        Claim::Fresh => Ok(None),
        Claim::Replay(response) => {
            let value = serde_json::from_str(&response).unwrap_or_else(|_| serde_json::json!({}));
            Ok(Some(WalletIdemOutcome::Replay(value)))
        }
        Claim::Conflict => Err(PlatformError::Conflict(
            "idempotency key reused with different parameters".into(),
        )),
        Claim::InFlight { retry_after_ms } => Err(PlatformError::Conflict(format!(
            "idempotency key request is still in progress; retry after {retry_after_ms}ms"
        ))),
    }
}

/// 纯分类结果：直接给出 [`Claim`]，或提示调用方对租约过期的 `in_progress`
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
mod idem_claim_tests {
    use super::*;
    use crate::Platform;

    fn claim(platform: &Platform, user: &str, key: &str, hash: &str, now: i64) -> Claim {
        platform
            .db()
            .with_tx(|port| idem_claim(port, user, key, hash, now))
            .expect("claim tx")
    }

    /// 状态机：Fresh → InFlight（租约内）→ Conflict（异参）→ 租约过期接管
    /// → done 后 Replay；`(user_id,key)` 维度隔离。
    #[test]
    fn claim_state_machine_fresh_inflight_conflict_takeover_replay() {
        let p = Platform::in_memory().unwrap();
        let now = 1_000_000i64;

        assert!(matches!(claim(&p, "u", "k", "h", now), Claim::Fresh));
        // 同键同参、租约未过期 → InFlight（不重复执行）。
        assert!(matches!(
            claim(&p, "u", "k", "h", now + 1_000),
            Claim::InFlight { .. }
        ));
        // 同键异参 → Conflict，即使租约有效也不得动钱。
        assert!(matches!(
            claim(&p, "u", "k", "h2", now + 1_000),
            Claim::Conflict
        ));
        // 租约过期 → 条件接管 Fresh。
        assert!(matches!(
            claim(&p, "u", "k", "h", now + IDEM_LEASE_MS + 1),
            Claim::Fresh
        ));
        // 业务成功同事务置 done 后 → Replay 首次响应。
        p.db()
            .with_tx(|port| {
                super::super::repo::wallet_idem::idem_complete(
                    port,
                    "u",
                    "k",
                    "{\"transfer_id\":\"x\"}",
                )
            })
            .unwrap();
        assert!(matches!(
            claim(&p, "u", "k", "h", now + IDEM_LEASE_MS + 2),
            Claim::Replay(_)
        ));
        // 不同 user 维度的同 key 互不影响。
        assert!(matches!(claim(&p, "u2", "k", "h", now), Claim::Fresh));
    }
}
