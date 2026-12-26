//! 账本、支付、红包、卡券（G06）。
//!
//! 所有资金变更最终落到 `wxlike-ledger` 的不可变复式分录；业务表与分录
//! 共用一个 SQLite 连接，并在一个 `IMMEDIATE` 事务里提交。供应商网络调用
//! 永远发生在事务之外，失败只改状态，不"试试看"再扣一次钱。

pub mod accounts;
pub mod backoffice;
pub mod cards;
pub mod entitlements;
pub mod error;
pub mod http;
pub mod infrastructure;
pub mod orders;
pub mod payments;
mod pg;
pub mod ports;
pub mod redpackets;
pub mod settlement;
pub mod transfers;

mod config;
mod schema;
mod store;
mod sweep;
pub mod testkit;

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError, Weak};

use rusqlite::Connection;

use crate::pg::PgBackend;

pub use config::{CommerceConfig, ProviderCredentials, ProviderMode, SecretBytes};
pub use error::{CommerceError, Result};
pub use ports::{
    Clock, DenyAllMembership, Entropy, GroupMembership, OsEntropy, PaymentProvider, Ports,
    ProviderError, ProviderIntent, ProviderIntentRequest, ProviderPayment, ProviderPaymentStatus,
    ProviderPayout, ProviderPayoutRequest, ProviderPayoutStatus, ProviderRefund,
    ProviderRefundRequest, ProviderStatementRow, StatementKind, SystemClock,
};
pub use wxlike_ledger::{
    AccountType, ClosingReport, Currency, Entry, FundClass, Hold, LedgerError, Money, PostingLine,
    PostingRequest, StatementPage,
};

use crate::error::CommerceError as Error;

/// commerce 组合根。
pub struct Commerce {
    /// SQLite 后端连接；PG 后端下为 `None`（PG 化逐域迁移期间双后端并存）。
    pub(crate) conn: Option<Mutex<Connection>>,
    /// PostgreSQL 后端；SQLite 模式下为 `None`。配置后各域优先走 PG。
    pub(crate) pg: Option<PgBackend>,
    /// 每订单一条进程内支付互斥锁（弱引用缓存）：串行化同进程并发 `pay_order`，
    /// 跨连接/跨进程的取消竞争由 `orders.rs` 的数据库条件认领兜底。
    pub(crate) order_payment_locks: Mutex<HashMap<String, Weak<Mutex<()>>>>,
    pub(crate) config: CommerceConfig,
    pub(crate) ports: Ports,
}

impl Commerce {
    /// 打开数据库并校验配置/供应商模式。
    ///
    /// # Errors
    /// 配置非法、供应商模式与凭据不匹配、目录或建表失败。
    pub fn open(path: Option<&str>, config: CommerceConfig, ports: Ports) -> Result<Self> {
        config.validate()?;
        if ports.provider.mode() != config.credentials.mode {
            return Err(Error::BadInput(
                "provider implementation does not match configured mode".into(),
            ));
        }
        let conn = store::open_conn(path)?;
        Ok(Self {
            conn: Some(Mutex::new(conn)),
            pg: None,
            order_payment_locks: Mutex::new(HashMap::new()),
            config,
            ports,
        })
    }

    /// 打开 PostgreSQL 后端（#684 Stage 3B-1d）。
    ///
    /// 表结构由 `schema/proposals/G06/0001_ledger_commerce.sql` + 根迁移应用；
    /// 本构造器只校验配置/供应商模式并建连接池，不执行 DDL。同步阻塞桥兼容
    /// 普通线程、multi-thread 与 current-thread tokio 上下文（见 `pg.rs`）。
    ///
    /// # Errors
    /// 配置非法、供应商模式与凭据不匹配、连接或健康检查失败。
    pub fn open_pg(url: &str, config: CommerceConfig, ports: Ports) -> Result<Self> {
        config.validate()?;
        if ports.provider.mode() != config.credentials.mode {
            return Err(Error::BadInput(
                "provider implementation does not match configured mode".into(),
            ));
        }
        let pg = PgBackend::open(url)?;
        Ok(Self {
            conn: None,
            pg: Some(pg),
            order_payment_locks: Mutex::new(HashMap::new()),
            config,
            ports,
        })
    }

    /// 从组合根显式注入的 PostgreSQL 共享句柄打开（不新建池/runtime）。
    ///
    /// 组合根应只调用一次 `SharedPg::connect`，再把 clone 注入 commerce 与其它
    /// PG 域，保证全进程共用一个连接池与同步桥 runtime。
    ///
    /// # Errors
    /// 配置非法或供应商模式不匹配。
    pub fn open_pg_shared(
        shared: wxlike_pg_runtime::SharedPg,
        config: CommerceConfig,
        ports: Ports,
    ) -> Result<Self> {
        config.validate()?;
        if ports.provider.mode() != config.credentials.mode {
            return Err(Error::BadInput(
                "provider implementation does not match configured mode".into(),
            ));
        }
        let pg = PgBackend::from_shared(shared);
        Ok(Self {
            conn: None,
            pg: Some(pg),
            order_payment_locks: Mutex::new(HashMap::new()),
            config,
            ports,
        })
    }

    /// 内存库（测试/演示）。
    ///
    /// # Errors
    /// 配置非法或建表失败。
    pub fn in_memory(config: CommerceConfig, ports: Ports) -> Result<Self> {
        Self::open(None, config, ports)
    }

    /// 本地/嵌入式演示与单测用的真实沙箱 commerce（仍走真账本与状态机）。
    pub fn sandbox_in_memory() -> Result<Self> {
        Self::sandbox_in_memory_with_handle().map(|(commerce, _handle)| commerce)
    }

    /// 同上，并返回沙箱控制句柄（测试注入对账单差异/故障用）。
    pub fn sandbox_in_memory_with_handle() -> Result<(Self, infrastructure::SandboxHandle)> {
        let config = CommerceConfig::sandbox(b"wxlike-sandbox-dev".to_vec());
        let provider = std::sync::Arc::new(infrastructure::SandboxProvider::new());
        let handle = provider.handle();
        let ports = Ports::new(provider, std::sync::Arc::new(DenyAllMembership));
        Ok((Self::in_memory(config, ports)?, handle))
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        match self.conn.as_ref() {
            Some(conn) => conn.lock().unwrap_or_else(PoisonError::into_inner),
            None => panic!("commerce SQLite backend is not configured"),
        }
    }

    pub(crate) fn now(&self) -> i64 {
        self.ports.clock.now_ms()
    }

    pub(crate) fn entropy(&self) -> &dyn Entropy {
        self.ports.entropy.as_ref()
    }

    /// 供应商稳定标识，用于账户名与对账。
    pub(crate) fn provider_name(&self) -> &'static str {
        match self.config.credentials.mode {
            ProviderMode::Sandbox => "sandbox",
            ProviderMode::Live => "live",
        }
    }

    /// 配置的只读视图。
    #[must_use]
    pub fn config(&self) -> &CommerceConfig {
        &self.config
    }

    /// 复核全账本：每笔分录自平衡、每个币种总和为零。
    ///
    /// # Errors
    /// 账本不一致或存储失败。
    pub fn verify_books(&self) -> Result<()> {
        if let Some(pg) = &self.pg {
            return pg.verify_books();
        }
        let conn = self.lock();
        wxlike_ledger::verify_journals(&conn)?;
        if !wxlike_ledger::total_sum_is_zero(&conn)? {
            return Err(Error::Ledger(
                wxlike_ledger::LedgerError::ConservationViolated("currency total".into()),
            ));
        }
        Ok(())
    }
}

/// 账本 schema 版本（供 G00 迁移登记核对）。
#[must_use]
pub fn ledger_schema_version() -> i64 {
    wxlike_ledger::SCHEMA_VERSION
}

/// commerce schema 版本。
#[must_use]
pub fn commerce_schema_version() -> i64 {
    schema::SCHEMA_VERSION
}
