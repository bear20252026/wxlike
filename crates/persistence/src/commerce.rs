//! 管理后台 commerce 运营域跨后端端口（G00-04 PG repository）。
//!
//! 与 [`crate::users::UsersRepo`] 同风格：纯 trait + DTO，不依赖驱动。
//! SQLite 实现位于 `wxlike-admin` 的 `commerce::sqlite_repo`（委托既有
//! `commerce/helpers.rs` 与 `g14_*` 表），PostgreSQL 实现位于
//! `commerce::pg`（`PgCommerceRepo`，物理表名沿用 admin 既有 `g14_*`
//! 命名，PG DDL 是 `crates/admin/migrations/0001_g14_ops.sql` 的忠实类型翻译；
//! 生产 PG 迁移另由 G00 收口，本任务只交付测试库 DDL 与仓库实现）。
//!
//! 覆盖：商户、订单投影、卡券与核销、退款（幂等 + 累计容量）、人工补账分录、
//! 对账差异。金额单位均为分（`i64`），时间为 Unix 毫秒。

use serde::{Deserialize, Serialize};

/// 商户行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommerceMerchantRow {
    pub id: String,
    pub name: String,
    pub state: String,
    pub payout_masked: String,
    pub created_at: i64,
}

/// 订单投影行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommerceOrderRow {
    pub id: String,
    pub merchant_id: String,
    pub internal_no: String,
    pub external_no: String,
    pub amount_cents: i64,
    pub currency: String,
    pub state: String,
    pub created_at: i64,
}

/// 卡券行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommerceCardRow {
    pub id: String,
    pub merchant_id: String,
    pub title: String,
    pub face_value_cents: i64,
    pub state: String,
    pub issued_at: i64,
}

/// 退款单（含幂等键）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommerceRefundRow {
    pub id: String,
    pub order_id: String,
    pub amount_cents: i64,
    pub state: String,
    pub reason: String,
    pub requested_by: String,
    pub approved_by: Option<String>,
    pub second_approver: Option<String>,
    /// 幂等键：仅仓储层使用，admin 旧服务路径不序列化到响应。
    #[serde(skip)]
    pub idem: String,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 补账分录行（一张凭证多行）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommerceJournalEntryRow {
    pub id: String,
    pub entry_no: String,
    /// 凭证内行号：仅仓储层使用，admin 旧服务路径不序列化到响应。
    #[serde(skip)]
    pub line_no: i64,
    pub account: String,
    pub direction: String,
    pub amount_cents: i64,
    pub memo: String,
    pub source: String,
    pub created_by: String,
    pub created_at: i64,
}

/// 对账差异行。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommerceReconDiffRow {
    pub id: String,
    pub batch: String,
    pub external_no: String,
    pub internal_no: String,
    pub kind: String,
    pub amount_delta_cents: i64,
    pub state: String,
    pub note: String,
    pub resolved_by: Option<String>,
    pub resolved_at: Option<i64>,
}

/// 一条补账分录输入。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommerceJournalLine {
    pub account: String,
    /// `debit` / `credit`。
    pub direction: String,
    pub amount_cents: i64,
}

/// commerce 运营域唯一端口。
///
/// 并发正确性口径：
/// * 退款幂等键 `idem` 唯一约束 + 先查后插（PG 侧 `ON CONFLICT`/23505 回查）；
/// * 同一订单累计退款容量在 PG 侧用 `SELECT ... FOR UPDATE` 锁订单行后求和，
///   等价于 SQLite 侧单写锁内的 `ensure_refund_capacity`，并发双写不超发；
/// * 卡券核销在 PG 侧锁卡行 + 状态条件更新，同一张卡只核销一次。
pub trait CommerceRepo {
    type Error;

    // -- 商户与订单 ---------------------------------------------------------

    fn insert_merchant(&self, merchant: &CommerceMerchantRow) -> Result<(), Self::Error>;
    fn list_merchants(&self) -> Result<Vec<CommerceMerchantRow>, Self::Error>;

    fn insert_order(&self, order: &CommerceOrderRow) -> Result<(), Self::Error>;
    fn get_order(&self, id: &str) -> Result<Option<CommerceOrderRow>, Self::Error>;
    fn list_orders(
        &self,
        merchant_id: Option<&str>,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<CommerceOrderRow>, Self::Error>;

    // -- 卡券 ---------------------------------------------------------------

    fn insert_card(&self, card: &CommerceCardRow) -> Result<(), Self::Error>;
    fn get_card(&self, id: &str) -> Result<Option<CommerceCardRow>, Self::Error>;
    fn list_cards(&self, merchant_id: Option<&str>) -> Result<Vec<CommerceCardRow>, Self::Error>;

    /// 原子核销：校验卡为 `active` 且与订单同商户，写核销记录并把卡置为
    /// `redeemed`；返回卡面金额。卡不存在/状态不对/跨商户均返回错误。
    fn redeem_card(
        &self,
        card_id: &str,
        order_id: &str,
        redeem_id: &str,
        at_ms: i64,
    ) -> Result<i64, Self::Error>;

    // -- 退款 ---------------------------------------------------------------

    /// 按幂等键取退款单；不存在返回 `None`（数据库损坏必须冒泡，不能静默当新申请）。
    fn refund_by_idem(&self, idem: &str) -> Result<Option<CommerceRefundRow>, Self::Error>;

    /// 订单已占用退款额度：`state IN ('pending','partially_approved','processing','approved')`
    /// 的退款金额合计（与 SQLite `ensure_refund_capacity` 同口径）。
    fn refund_capacity_used(&self, order_id: &str) -> Result<i64, Self::Error>;

    fn insert_refund(&self, refund: &CommerceRefundRow) -> Result<(), Self::Error>;

    /// 原子申请退款（幂等 + 容量 + 插入一体）。
    ///
    /// * 幂等键 `idem` 已存在：返回 `(既有退款单, true)`，不重复落库；
    /// * 否则在锁订单行（PG `FOR UPDATE` / SQLite 单写事务）后汇总在途退款，
    ///   累计超过订单金额返回容量错误，不写入；
    /// * 成功插入返回 `(新退款单, false)`。
    ///
    /// 并发同键只落一笔、并发异键不超发，由该方法的事务边界保证。
    fn request_refund(
        &self,
        refund: &CommerceRefundRow,
    ) -> Result<(CommerceRefundRow, bool), Self::Error>;
    fn get_refund(&self, id: &str) -> Result<Option<CommerceRefundRow>, Self::Error>;
    fn list_refunds(&self) -> Result<Vec<CommerceRefundRow>, Self::Error>;

    // -- 人工补账分录 -------------------------------------------------------

    /// 写入一张凭证的多条分录；`entry_no` 已存在则拒绝（分录不可改只能冲销）。
    fn insert_journal(
        &self,
        entry_no: &str,
        memo: &str,
        source: &str,
        created_by: &str,
        lines: &[CommerceJournalLine],
        now_ms: i64,
    ) -> Result<Vec<CommerceJournalEntryRow>, Self::Error>;

    fn list_journal(&self) -> Result<Vec<CommerceJournalEntryRow>, Self::Error>;

    // -- 对账差异 -----------------------------------------------------------

    /// 导入差异；同一 `(batch, external_no)` 已存在时返回 `false`（不重复入）。
    fn import_recon_diff(&self, diff: &CommerceReconDiffRow) -> Result<bool, Self::Error>;
    fn list_recon_diffs(
        &self,
        batch: Option<&str>,
    ) -> Result<Vec<CommerceReconDiffRow>, Self::Error>;
    fn get_recon_diff(&self, id: &str) -> Result<Option<CommerceReconDiffRow>, Self::Error>;

    /// 处理差异：仅 `open` 可处理，写入 decision/note/resolved_by/resolved_at。
    fn resolve_recon_diff(
        &self,
        id: &str,
        decision: &str,
        note: &str,
        actor: &str,
        now_ms: i64,
    ) -> Result<(), Self::Error>;
}
