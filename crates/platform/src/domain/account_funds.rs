//! 账户注销资金闸端口（#684 Stage 3B-1「三账本彻底合一」）。
//!
//! 旧 platform 钱包栈（`wallets`/`redpackets` 表 + 注销事务内 `FOR UPDATE` 锁）
//! 已物理删除；唯一账本是 `wxlike-ledger`（由 `wxlike-commerce` 拥有）。
//! `wxlike-platform` 不能依赖 `wxlike-commerce`（`wallet_layering_guard` 分层约束），
//! 故在此定义**同步端口**，由 server 组合根用 `Arc<Commerce>` 真实注入。
//!
//! 安全语义（fail-closed，不得静默放行）：
//! * `Platform` 默认**不注入**闸；注销作业在缺闸时拒绝注销并报错，绝不把"没接账本"
//!   当成"余额为 0"放行；
//! * 闸查询错误必须经 `?` 传播，不得映射成 0 吞掉；
//! * 可用余额或锁定/托管任一非零都阻止注销，避免静默销毁资金。
//!
//! 跨存储原子性说明：旧实现把余额/托管检查与 platform 注销 DELETE 放在同一个
//! SQLite 写事务里；commerce/ledger 现为独立侧车（3B-1d 迁入唯一 PG 前），本端口
//! 只做注销前的只读资金闸，不与 platform 注销事务共享行锁。跨存储的强一致注销
//! （先冻结 commerce 账户再清 platform 行）随 3B-1d PG 化补齐；在此之前闸为
//! 保守的"非零即拒"，不会放行有资金的账户。

use crate::error::Result;

/// 注销前的资金清空闸。
///
/// 实现方必须只读、原生 async（唯一账本 `wxlike-commerce` 已是 async API），
/// **不得**在实现内部 `block_on` 或自建独立 runtime。
#[async_trait::async_trait]
pub trait AccountFundsGate: Send + Sync {
    /// 用户在唯一账本中的**可用**余额（minor，不含锁定/托管）。
    ///
    /// 不存在钱包视为 0；存储错误必须返回 `Err`，不得映射成 0。
    async fn available_minor(&self, user_id: &str) -> Result<i64>;

    /// 用户在唯一账本中的**锁定/未结算托管**金额（minor，含待结算转账、
    /// 未领取红包冻结等）。非零即视为仍有未结清资金，阻止注销。
    async fn locked_minor(&self, user_id: &str) -> Result<i64>;
}
