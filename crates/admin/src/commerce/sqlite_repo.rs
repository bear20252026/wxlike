//! commerce 运营域的 SQLite 仓储（G00-04）。
//!
//! 实现端口 [`CommerceRepo`]，SQL 语义与既有 `commerce/helpers.rs` 逐条对齐：
//! 退款幂等先查 `idem`、容量只统计在途状态、卡券核销走状态条件更新、补账分录
//! `entry_no` 唯一且借贷平衡、对账差异 `(batch, external_no)` 去重。
//!
//! 该仓储是**增量**数据访问层：既有 `CommerceService` 仍走 `Store` + `helpers`，
//! 本文件不改动它们，因此既有 admin 测试零回归。

use wxlike_persistence::{
    CommerceCardRow, CommerceJournalEntryRow, CommerceJournalLine, CommerceMerchantRow,
    CommerceOrderRow, CommerceReconDiffRow, CommerceRefundRow, CommerceRepo,
};
use wxlike_sqlstore::{Connection, OptionalExtension};

use super::repo_error::CommerceRepoError;
use super::rules::{card_already_redeemed, card_order_mismatch, validate_journal_lines};

/// SQLite 实现，借用一条连接（parity 测试传临时文件库连接）。
pub struct SqliteCommerceRepo<'a> {
    conn: &'a Connection,
}

impl<'a> SqliteCommerceRepo<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self { conn }
    }
}

fn map_merchant(
    r: &wxlike_sqlstore::Row,
) -> std::result::Result<CommerceMerchantRow, wxlike_sqlstore::Error> {
    Ok(CommerceMerchantRow {
        id: r.get(0)?,
        name: r.get(1)?,
        state: r.get(2)?,
        payout_masked: r.get(3)?,
        created_at: r.get(4)?,
    })
}

fn map_order(
    r: &wxlike_sqlstore::Row,
) -> std::result::Result<CommerceOrderRow, wxlike_sqlstore::Error> {
    Ok(CommerceOrderRow {
        id: r.get(0)?,
        merchant_id: r.get(1)?,
        internal_no: r.get(2)?,
        external_no: r.get(3)?,
        amount_cents: r.get(4)?,
        currency: r.get(5)?,
        state: r.get(6)?,
        created_at: r.get(7)?,
    })
}

fn map_card(
    r: &wxlike_sqlstore::Row,
) -> std::result::Result<CommerceCardRow, wxlike_sqlstore::Error> {
    Ok(CommerceCardRow {
        id: r.get(0)?,
        merchant_id: r.get(1)?,
        title: r.get(2)?,
        face_value_cents: r.get(3)?,
        state: r.get(4)?,
        issued_at: r.get(5)?,
    })
}

fn map_refund(
    r: &wxlike_sqlstore::Row,
) -> std::result::Result<CommerceRefundRow, wxlike_sqlstore::Error> {
    Ok(CommerceRefundRow {
        id: r.get(0)?,
        order_id: r.get(1)?,
        amount_cents: r.get(2)?,
        state: r.get(3)?,
        reason: r.get(4)?,
        requested_by: r.get(5)?,
        approved_by: r.get(6)?,
        second_approver: r.get(7)?,
        idem: r.get(8)?,
        created_at: r.get(9)?,
        updated_at: r.get(10)?,
    })
}

fn map_journal(
    r: &wxlike_sqlstore::Row,
) -> std::result::Result<CommerceJournalEntryRow, wxlike_sqlstore::Error> {
    Ok(CommerceJournalEntryRow {
        id: r.get(0)?,
        entry_no: r.get(1)?,
        line_no: r.get(2)?,
        account: r.get(3)?,
        direction: r.get(4)?,
        amount_cents: r.get(5)?,
        memo: r.get(6)?,
        source: r.get(7)?,
        created_by: r.get(8)?,
        created_at: r.get(9)?,
    })
}

pub(super) fn map_recon(
    r: &wxlike_sqlstore::Row,
) -> std::result::Result<CommerceReconDiffRow, wxlike_sqlstore::Error> {
    Ok(CommerceReconDiffRow {
        id: r.get(0)?,
        batch: r.get(1)?,
        external_no: r.get(2)?,
        internal_no: r.get(3)?,
        kind: r.get(4)?,
        amount_delta_cents: r.get(5)?,
        state: r.get(6)?,
        note: r.get(7)?,
        resolved_by: r.get(8)?,
        resolved_at: r.get(9)?,
    })
}

const REFUND_CAPACITY_STATES: &str = "('pending','partially_approved','processing','approved')";

fn capacity_used_tx(
    tx: &wxlike_sqlstore::Transaction<'_>,
    order_id: &str,
) -> Result<i64, CommerceRepoError> {
    let used: i64 = tx.query_row(
        &format!(
            "SELECT COALESCE(SUM(amount_cents),0) FROM g14_refund
             WHERE order_id = ?1 AND state IN {REFUND_CAPACITY_STATES}"
        ),
        [order_id],
        |r| r.get(0),
    )?;
    Ok(used)
}

fn refund_by_idem_tx(
    tx: &wxlike_sqlstore::Transaction<'_>,
    idem: &str,
) -> Result<Option<CommerceRefundRow>, CommerceRepoError> {
    let row = tx
        .query_row(
            "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by,
                    second_approver, idem, created_at, updated_at
             FROM g14_refund WHERE idem = ?1",
            [idem],
            map_refund,
        )
        .optional()?;
    Ok(row)
}

const INSERT_REFUND_SQL: &str = "INSERT INTO g14_refund (id, order_id, amount_cents, state, reason, requested_by, approved_by, second_approver, idem, created_at, updated_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)";

fn insert_refund_tx(
    tx: &wxlike_sqlstore::Transaction<'_>,
    r: &CommerceRefundRow,
) -> Result<(), CommerceRepoError> {
    tx.execute(
        INSERT_REFUND_SQL,
        wxlike_sqlstore::params![
            r.id,
            r.order_id,
            r.amount_cents,
            r.state,
            r.reason,
            r.requested_by,
            r.approved_by,
            r.second_approver,
            r.idem,
            r.created_at,
            r.updated_at
        ],
    )?;
    Ok(())
}

fn redeem_card_tx(
    tx: &wxlike_sqlstore::Transaction<'_>,
    card_id: &str,
    order_id: &str,
    redeem_id: &str,
    at_ms: i64,
) -> Result<i64, CommerceRepoError> {
    let (merchant_id, face_cents) = load_active_redeem_card(tx, card_id)?;
    ensure_redeem_order_merchant(tx, order_id, &merchant_id)?;
    ensure_card_not_redeemed(tx, card_id, order_id)?;
    insert_card_redeem(tx, redeem_id, card_id, order_id, face_cents, at_ms)?;
    mark_card_redeemed(tx, card_id)?;
    Ok(face_cents)
}

fn load_active_redeem_card(
    tx: &wxlike_sqlstore::Transaction<'_>,
    card_id: &str,
) -> Result<(String, i64), CommerceRepoError> {
    let card = tx
        .query_row(
            "SELECT merchant_id, face_value_cents, state FROM g14_card WHERE id = ?1",
            [card_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?
        .ok_or(CommerceRepoError::NotFound)?;
    if card.2 != "active" {
        return Err(CommerceRepoError::business("card is not active"));
    }
    Ok((card.0, card.1))
}

fn ensure_redeem_order_merchant(
    tx: &wxlike_sqlstore::Transaction<'_>,
    order_id: &str,
    card_merchant: &str,
) -> Result<(), CommerceRepoError> {
    let order_merchant: String = tx
        .query_row(
            "SELECT merchant_id FROM g14_order WHERE id = ?1",
            [order_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or(CommerceRepoError::NotFound)?;
    if order_merchant != card_merchant {
        return Err(card_order_mismatch());
    }
    Ok(())
}

fn ensure_card_not_redeemed(
    tx: &wxlike_sqlstore::Transaction<'_>,
    card_id: &str,
    order_id: &str,
) -> Result<(), CommerceRepoError> {
    let already = tx
        .query_row(
            "SELECT 1 FROM g14_card_redeem WHERE card_id = ?1 AND order_id = ?2",
            wxlike_sqlstore::params![card_id, order_id],
            |_| Ok(()),
        )
        .optional()?;
    if already.is_some() {
        return Err(card_already_redeemed());
    }
    Ok(())
}

fn insert_card_redeem(
    tx: &wxlike_sqlstore::Transaction<'_>,
    redeem_id: &str,
    card_id: &str,
    order_id: &str,
    face_cents: i64,
    at_ms: i64,
) -> Result<(), CommerceRepoError> {
    tx.execute(
        "INSERT INTO g14_card_redeem(id, card_id, order_id, amount_cents, at_ms)
         VALUES (?1,?2,?3,?4,?5)",
        wxlike_sqlstore::params![redeem_id, card_id, order_id, face_cents, at_ms],
    )?;
    Ok(())
}

fn mark_card_redeemed(
    tx: &wxlike_sqlstore::Transaction<'_>,
    card_id: &str,
) -> Result<(), CommerceRepoError> {
    let affected = tx.execute(
        "UPDATE g14_card SET state = 'redeemed' WHERE id = ?1 AND state = 'active'",
        [card_id],
    )?;
    if affected != 1 {
        return Err(CommerceRepoError::conflict(
            "card state changed concurrently",
        ));
    }
    Ok(())
}

impl CommerceRepo for SqliteCommerceRepo<'_> {
    type Error = CommerceRepoError;

    fn insert_merchant(&self, m: &CommerceMerchantRow) -> Result<(), Self::Error> {
        self.conn.execute(
            "INSERT INTO g14_merchant(id, name, state, payout_masked, created_at)
             VALUES (?1,?2,?3,?4,?5)",
            wxlike_sqlstore::params![m.id, m.name, m.state, m.payout_masked, m.created_at],
        )?;
        Ok(())
    }

    fn list_merchants(&self) -> Result<Vec<CommerceMerchantRow>, Self::Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT id, name, state, payout_masked, created_at FROM g14_merchant ORDER BY created_at, id")?;
        let rows = stmt.query_map([], map_merchant)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, wxlike_sqlstore::Error>>()?)
    }

    fn insert_order(&self, o: &CommerceOrderRow) -> Result<(), Self::Error> {
        self.conn.execute(
            "INSERT INTO g14_order(id, merchant_id, internal_no, external_no, amount_cents, currency, state, created_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            wxlike_sqlstore::params![
                o.id, o.merchant_id, o.internal_no, o.external_no, o.amount_cents,
                o.currency, o.state, o.created_at
            ],
        )?;
        Ok(())
    }

    fn get_order(&self, id: &str) -> Result<Option<CommerceOrderRow>, Self::Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, merchant_id, internal_no, external_no, amount_cents, currency, state, created_at
                 FROM g14_order WHERE id = ?1",
                [id],
                map_order,
            )
            .optional()?)
    }

    fn list_orders(
        &self,
        merchant_id: Option<&str>,
        state: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Vec<CommerceOrderRow>, Self::Error> {
        let mut sql = String::from(
            "SELECT id, merchant_id, internal_no, external_no, amount_cents, currency, state, created_at
             FROM g14_order WHERE 1=1",
        );
        let mut params: Vec<Box<dyn wxlike_sqlstore::ToSql>> = Vec::new();
        if let Some(m) = merchant_id {
            sql.push_str(" AND merchant_id = ?");
            params.push(Box::new(m.to_string()));
        }
        if let Some(s) = state {
            sql.push_str(" AND state = ?");
            params.push(Box::new(s.to_string()));
        }
        sql.push_str(" ORDER BY created_at DESC, id DESC LIMIT ? OFFSET ?");
        params.push(Box::new(limit));
        params.push(Box::new(offset));
        let mut stmt = self.conn.prepare(&sql)?;
        let rows = stmt.query_map(wxlike_sqlstore::params_from_iter(params.iter()), map_order)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, wxlike_sqlstore::Error>>()?)
    }

    fn insert_card(&self, c: &CommerceCardRow) -> Result<(), Self::Error> {
        self.conn.execute(
            "INSERT INTO g14_card(id, merchant_id, title, face_value_cents, state, issued_at)
             VALUES (?1,?2,?3,?4,?5,?6)",
            wxlike_sqlstore::params![
                c.id,
                c.merchant_id,
                c.title,
                c.face_value_cents,
                c.state,
                c.issued_at
            ],
        )?;
        Ok(())
    }

    fn get_card(&self, id: &str) -> Result<Option<CommerceCardRow>, Self::Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, merchant_id, title, face_value_cents, state, issued_at
                 FROM g14_card WHERE id = ?1",
                [id],
                map_card,
            )
            .optional()?)
    }

    fn list_cards(&self, merchant_id: Option<&str>) -> Result<Vec<CommerceCardRow>, Self::Error> {
        let mut stmt = match merchant_id {
            Some(_) => self.conn.prepare(
                "SELECT id, merchant_id, title, face_value_cents, state, issued_at
                 FROM g14_card WHERE merchant_id = ?1 ORDER BY issued_at, id",
            )?,
            None => self.conn.prepare(
                "SELECT id, merchant_id, title, face_value_cents, state, issued_at
                 FROM g14_card ORDER BY issued_at, id",
            )?,
        };
        let rows = match merchant_id {
            Some(m) => stmt.query_map([m], map_card)?,
            None => stmt.query_map([], map_card)?,
        };
        Ok(rows.collect::<std::result::Result<Vec<_>, wxlike_sqlstore::Error>>()?)
    }

    fn redeem_card(
        &self,
        card_id: &str,
        order_id: &str,
        redeem_id: &str,
        at_ms: i64,
    ) -> Result<i64, Self::Error> {
        let tx = self.conn.unchecked_transaction()?;
        let face_cents = redeem_card_tx(&tx, card_id, order_id, redeem_id, at_ms)?;
        tx.commit()?;
        Ok(face_cents)
    }

    fn refund_by_idem(&self, idem: &str) -> Result<Option<CommerceRefundRow>, Self::Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by,
                        second_approver, idem, created_at, updated_at
                 FROM g14_refund WHERE idem = ?1",
                [idem],
                map_refund,
            )
            .optional()?)
    }

    fn refund_capacity_used(&self, order_id: &str) -> Result<i64, Self::Error> {
        Ok(self.conn.query_row(
            &format!(
                "SELECT COALESCE(SUM(amount_cents),0) FROM g14_refund
                 WHERE order_id = ?1 AND state IN {REFUND_CAPACITY_STATES}"
            ),
            [order_id],
            |r| r.get(0),
        )?)
    }

    fn insert_refund(&self, refund: &CommerceRefundRow) -> Result<(), Self::Error> {
        self.conn.execute(
            INSERT_REFUND_SQL,
            wxlike_sqlstore::params![
                refund.id,
                refund.order_id,
                refund.amount_cents,
                refund.state,
                refund.reason,
                refund.requested_by,
                refund.approved_by,
                refund.second_approver,
                refund.idem,
                refund.created_at,
                refund.updated_at
            ],
        )?;
        Ok(())
    }

    fn request_refund(
        &self,
        refund: &CommerceRefundRow,
    ) -> Result<(CommerceRefundRow, bool), Self::Error> {
        let tx = self.conn.unchecked_transaction()?;
        if let Some(existing) = refund_by_idem_tx(&tx, &refund.idem)? {
            tx.commit()?;
            return Ok((existing, true));
        }
        let order_amount: i64 = tx
            .query_row(
                "SELECT amount_cents FROM g14_order WHERE id = ?1",
                [&refund.order_id],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(CommerceRepoError::NotFound)?;
        if refund.amount_cents <= 0 {
            return Err(CommerceRepoError::business(
                "refund amount must be positive",
            ));
        }
        let used = capacity_used_tx(&tx, &refund.order_id)?;
        if used
            .checked_add(refund.amount_cents)
            .is_none_or(|total| total > order_amount)
        {
            return Err(CommerceRepoError::business("refund capacity exceeded"));
        }
        insert_refund_tx(&tx, refund)?;
        tx.commit()?;
        Ok((refund.clone(), false))
    }

    fn get_refund(&self, id: &str) -> Result<Option<CommerceRefundRow>, Self::Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by,
                        second_approver, idem, created_at, updated_at
                 FROM g14_refund WHERE id = ?1",
                [id],
                map_refund,
            )
            .optional()?)
    }

    fn list_refunds(&self) -> Result<Vec<CommerceRefundRow>, Self::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, order_id, amount_cents, state, reason, requested_by, approved_by,
                    second_approver, idem, created_at, updated_at
             FROM g14_refund ORDER BY created_at, id",
        )?;
        let rows = stmt.query_map([], map_refund)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, wxlike_sqlstore::Error>>()?)
    }

    fn insert_journal(
        &self,
        entry_no: &str,
        memo: &str,
        source: &str,
        created_by: &str,
        lines: &[CommerceJournalLine],
        now_ms: i64,
    ) -> Result<Vec<CommerceJournalEntryRow>, Self::Error> {
        validate_journal_lines(lines)?;
        let tx = self.conn.unchecked_transaction()?;
        let exists: Option<String> = tx
            .query_row(
                "SELECT entry_no FROM g14_journal WHERE entry_no = ?1 LIMIT 1",
                [entry_no],
                |r| r.get(0),
            )
            .optional()?;
        if exists.is_some() {
            return Err(CommerceRepoError::conflict(
                "journal entry_no already exists",
            ));
        }
        for (i, line) in lines.iter().enumerate() {
            let line_no = (i + 1) as i64;
            let id = format!("je_{entry_no}_{line_no}");
            tx.execute(
                "INSERT INTO g14_journal
                    (id, entry_no, line_no, account, direction, amount_cents, memo, source, created_by, created_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                wxlike_sqlstore::params![
                    id, entry_no, line_no, line.account, line.direction, line.amount_cents,
                    memo, source, created_by, now_ms
                ],
            )?;
        }
        let out = {
            let mut stmt = tx.prepare(
                "SELECT id, entry_no, line_no, account, direction, amount_cents, memo, source, created_by, created_at
                 FROM g14_journal WHERE entry_no = ?1 ORDER BY line_no",
            )?;
            let rows = stmt.query_map([entry_no], map_journal)?;
            rows.collect::<std::result::Result<Vec<_>, wxlike_sqlstore::Error>>()?
        };
        tx.commit()?;
        Ok(out)
    }

    fn list_journal(&self) -> Result<Vec<CommerceJournalEntryRow>, Self::Error> {
        let mut stmt = self.conn.prepare(
            "SELECT id, entry_no, line_no, account, direction, amount_cents, memo, source, created_by, created_at
             FROM g14_journal ORDER BY created_at, entry_no, line_no",
        )?;
        let rows = stmt.query_map([], map_journal)?;
        Ok(rows.collect::<std::result::Result<Vec<_>, wxlike_sqlstore::Error>>()?)
    }

    fn import_recon_diff(&self, d: &CommerceReconDiffRow) -> Result<bool, Self::Error> {
        let affected = self.conn.execute(
            "INSERT OR IGNORE INTO g14_recon_diff
                (id, batch, external_no, internal_no, kind, amount_delta_cents, state, note,
                 resolved_by, resolved_at)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
            wxlike_sqlstore::params![
                d.id,
                d.batch,
                d.external_no,
                d.internal_no,
                d.kind,
                d.amount_delta_cents,
                d.state,
                d.note,
                d.resolved_by,
                d.resolved_at
            ],
        )?;
        Ok(affected == 1)
    }

    fn list_recon_diffs(
        &self,
        batch: Option<&str>,
    ) -> Result<Vec<CommerceReconDiffRow>, Self::Error> {
        let mut stmt = match batch {
            Some(_) => self.conn.prepare(
                "SELECT id, batch, external_no, internal_no, kind, amount_delta_cents, state, note, resolved_by, resolved_at
                 FROM g14_recon_diff WHERE batch = ?1 ORDER BY id",
            )?,
            None => self.conn.prepare(
                "SELECT id, batch, external_no, internal_no, kind, amount_delta_cents, state, note, resolved_by, resolved_at
                 FROM g14_recon_diff ORDER BY id",
            )?,
        };
        let rows = match batch {
            Some(b) => stmt.query_map([b], map_recon)?,
            None => stmt.query_map([], map_recon)?,
        };
        Ok(rows.collect::<std::result::Result<Vec<_>, wxlike_sqlstore::Error>>()?)
    }

    fn get_recon_diff(&self, id: &str) -> Result<Option<CommerceReconDiffRow>, Self::Error> {
        Ok(self
            .conn
            .query_row(
                "SELECT id, batch, external_no, internal_no, kind, amount_delta_cents, state, note, resolved_by, resolved_at
                 FROM g14_recon_diff WHERE id = ?1",
                [id],
                map_recon,
            )
            .optional()?)
    }

    fn resolve_recon_diff(
        &self,
        id: &str,
        decision: &str,
        note: &str,
        actor: &str,
        now_ms: i64,
    ) -> Result<(), Self::Error> {
        let _ = decision;
        let tx = self.conn.unchecked_transaction()?;
        let diff = tx
            .query_row(
                "SELECT state FROM g14_recon_diff WHERE id = ?1",
                [id],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .ok_or(CommerceRepoError::NotFound)?;
        if diff != "open" {
            return Err(CommerceRepoError::business("recon diff already resolved"));
        }
        let affected = tx.execute(
            "UPDATE g14_recon_diff SET state = 'resolved', note = ?1, resolved_by = ?2, resolved_at = ?3
             WHERE id = ?4 AND state = 'open'",
            wxlike_sqlstore::params![note, actor, now_ms, id],
        )?;
        if affected != 1 {
            return Err(CommerceRepoError::conflict(
                "recon diff state changed concurrently",
            ));
        }
        tx.commit()?;
        Ok(())
    }
}
