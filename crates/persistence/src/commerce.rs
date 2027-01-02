//! 管理后台 commerce 运营域跨后端 DTO（G00-04 PG repository）。
//!
//! 纯数据结构，不依赖驱动；admin 商务面（商户/订单/卡券/退款/对账）在服务层
//! 委托 `wxlike-commerce` 公开域 API，这里只保留跨请求边界序列化所需的行视图。
//! 金额单位均为分（`i64`），时间为 Unix 毫秒。

use serde::Serialize;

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
