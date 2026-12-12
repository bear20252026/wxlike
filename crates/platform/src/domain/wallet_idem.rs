//! 钱包写接口的幂等结果类型（`wallet_idem` 表的钱包侧出口）。
//!
//! 占位生命周期判定、租约接管与失败分类的**单一实现**在 [`crate::domain::idem`]
//! （`wallet_idem` 与通用 `idempotency` 共用同一套状态机与 SQL）；转账/红包
//! 处理器直接调用 [`crate::domain::idem::idem_guard`] /
//! [`crate::domain::idem::idem_complete`] 并传入 [`IDEM_TABLE_WALLET`]。本模块
//! 只保留钱包出口类型 [`WalletIdemOutcome`]，不再保留第二份薄封装。

/// 带幂等键的钱包写操作结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WalletIdemOutcome {
    /// 本次请求真正执行，`String` 是新业务 id（`transfer_id` / `redpacket_id`）。
    Done(String),
    /// 命中同键同参的已完成请求，`serde_json::Value` 是首次响应的原样回放。
    Replay(serde_json::Value),
}

#[cfg(test)]
mod idem_claim_tests {
    use super::super::idem::{idem_claim, idem_complete, Claim, IDEM_LEASE_MS, IDEM_TABLE_WALLET};
    use crate::Platform;

    fn claim(platform: &Platform, user: &str, key: &str, hash: &str, now: i64) -> Claim {
        platform
            .db()
            .with_tx(|port| idem_claim(port, IDEM_TABLE_WALLET, user, key, hash, now))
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
                idem_complete(port, IDEM_TABLE_WALLET, "u", "k", "{\"transfer_id\":\"x\"}")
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
