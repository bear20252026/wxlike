//! 发布审核服务的职责子模块（由 `publishing/service.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

impl PublishingService {
    // -- 服务卡片 -----------------------------------------------------------

    pub fn services(&self) -> Result<Vec<ServiceConfig>> {
        let conn = self.store.lock();
        let mut stmt = conn.prepare(
            "SELECT service_id, title, category, regions, enabled, key_ref, version, updated_at, \
             updated_by FROM g14_service_config ORDER BY category, title",
        )?;
        let rows = stmt
            .query_map([], row_to_service)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    pub fn service(&self, id: &str) -> Result<Option<ServiceConfig>> {
        crate::target::check_target(id)?;
        let conn = self.store.lock();
        Ok(conn
            .query_row(
                "SELECT service_id, title, category, regions, enabled, key_ref, version, \
                 updated_at, updated_by FROM g14_service_config WHERE service_id = ?1",
                [id],
                row_to_service,
            )
            .ok())
    }

    /// 配置变更版本化：每次成功写入 `version + 1`，旧版本号进审计。
    pub fn upsert_service(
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
        let before = self.service(&id)?;
        let version = before.as_ref().map(|s| s.version + 1).unwrap_or(1);
        let now = now_ms();
        let regions = serde_json::to_string(&patch.regions)?;
        self.store.lock().execute(
            "INSERT INTO g14_service_config (service_id, title, category, regions, enabled, key_ref, \
             version, updated_at, updated_by) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9) \
             ON CONFLICT(service_id) DO UPDATE SET title = excluded.title, \
             category = excluded.category, regions = excluded.regions, enabled = excluded.enabled, \
             key_ref = excluded.key_ref, version = excluded.version, \
             updated_at = excluded.updated_at, updated_by = excluded.updated_by",
            params![
                id,
                patch.title.trim(),
                patch.category.trim(),
                regions,
                i64::from(patch.enabled),
                key_ref,
                version,
                now,
                actor
            ],
        )?;
        let after = self.service(&id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(actor, role.as_str(), "service.upsert", "service", &id)
                .reason("更新服务卡片配置")
                .trace(trace)
                .before(serde_json::json!({
                    "version": before.as_ref().map(|s| s.version),
                    "enabled": before.as_ref().map(|s| s.enabled),
                    "key_ref": before.as_ref().map(|s| s.key_ref.clone()),
                }))
                .after(serde_json::json!({
                    "version": after.version,
                    "enabled": after.enabled,
                    "key_ref": after.key_ref,
                })),
        )?;
        Ok(after)
    }
}
