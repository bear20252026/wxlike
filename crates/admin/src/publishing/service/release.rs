//! 小程序发行（#683 R2：状态/命令回执全部落 wxlike-publishing 域原生 async 仓储）。
use super::*;
use crate::publishing::helpers::{required_reason, to_release};

struct RevokeFinishInput<'a> {
    actor: &'a str,
    role: Role,
    trace: &'a str,
    release_id: &'a str,
    reason: &'a str,
    state: &'a ReleaseState,
    reference: &'a str,
}

impl PublishingService {
    pub async fn create_release(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        app_id: &str,
        version: &str,
        idem: &str,
    ) -> Result<Release> {
        self.create_release_with_manifest(
            actor,
            role,
            trace,
            app_id,
            version,
            idem,
            crate::publishing::ReleaseManifest::default(),
        )
        .await
    }

    pub async fn create_release_with_manifest(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        app_id: &str,
        version: &str,
        idem: &str,
        manifest: crate::publishing::ReleaseManifest,
    ) -> Result<Release> {
        auth::require(role, Resource::MiniApp, Action::Write)?;
        let app_id = crate::target::check_target(app_id)?;
        let version = crate::target::check_target(version)?;
        if idem.trim().is_empty() {
            return Err(AdminError::bad_input("建版本必须有幂等键 idem"));
        }
        if let Some(existing) = self.domain.release_by_idem(idem).await? {
            return Ok(to_release(existing));
        }
        if let Some(existing) = self.domain.release_by_version(&app_id, &version).await? {
            return Ok(to_release(existing));
        }
        let now = now_ms();
        if let Some(name) = manifest.name.as_deref().map(str::trim) {
            if name.is_empty() {
                return Err(AdminError::bad_input("小程序名称不能为空"));
            }
            let record = wxlike_publishing::MiniAppRecord {
                app_id: app_id.clone(),
                name: name.to_string(),
                icon: manifest.icon.filter(|v| !v.trim().is_empty()),
                description: manifest.description.filter(|v| !v.trim().is_empty()),
                origins: manifest.origins.clone(),
                updated_by: actor.to_string(),
                updated_at: now,
            };
            self.domain.upsert_mini_app(&record).await?;
        }
        let record = wxlike_publishing::ReleaseRecord {
            id: format!("rel_{}", wxlike_platform::random_hex(8)),
            app_id: app_id.clone(),
            version: version.clone(),
            state: ReleaseState::Draft.as_str().to_string(),
            signed_by: None,
            published_by: None,
            signature_digest: String::new(),
            manifest_digest: manifest.manifest_digest,
            package_url: manifest.package_url,
            created_at: now,
            updated_at: now,
        };
        self.domain.insert_release(&record, idem).await?;
        let release = to_release(
            self.domain
                .release(&record.id)
                .await?
                .ok_or(AdminError::NotFound)?,
        );
        self.audit_append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.create_release",
                "mini_release",
                &release.id,
            )
            .reason("建小程序版本")
            .trace(trace)
            .after(serde_json::json!({"app_id": release.app_id, "version": release.version})),
        )
        .await?;
        Ok(release)
    }

    pub async fn sign(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
    ) -> Result<Release> {
        let (release, state) = self.sign_prepare(actor, role, release_id).await?;
        let idempotency_key = format!("mini:{}:{}:sign", release.app_id, release.version);
        if !self
            .transition_release(release_id, "draft", "signing")
            .await?
        {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，请刷新后重试",
            ));
        }
        let signature = match self
            .port
            .sign_package(actor, &release.app_id, &release.version, &idempotency_key)
            .await
        {
            Ok(signature) => signature,
            Err(err) => {
                let _ = self
                    .transition_release(release_id, "signing", "draft")
                    .await;
                return Err(err);
            }
        };
        self.sign_finish(actor, role, trace, release_id, &state, &signature)
            .await
    }

    pub(in crate::publishing) async fn transition_release(
        &self,
        release_id: &str,
        from: &str,
        to: &str,
    ) -> Result<bool> {
        Ok(self
            .domain
            .transition_release(release_id, from, to, now_ms())
            .await?)
    }

    async fn sign_prepare(
        &self,
        actor: &str,
        role: Role,
        release_id: &str,
    ) -> Result<(Release, ReleaseState)> {
        auth::require(role, Resource::MiniApp, Action::SignPackage)?;
        self.require_stepup(actor, Action::SignPackage).await?;
        let release = self
            .release(release_id)
            .await?
            .ok_or(AdminError::NotFound)?;
        let state = ReleaseState::parse(&release.state)
            .ok_or_else(|| AdminError::bad_input("库里的发行状态认不出"))?;
        if state != ReleaseState::Draft {
            return Err(AdminError::bad_input(format!(
                "只有 draft 能签名，当前是 {}",
                state.as_str()
            )));
        }
        Ok((release, state))
    }

    async fn sign_finish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        state: &ReleaseState,
        signature: &str,
    ) -> Result<Release> {
        if !self
            .domain
            .finish_sign(release_id, actor, signature, now_ms())
            .await?
        {
            return Err(AdminError::bad_input("签名预占状态已变化，签名结果未落库"));
        }
        let updated = self
            .release(release_id)
            .await?
            .ok_or(AdminError::NotFound)?;
        self.audit_append(
            Draft::new(actor, role.as_str(), "mini.sign", "mini_release", release_id)
                .reason("签名小程序包")
                .trace(trace)
                .before(serde_json::json!({"state": state.as_str()}))
                .after(serde_json::json!({"state": ReleaseState::Signed.as_str(), "signature_digest": updated.signature_digest})),
        )
        .await?;
        Ok(updated)
    }

    pub async fn publish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
    ) -> Result<Release> {
        let prepared = self.publish_prepare(role, release_id).await?;
        let (release, state, signature) = match prepared {
            PublishPrep::Done(release) => return Ok(release),
            PublishPrep::Proceed {
                release,
                state,
                signature,
            } => (release, state, signature),
        };
        let idempotency_key = format!("mini:{}:{}:publish", release.app_id, release.version);
        if !self
            .transition_release(release_id, "signed", "publishing")
            .await?
        {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，请刷新后重试",
            ));
        }
        let reference = match self
            .port
            .publish_release(
                actor,
                &release.app_id,
                &release.version,
                &signature,
                &idempotency_key,
            )
            .await
        {
            Ok(reference) => reference,
            Err(err) => {
                let _ = self
                    .transition_release(release_id, "publishing", "signed")
                    .await;
                return Err(err);
            }
        };
        self.publish_finish(actor, role, trace, release_id, &state, &reference)
            .await
    }

    async fn publish_prepare(&self, role: Role, release_id: &str) -> Result<PublishPrep> {
        auth::require(role, Resource::MiniApp, Action::Write)?;
        let release = self
            .release(release_id)
            .await?
            .ok_or(AdminError::NotFound)?;
        let state = ReleaseState::parse(&release.state)
            .ok_or_else(|| AdminError::bad_input("库里的发行状态认不出"))?;
        if state == ReleaseState::Published {
            return Ok(PublishPrep::Done(release));
        }
        if state != ReleaseState::Signed {
            return Err(AdminError::bad_input(format!(
                "只有 signed 能发布（当前 {}）：先由 publisher 角色签名",
                state.as_str()
            )));
        }
        let signature = self
            .signature_of(release_id)
            .await?
            .ok_or_else(|| AdminError::bad_input("这条发行没有签名记录，先重新签名"))?;
        Ok(PublishPrep::Proceed {
            release,
            state,
            signature,
        })
    }

    async fn publish_finish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        state: &ReleaseState,
        reference: &str,
    ) -> Result<Release> {
        if !self
            .domain
            .finish_publish(release_id, actor, now_ms())
            .await?
        {
            return Err(AdminError::bad_input("发布预占状态已变化，发布结果未落库"));
        }
        let updated = self
            .release(release_id)
            .await?
            .ok_or(AdminError::NotFound)?;
        self.audit_append(
            Draft::new(actor, role.as_str(), "mini.publish", "mini_release", release_id)
                .reason("发布小程序版本")
                .trace(trace)
                .before(serde_json::json!({"state": state.as_str()}))
                .after(serde_json::json!({"state": ReleaseState::Published.as_str(), "upstream": reference})),
        )
        .await?;
        Ok(updated)
    }

    pub async fn revoke(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        reason: &str,
    ) -> Result<Release> {
        let (release, state, reason) = self.revoke_prepare(actor, role, release_id, reason).await?;
        let idempotency_key = format!("mini:{}:{}:revoke", release.app_id, release.version);
        if !self
            .transition_release(release_id, "published", "revoking")
            .await?
        {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，请刷新后重试",
            ));
        }
        let reference = match self
            .port
            .revoke_release(
                actor,
                &release.app_id,
                &release.version,
                &reason,
                &idempotency_key,
            )
            .await
        {
            Ok(reference) => reference,
            Err(err) => {
                let _ = self
                    .transition_release(release_id, "revoking", "published")
                    .await;
                return Err(err);
            }
        };
        self.revoke_finish(&RevokeFinishInput {
            actor,
            role,
            trace,
            release_id,
            reason: &reason,
            state: &state,
            reference: &reference,
        })
        .await
    }

    async fn revoke_prepare(
        &self,
        actor: &str,
        role: Role,
        release_id: &str,
        reason: &str,
    ) -> Result<(Release, ReleaseState, String)> {
        auth::require(role, Resource::MiniApp, Action::Destructive)?;
        self.require_stepup(actor, Action::Destructive).await?;
        let reason = required_reason(reason)?;
        let release = self
            .release(release_id)
            .await?
            .ok_or(AdminError::NotFound)?;
        let state = ReleaseState::parse(&release.state)
            .ok_or_else(|| AdminError::bad_input("库里的发行状态认不出"))?;
        if state != ReleaseState::Published {
            return Err(AdminError::bad_input(format!(
                "只有已发布版本能撤回（当前 {}）",
                state.as_str()
            )));
        }
        Ok((release, state, reason))
    }

    async fn revoke_finish(&self, input: &RevokeFinishInput<'_>) -> Result<Release> {
        let RevokeFinishInput {
            actor,
            role,
            trace,
            release_id,
            reason,
            state,
            reference,
        } = *input;
        if !self.domain.finish_revoke(release_id, now_ms()).await? {
            return Err(AdminError::bad_input("撤回预占状态已变化，撤回结果未落库"));
        }
        let updated = self
            .release(release_id)
            .await?
            .ok_or(AdminError::NotFound)?;
        self.audit_append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.revoke",
                "mini_release",
                release_id,
            )
            .reason(reason)
            .trace(trace)
            .before(serde_json::json!({"state": state.as_str()}))
            .after(
                serde_json::json!({"state": ReleaseState::Revoked.as_str(), "upstream": reference}),
            ),
        )
        .await?;
        Ok(updated)
    }

    pub async fn reconcile_release(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
    ) -> Result<Release> {
        auth::require(role, Resource::MiniApp, Action::Write)?;
        let release = self
            .release(release_id)
            .await?
            .ok_or(AdminError::NotFound)?;
        let (from, to) = match ReleaseState::parse(&release.state) {
            Some(ReleaseState::Signing) => ("signing", "draft"),
            Some(ReleaseState::Publishing) => ("publishing", "signed"),
            Some(ReleaseState::Revoking) => ("revoking", "published"),
            _ => return Ok(release),
        };
        if !self
            .domain
            .transition_release(release_id, from, to, now_ms())
            .await?
        {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，reconcile 未生效",
            ));
        }
        let after = self
            .release(release_id)
            .await?
            .ok_or(AdminError::NotFound)?;
        self.audit_append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.reconcile",
                "mini_release",
                release_id,
            )
            .reason("回收中断的发行预占状态")
            .trace(trace)
            .before(serde_json::json!({"state": from}))
            .after(serde_json::json!({"state": to})),
        )
        .await?;
        Ok(after)
    }

    async fn signature_of(&self, id: &str) -> Result<Option<String>> {
        Ok(self.domain.signature_of(id).await?)
    }

    pub async fn release(&self, id: &str) -> Result<Option<Release>> {
        crate::target::check_target(id)?;
        Ok(self.domain.release(id).await?.map(to_release))
    }

    pub async fn releases(&self, app_id: Option<&str>) -> Result<Vec<Release>> {
        Ok(self
            .domain
            .releases(app_id)
            .await?
            .into_iter()
            .map(to_release)
            .collect())
    }
}
