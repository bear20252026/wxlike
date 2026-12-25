use std::sync::Arc;

use crate::audit::{AuditLog, Draft};
use crate::auth::Role;
use crate::auth::{self, Action, Resource, StepUp};
use crate::error::{AdminError, Result};
use crate::offload::offload;
use crate::read::{now_ms, paging, Paged};

use super::helpers::{required_reason, to_item};
use super::model::{rule_version_for, RULES};
use super::*;

#[derive(Clone)]
pub struct PublishingService {
    domain: Arc<wxlike_publishing::PublishingDomain>,
    audit: AuditLog,
    port: Arc<dyn ContentPort>,
    stepup: StepUp,
}

impl PublishingService {
    pub fn new(
        domain: Arc<wxlike_publishing::PublishingDomain>,
        audit: AuditLog,
        port: Arc<dyn ContentPort>,
        stepup: StepUp,
    ) -> Self {
        Self {
            domain,
            audit,
            port,
            stepup,
        }
    }

    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    pub async fn health_count(&self) -> Result<i64> {
        Ok(self.domain.items(None, None, 0, 0).await?.0)
    }

    /// 本地审计台账仍是同步 DB 锁：统一放进 blocking 池，async handler 不持锁。
    async fn audit_append(&self, draft: Draft) -> Result<()> {
        let audit = self.audit.clone();
        offload(move || audit.append(draft).map(|_| ())).await
    }

    async fn require_stepup(&self, actor: &str, action: Action) -> Result<()> {
        let stepup = self.stepup.clone();
        let actor = actor.to_string();
        offload(move || stepup.require(&actor, action)).await
    }

    pub fn domain(&self) -> &Arc<wxlike_publishing::PublishingDomain> {
        &self.domain
    }

    fn new_item(
        sub: &Submission,
        rule: &str,
        subject_id: String,
        actor: &str,
        now: i64,
    ) -> wxlike_publishing::ReviewItem {
        wxlike_publishing::ReviewItem {
            id: format!("rv_{}", wxlike_platform::random_hex(8)),
            kind: sub.kind.clone(),
            subject_id,
            version: sub.version.trim().to_string(),
            rule_version: rule.to_string(),
            state: ItemState::Pending.as_str().to_string(),
            submitted_by: actor.to_string(),
            decided_by: None,
            reason: String::new(),
            created_at: now,
            decided_at: None,
        }
    }

    pub async fn submit(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        sub: Submission,
    ) -> Result<Item> {
        auth::require(role, Resource::Content, Action::Write)?;
        let rule = rule_version_for(&sub.kind).ok_or_else(|| {
            AdminError::bad_input(format!(
                "未知审核类型 {:?}（只收 {}）",
                sub.kind,
                RULES.iter().map(|(k, _)| *k).collect::<Vec<_>>().join("/")
            ))
        })?;
        if sub.idem.trim().is_empty() {
            return Err(AdminError::bad_input("提交必须有幂等键 idem"));
        }
        let subject_id = crate::target::check_target(&sub.subject_id)?;
        if let Some(existing) = self.domain.item_by_idem(&sub.idem).await? {
            return Ok(to_item(existing));
        }
        let now = now_ms();
        let item = Self::new_item(&sub, rule, subject_id, actor, now);
        self.domain.insert_item(&item, &sub.idem).await?;
        let item = to_item(
            self.domain
                .item(&item.id)
                .await?
                .ok_or(AdminError::NotFound)?,
        );
        self.audit_append(
            Draft::new(actor, role.as_str(), "publish.submit", "review_item", &item.id)
                .reason("提交审核")
                .trace(trace)
                .after(serde_json::json!({"kind": item.kind, "subject_id": item.subject_id, "version": item.version, "rule_version": item.rule_version})),
        )
        .await?;
        Ok(item)
    }

    pub async fn queue(&self, filter: &QueueFilter) -> Result<Paged<Item>> {
        let (limit, offset) = paging(filter.limit, filter.offset);
        let state = filter.state.map(|s| s.as_str().to_string());
        let (total, rows) = self
            .domain
            .items(
                filter.kind.as_deref(),
                state.as_deref(),
                limit as usize,
                offset,
            )
            .await?;
        Ok(Paged {
            total,
            limit,
            offset,
            rows: rows.into_iter().map(to_item).collect(),
        })
    }

    pub async fn item(&self, id: &str) -> Result<Option<Item>> {
        crate::target::check_target(id)?;
        Ok(self.domain.item(id).await?.map(to_item))
    }
}

enum PublishPrep {
    Done(Release),
    Proceed {
        release: Release,
        state: ReleaseState,
        signature: String,
    },
}

// 职责子模块
mod catalog;
mod release;
mod review;
