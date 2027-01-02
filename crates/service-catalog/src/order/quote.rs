//! 报价：向供应商实时询价、落 TTL 报价单，并做目录可用性校验。

use std::sync::Arc;

use serde_json::Value;

use super::{require_card_available, OrderService};
use crate::catalog::ServiceCard;
use crate::error::{Result, ServiceError, ServiceErrorCode as Code};
use crate::ids::new_id;
use crate::provider::{map_provider_error, Availability, QuoteContext, ServiceProvider};
use crate::quote::Quote;

impl OrderService {
    pub async fn quote(
        &self,
        session: &str,
        service_id: &str,
        quantity: u32,
        params: Value,
    ) -> Result<Quote> {
        let actor = self.actor(session).await?;
        if quantity == 0 || quantity > self.config.max_quantity {
            return Err(ServiceError::new(Code::InvalidArgument, "quantity"));
        }
        let card = if let Some((directory, region)) = &self.directory {
            let entry = directory
                .resolve_service(service_id, region)
                .await?
                .ok_or_else(|| ServiceError::new(Code::NotFound, "service not found"))?;
            if !entry.regions.is_empty() && !entry.regions.iter().any(|r| r == region) {
                return Err(ServiceError::new(
                    Code::BlockedExternal,
                    "region unavailable",
                ));
            }
            // 发布域服务配置只登记目录元数据与 key_ref，不含可执行的供应商凭据/类型；
            // 真实 provider 未接入前必须诚实阻塞（即使 provider 列表非空也没有匹配配置）。
            return Err(ServiceError::new(
                Code::BlockedExternal,
                "no provider configured",
            ));
        } else {
            self.catalog.get(service_id)?
        };
        require_card_available(&self.catalog, &card)?;
        let provider = self.require_provider(&card)?;
        let availability = provider
            .availability(&QuoteContext {
                actor: &actor,
                card: &card,
                params: &params,
            })
            .await
            .map_err(|err| map_provider_error(provider.id(), err))?;
        let quote = self.build_quote(actor, provider.id(), card, quantity, params, availability)?;
        self.store.insert_quote(&quote).await?;
        Ok(quote)
    }

    pub async fn get_quote(&self, session: &str, quote_id: &str) -> Result<Quote> {
        let actor = self.actor(session).await?;
        let quote = self.store.get_quote(quote_id).await?;
        if quote.actor != actor {
            return Err(ServiceError::new(Code::NotFound, "quote not found"));
        }
        Ok(quote)
    }

    pub(super) fn require_provider(&self, card: &ServiceCard) -> Result<&Arc<dyn ServiceProvider>> {
        let provider = self
            .providers
            .iter()
            .find(|candidate| candidate.id() == card.provider && candidate.supports(card.kind))
            .ok_or_else(|| ServiceError::new(Code::BlockedExternal, "no provider configured"))?;
        let authorized = provider
            .sandbox_evidence()
            .is_some_and(|evidence| evidence.is_usable());
        if !authorized {
            return Err(ServiceError::new(
                Code::BlockedExternal,
                format!("{}: sandbox evidence missing", provider.id()),
            ));
        }
        Ok(provider)
    }

    fn build_quote(
        &self,
        actor: String,
        provider: &str,
        card: ServiceCard,
        quantity: u32,
        params: Value,
        availability: Availability,
    ) -> Result<Quote> {
        let now = self.clock.now_ms();
        if !availability.available {
            return Err(ServiceError::new(Code::Conflict, "service unavailable"));
        }
        if availability.amount_minor <= 0 || availability.currency != card.currency {
            return Err(ServiceError::new(
                Code::Internal,
                "provider quoted invalid price",
            ));
        }
        if availability.terms_version.is_empty() || availability.valid_until_ms <= now {
            return Err(ServiceError::new(
                Code::DependencyUnavailable,
                "offer expired",
            ));
        }
        let amount_minor = availability
            .amount_minor
            .checked_mul(i64::from(quantity))
            .ok_or_else(|| ServiceError::new(Code::InvalidArgument, "amount overflow"))?;
        Ok(Quote {
            quote_id: new_id("q"),
            actor,
            service_id: card.service_id,
            kind: card.kind,
            provider: provider.to_owned(),
            region: card.region,
            params,
            quantity,
            amount_minor,
            currency: card.currency,
            terms_version: availability.terms_version,
            card_revision: card.revision,
            created_at_ms: now,
            expires_at_ms: now + self.config.quote_ttl_ms.max(1),
        })
    }
}
