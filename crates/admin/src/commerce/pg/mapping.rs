//! `PgCommerceRepo` 的行映射：PG `PgRow` → persistence 行结构。

use sqlx::Row;
use wxlike_persistence::{
    CommerceCardRow, CommerceJournalEntryRow, CommerceMerchantRow, CommerceOrderRow,
    CommerceReconDiffRow, CommerceRefundRow,
};

pub(super) fn merchant_from_row(r: &sqlx::postgres::PgRow) -> CommerceMerchantRow {
    CommerceMerchantRow {
        id: r.get(0),
        name: r.get(1),
        state: r.get(2),
        payout_masked: r.get(3),
        created_at: r.get(4),
    }
}

pub(super) fn order_from_row(r: &sqlx::postgres::PgRow) -> CommerceOrderRow {
    CommerceOrderRow {
        id: r.get(0),
        merchant_id: r.get(1),
        internal_no: r.get(2),
        external_no: r.get(3),
        amount_cents: r.get(4),
        currency: r.get(5),
        state: r.get(6),
        created_at: r.get(7),
    }
}

pub(super) fn card_from_row(r: &sqlx::postgres::PgRow) -> CommerceCardRow {
    CommerceCardRow {
        id: r.get(0),
        merchant_id: r.get(1),
        title: r.get(2),
        face_value_cents: r.get(3),
        state: r.get(4),
        issued_at: r.get(5),
    }
}

pub(super) fn refund_from_row(r: &sqlx::postgres::PgRow) -> CommerceRefundRow {
    CommerceRefundRow {
        id: r.get(0),
        order_id: r.get(1),
        amount_cents: r.get(2),
        state: r.get(3),
        reason: r.get(4),
        requested_by: r.get(5),
        approved_by: r.get(6),
        second_approver: r.get(7),
        idem: r.get(8),
        created_at: r.get(9),
        updated_at: r.get(10),
    }
}

pub(super) fn journal_from_row(r: &sqlx::postgres::PgRow) -> CommerceJournalEntryRow {
    CommerceJournalEntryRow {
        id: r.get(0),
        entry_no: r.get(1),
        line_no: r.get::<i64, _>(2),
        account: r.get(3),
        direction: r.get(4),
        amount_cents: r.get(5),
        memo: r.get(6),
        source: r.get(7),
        created_by: r.get(8),
        created_at: r.get(9),
    }
}

pub(super) fn recon_from_row(r: &sqlx::postgres::PgRow) -> CommerceReconDiffRow {
    CommerceReconDiffRow {
        id: r.get(0),
        batch: r.get(1),
        external_no: r.get(2),
        internal_no: r.get(3),
        kind: r.get(4),
        amount_delta_cents: r.get(5),
        state: r.get(6),
        note: r.get(7),
        resolved_by: r.get(8),
        resolved_at: r.get(9),
    }
}
