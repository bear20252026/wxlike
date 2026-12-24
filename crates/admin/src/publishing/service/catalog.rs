//! 服务卡片配置（#683 R2：表迁至 wxlike-publishing 域，运行时 /api/services 同步）。
use super::*;
use crate::publishing::helpers::to_service;
use crate::publishing::model::check_key_ref;

impl PublishingService {
    pub async fn services(&self) -> Result<Vec<ServiceConfig>> {
        Ok(self
            .domain
            .services()
            .await?
            .into_iter()
            .map(to_service)
            .collect())
    }

    pub async fn service(&self, id: &str) -> Result<Option<ServiceConfig>> {
        crate::target::check_target(id)?;
        Ok(self.domain.service(id).await?.map(to_service))
    }

    pub async fn upsert_service(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        patch: ServicePatch,
    ) -> Result<ServiceConfig> {
        auth::require(role, Resource::Service, Action::Write)?;
        let id = crate::target::check_target(id)?;
        if patch.title.trim().is_empty() || patch.category.trim().is_empty() {
            return Err(AdminError::bad_input("服务卡片必须有 title 与 category"));
        }
        let key_ref = check_key_ref(&patch.key_ref)?;
        let before = self.service(&id).await?;
        let version = before.as_ref().map(|s| s.version + 1).unwrap_or(1);
        let now = now_ms();
        let regions = serde_json::to_string(&patch.regions)?;
        self.domain
            .upsert_service(&wxlike_publishing::ServiceConfigInput {
                id: &id,
                title: patch.title.trim(),
                category: patch.category.trim(),
                regions: &regions,
                enabled: patch.enabled,
                key_ref: &key_ref,
                version,
                at: now,
                actor,
            })
            .await?;
        let after = self.service(&id).await?.ok_or(AdminError::NotFound)?;
        self.audit_append(
            Draft::new(actor, role.as_str(), "service.upsert", "service", &id)
                .reason("更新服务卡片配置")
                .trace(trace)
                .before(serde_json::json!({"version": before.as_ref().map(|s| s.version), "enabled": before.as_ref().map(|s| s.enabled), "key_ref": before.as_ref().map(|s| s.key_ref.clone())}))
                .after(serde_json::json!({"version": after.version, "enabled": after.enabled, "key_ref": after.key_ref})),
        )
        .await?;
        Ok(after)
    }
}
