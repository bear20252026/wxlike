//! 商户资金服务的职责子模块（由 `commerce/service.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl CommerceService {
    // -- 商户与商品 ---------------------------------------------------------

    pub fn open_merchant(&self, id: &str, name: &str, payout: &str) -> Result<Merchant> {
        let id = crate::target::check_target(id)?;
        if name.trim().is_empty() {
            return Err(AdminError::bad_input("商户名不能为空"));
        }
        let merchant = Merchant {
            id: id.clone(),
            name: name.trim().to_string(),
            state: "active".into(),
            payout_masked: mask_payout(payout),
            created_at: now_ms(),
        };
        self.store.lock().execute(
            "INSERT INTO g14_merchant (id, name, state, payout_masked, created_at) \
             VALUES (?1,?2,?3,?4,?5)",
            params![
                merchant.id,
                merchant.name,
                merchant.state,
                merchant.payout_masked,
                merchant.created_at
            ],
        )?;
        Ok(merchant)
    }

    pub fn merchants(&self) -> Result<Vec<Merchant>> {
        let conn = self.store.lock();
        let mut stmt = conn.prepare(
            "SELECT id, name, state, payout_masked, created_at FROM g14_merchant ORDER BY created_at",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(Merchant {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    state: r.get(2)?,
                    payout_masked: r.get(3)?,
                    created_at: r.get(4)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 订单投影写入。真实来源是导入/对账作业；这里只落运营投影，不改账本。
    pub fn ingest_order(&self, order: &Order) -> Result<()> {
        crate::target::check_target(&order.id)?;
        self.store.lock().execute(
            "INSERT INTO g14_order (id, merchant_id, internal_no, external_no, amount_cents, \
             currency, state, created_at) VALUES (?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                order.id,
                order.merchant_id,
                order.internal_no,
                order.external_no,
                order.amount_cents,
                order.currency,
                order.state,
                order.created_at
            ],
        )?;
        Ok(())
    }

    pub fn orders(&self, scope: &MerchantScope, filter: &OrderFilter) -> Result<Paged<Order>> {
        let limit = page_limit(filter.limit);
        let offset = filter.offset.unwrap_or(0).max(0);
        let mut clause = Clause::new();
        match scope {
            MerchantScope::All => {}
            MerchantScope::Only(id) => {
                // 商户隔离在 SQL 层：不是查完再过滤，避免分页数与总数对不上
                clause.add(" merchant_id = ?", Bind::Text(id.clone()));
            }
        }
        if let Some(m) = &filter.merchant_id {
            clause.add(" merchant_id = ?", Bind::Text(m.clone()));
        }
        if let Some(s) = &filter.state {
            clause.add(" state = ?", Bind::Text(s.clone()));
        }
        let conn = self.store.lock();
        Paged::query(
            &conn,
            &mut clause,
            "g14_order",
            "id, merchant_id, internal_no, external_no, amount_cents, currency, state, \
             created_at",
            " ORDER BY created_at DESC",
            limit,
            offset,
            row_to_order,
        )
    }

    /// 单笔订单。越权 = NotFound（不给 403，避免探测他人订单是否存在）。
    pub fn order(&self, scope: &MerchantScope, id: &str) -> Result<Option<Order>> {
        crate::target::check_target(id)?;
        let conn = self.store.lock();
        let row = conn
            .query_row(
                "SELECT id, merchant_id, internal_no, external_no, amount_cents, currency, state, \
                 created_at FROM g14_order WHERE id = ?1",
                [id],
                row_to_order,
            )
            .ok();
        Ok(row.filter(|o| scope.allows(&o.merchant_id)))
    }

    pub fn issue_card(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        merchant_id: &str,
        title: &str,
        face_value_cents: i64,
    ) -> Result<Card> {
        auth::require(role, Resource::Merchant, Action::Write)?;
        let merchant_id = crate::target::check_target(merchant_id)?;
        if face_value_cents <= 0 {
            return Err(AdminError::bad_input("卡券面额必须为正（单位：分）"));
        }
        let card = Card {
            id: format!("card_{}", wxlike_platform::random_hex(6)),
            merchant_id,
            title: title.trim().to_string(),
            face_value_cents,
            state: "active".into(),
            issued_at: now_ms(),
        };
        self.store.lock().execute(
            "INSERT INTO g14_card (id, merchant_id, title, face_value_cents, state, issued_at) \
             VALUES (?1,?2,?3,?4,?5,?6)",
            params![
                card.id,
                card.merchant_id,
                card.title,
                card.face_value_cents,
                card.state,
                card.issued_at
            ],
        )?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.issue_card",
                "card",
                &card.id,
            )
            .reason("发行卡券")
            .trace(trace)
            .after(serde_json::json!({
                "merchant_id": card.merchant_id,
                "face_value_cents": card.face_value_cents,
            })),
        )?;
        Ok(card)
    }

    /// 核销记录。同一张卡只能核销一次（`card_id` 有唯一约束由业务保证，
    /// 这里先查后插并在同一条语句里判状态）。
    pub fn redeem_card(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        card_id: &str,
        order_id: &str,
    ) -> Result<i64> {
        auth::require(role, Resource::Merchant, Action::Write)?;
        let card_id = crate::target::check_target(card_id)?;
        let order_id = crate::target::check_target(order_id)?;
        let conn = self.store.lock();
        let face = redeem_value(&conn, &card_id, &order_id)?;
        conn.execute(
            "INSERT INTO g14_card_redeem (id, card_id, order_id, amount_cents, at_ms) \
             VALUES (?1,?2,?3,?4,?5)",
            params![
                format!("rdm_{}", wxlike_platform::random_hex(6)),
                card_id,
                order_id,
                face,
                now_ms()
            ],
        )?;
        conn.execute(
            "UPDATE g14_card SET state = 'redeemed' WHERE id = ?1",
            [&card_id],
        )?;
        drop(conn);
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "commerce.redeem_card",
                "card",
                &card_id,
            )
            .reason("核销卡券")
            .trace(trace)
            .after(serde_json::json!({"order_id": order_id, "amount_cents": face})),
        )?;
        Ok(face)
    }

    pub fn cards(&self, merchant_id: Option<&str>) -> Result<Vec<Card>> {
        let conn = self.store.lock();
        let (sql, args): (&str, Vec<Box<dyn wxlike_sqlstore::ToSql>>) = match merchant_id {
            Some(id) => (
                "SELECT id, merchant_id, title, face_value_cents, state, issued_at FROM g14_card \
                 WHERE merchant_id = ?1 ORDER BY issued_at DESC",
                vec![Box::new(id.to_string()) as Box<dyn wxlike_sqlstore::ToSql>],
            ),
            None => (
                "SELECT id, merchant_id, title, face_value_cents, state, issued_at FROM g14_card \
                 ORDER BY issued_at DESC",
                Vec::<Box<dyn wxlike_sqlstore::ToSql>>::new(),
            ),
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(wxlike_sqlstore::params_from_iter(args), |r| {
                Ok(Card {
                    id: r.get(0)?,
                    merchant_id: r.get(1)?,
                    title: r.get(2)?,
                    face_value_cents: r.get(3)?,
                    state: r.get(4)?,
                    issued_at: r.get(5)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }
}
