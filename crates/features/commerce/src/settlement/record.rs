//! 充值单（`commerce_topups`）与退款单（`commerce_refunds`）共用的持久化行映射。
//!
//! 两张表的列名一致（`id, actor_id, intent_id, amount_minor, currency, status,
//! provider_ref, created_at, updated_at`），仅两条 `SELECT` 里 `actor_id` 与
//! `intent_id` 的先后顺序不同。这里统一**按列名**读取，避免位置顺序耦合，也让
//! 充值/退款两条路径共用同一份行结构与扫描逻辑，不再各抄一遍 `r.get(n)`。
//!
//! 注意：幂等摘要（`store::digest_hex`）的字段顺序在充值与退款之间**刻意不同**
//! （退款 `[intent, actor, amount, currency]`、充值 `[actor, amount, currency, intent]`），
//! 那是各自既有幂等键的一部分，**不要**在本模块统一顺序；本模块只负责行读取与
//! 通用金额转换。

use rusqlite::Row;

use wxlike_ledger::{Currency, Money};

use crate::error::Result;

/// 充值/退款单的原始数据库行（字段类型两表完全一致）。
pub(super) struct SettlementRow {
    pub id: String,
    pub actor_id: String,
    pub intent_id: String,
    pub amount_minor: i64,
    pub currency: String,
    pub status: String,
    pub provider_ref: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
}

/// 按列名扫描一行充值/退款记录；列顺序由调用方的 `SELECT` 决定，与本函数无关。
pub(super) fn scan_settlement_row(r: &Row<'_>) -> rusqlite::Result<SettlementRow> {
    Ok(SettlementRow {
        id: r.get("id")?,
        actor_id: r.get("actor_id")?,
        intent_id: r.get("intent_id")?,
        amount_minor: r.get("amount_minor")?,
        currency: r.get("currency")?,
        status: r.get("status")?,
        provider_ref: r.get("provider_ref")?,
        created_at: r.get("created_at")?,
        updated_at: r.get("updated_at")?,
    })
}

/// 把行内的最小币种金额与币种代码转换成 [`Money`]（充值/退款共用）。
pub(super) fn money_from_row(row: &SettlementRow) -> Result<Money> {
    Ok(Money::from_minor(
        row.amount_minor,
        Currency::parse(&row.currency)?,
    ))
}
