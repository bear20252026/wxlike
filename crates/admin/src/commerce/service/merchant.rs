//! 商户/订单/卡券：全部委托 wxlike-commerce 公开域 API（#683 R2）。
use super::*;
use crate::commerce::helpers::{domain, to_card, to_order};
use crate::commerce::model::mask_payout;
use wxlike_commerce::backoffice::OrderQuery;

impl CommerceService {
    pub async fn open_merchant(&self, id: &str, name: &str, payout: &str) -> Result<Merchant> {
        let id = crate::target::check_target(id)?;
        let m = domain(
            self.domain
                .open_merchant(&id, name, &mask_payout(payout))
                .await,
        )?;
        Ok(Merchant {
            id: m.id,
            name: m.name,
            state: m.state,
            payout_masked: m.payout_masked,
            created_at: m.created_at,
        })
    }

    pub async fn merchants(&self) -> Result<Vec<Merchant>> {
        Ok(domain(self.domain.merchants().await)?
            .into_iter()
            .map(|m| Merchant {
                id: m.id,
                name: m.name,
                state: m.state,
                payout_masked: m.payout_masked,
                created_at: m.created_at,
            })
            .collect())
    }

    pub async fn orders(
        &self,
        scope: &MerchantScope,
        filter: &OrderFilter,
    ) -> Result<Paged<Order>> {
        let limit = page_limit(filter.limit);
        let offset = filter.offset.unwrap_or(0).max(0);
        let scope_merchant = match scope {
            MerchantScope::All => None,
            MerchantScope::Only(id) => Some(id.clone()),
        };
        let page = domain(
            self.domain
                .merchant_orders(&OrderQuery {
                    scope_merchant,
                    merchant_id: filter.merchant_id.clone(),
                    state: filter.state.clone(),
                    limit: limit as usize,
                    offset,
                })
                .await,
        )?;
        Ok(Paged {
            total: page.total as i64,
            limit: page.limit as i64,
            offset: page.offset,
            rows: page.rows.into_iter().map(to_order).collect(),
        })
    }

    pub async fn order(&self, scope: &MerchantScope, id: &str) -> Result<Option<Order>> {
        let id = crate::target::check_target(id)?;
        let scope_merchant = match scope {
            MerchantScope::All => None,
            MerchantScope::Only(m) => Some(m.as_str()),
        };
        Ok(domain(self.domain.merchant_order(scope_merchant, &id).await)?.map(to_order))
    }

    pub async fn issue_card(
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
        let card = to_card(domain(
            self.domain
                .issue_merchant_card(&merchant_id, title, face_value_cents)
                .await,
        )?);
        self.audit.append(Draft::new(actor, role.as_str(), "commerce.issue_card", "card", &card.id)
            .reason("发行卡券").trace(trace)
            .after(serde_json::json!({"merchant_id": card.merchant_id, "face_value_cents": card.face_value_cents}))).await?;
        Ok(card)
    }

    pub async fn redeem_card(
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
        let face = domain(self.domain.merchant_cards(None).await)?
            .into_iter()
            .find(|c| c.id == card_id)
            .map(|c| c.face_value_cents)
            .unwrap_or(0);
        domain(self.domain.redeem_merchant_card(&card_id, &order_id).await)?;
        self.audit
            .append(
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
            )
            .await?;
        Ok(face)
    }

    pub async fn cards(&self, merchant_id: Option<&str>) -> Result<Vec<Card>> {
        Ok(domain(self.domain.merchant_cards(merchant_id).await)?
            .into_iter()
            .map(to_card)
            .collect())
    }
}
