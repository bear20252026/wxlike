//! 发布审核服务的职责子模块（由 `publishing/service.rs` 按职责拆分；行为与公开 API 不变）。
use super::*;

/// 撤回发布的同步后段（UPDATE + 审计）所需字段。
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
    // -- 小程序 -------------------------------------------------------------

    /// 建草稿（幂等）。
    pub fn create_release(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        app_id: &str,
        version: &str,
        idem: &str,
    ) -> Result<Release> {
        auth::require(role, Resource::MiniApp, Action::Write)?;
        let app_id = crate::target::check_target(app_id)?;
        let version = crate::target::check_target(version)?;
        if idem.trim().is_empty() {
            return Err(AdminError::bad_input("建版本必须有幂等键 idem"));
        }
        let conn = self.store.lock();
        if let Ok(existing) = self.release_by_idem(&conn, idem) {
            return Ok(existing);
        }
        if let Ok(existing) = self.release_by_version(&conn, &app_id, &version) {
            // 同版本已存在：返回它，让调用方看到"已存在"而不是报一个 500
            return Ok(existing);
        }
        let now = now_ms();
        let release = draft_release(app_id, version, now);
        insert_release(&conn, &release, idem, now)?;
        drop(conn);
        self.audit.append(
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
        )?;
        Ok(release)
    }

    /// 签名。审核岗没有这个权限——这是任务单点名的"审核角色不能签包"。
    ///
    /// ADR-28：前段（准入/状态）与后段（UPDATE+审计）进阻塞池，签名 await 留 async。
    pub async fn sign(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
    ) -> Result<Release> {
        let svc = self.clone();
        let (actor, trace, release_id) =
            (actor.to_string(), trace.to_string(), release_id.to_string());
        let (a, rid) = (actor.clone(), release_id.clone());
        let (release, state) = offload(move || svc.sign_prepare(&a, role, &rid)).await?;
        let idempotency_key = format!("mini:{}:{}:sign", release.app_id, release.version);
        // 先预占再调上游：两个并发 sign 只能有一个进入签名服务。
        let svc = self.clone();
        let (rid, from) = (release_id.clone(), ReleaseState::Draft.as_str());
        let reserved = offload(move || svc.transition_release(&rid, from, "signing")).await?;
        if !reserved {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，请刷新后重试",
            ));
        }
        let signature = match self
            .port
            .sign_package(&actor, &release.app_id, &release.version, &idempotency_key)
            .await
        {
            Ok(signature) => signature,
            Err(err) => {
                self.restore_release_transition(&release_id, "signing", "draft");
                return Err(err);
            }
        };
        let svc = self.clone();
        offload(move || svc.sign_finish(&actor, role, &trace, &release_id, &state, &signature))
            .await
    }

    /// 预占/推进发行状态。返回 false 表示状态已不是 `from`，调用方不能碰上游。
    pub(in crate::publishing) fn transition_release(
        &self,
        release_id: &str,
        from: &str,
        to: &str,
    ) -> Result<bool> {
        let now = now_ms();
        let updated = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, updated_at = ?3 \
             WHERE id = ?1 AND state = ?4",
            params![release_id, to, now, from],
        )?;
        Ok(updated == 1)
    }

    /// 上游明确失败时把预占状态退回，允许用同一幂等键重试。
    fn restore_release_transition(&self, release_id: &str, from: &str, to: &str) {
        let now = now_ms();
        let _ = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, updated_at = ?3 \
             WHERE id = ?1 AND state = ?4",
            params![release_id, to, now, from],
        );
    }

    /// [`Self::sign`] 的同步前段。整段在阻塞池里跑。
    fn sign_prepare(
        &self,
        actor: &str,
        role: Role,
        release_id: &str,
    ) -> Result<(Release, ReleaseState)> {
        auth::require(role, Resource::MiniApp, Action::SignPackage)?;
        self.stepup.require(actor, Action::SignPackage)?;
        let release = self.release(release_id)?.ok_or(AdminError::NotFound)?;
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

    /// [`Self::sign`] 的同步后段：UPDATE + 审计整段一个临界区。
    fn sign_finish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        state: &ReleaseState,
        signature: &str,
    ) -> Result<Release> {
        let now = now_ms();
        let updated_rows = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, signed_by = ?3, signature = ?4, updated_at = ?5 \
             WHERE id = ?1 AND state = 'signing'",
            params![
                release_id,
                ReleaseState::Signed.as_str(),
                actor,
                signature,
                now
            ],
        )?;
        if updated_rows != 1 {
            return Err(AdminError::bad_input("签名预占状态已变化，签名结果未落库"));
        }
        let updated = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.sign",
                "mini_release",
                release_id,
            )
            .reason("签名小程序包")
            .trace(trace)
            .before(serde_json::json!({"state": state.as_str()}))
            .after(serde_json::json!({
                "state": ReleaseState::Signed.as_str(),
                "signature_digest": updated.signature_digest,
            })),
        )?;
        Ok(updated)
    }

    /// 发布。失败不改状态，重试用同一个 release 即可——不会多出一个版本。
    ///
    /// ADR-28：前段（准入/状态/读签名）与后段（UPDATE+审计）进阻塞池，
    /// 发布 await 留 async。
    pub async fn publish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
    ) -> Result<Release> {
        let svc = self.clone();
        let (actor, trace, release_id) =
            (actor.to_string(), trace.to_string(), release_id.to_string());
        let rid = release_id.clone();
        let prepared = offload(move || svc.publish_prepare(role, &rid)).await?;
        let (release, state, signature) = match prepared {
            PublishPrep::Done(release) => return Ok(release),
            PublishPrep::Proceed {
                release,
                state,
                signature,
            } => (release, state, signature),
        };
        let idempotency_key = format!("mini:{}:{}:publish", release.app_id, release.version);
        let svc = self.clone();
        let rid = release_id.clone();
        let reserved =
            offload(move || svc.transition_release(&rid, "signed", "publishing")).await?;
        if !reserved {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，请刷新后重试",
            ));
        }
        let reference = match self
            .port
            .publish_release(
                &actor,
                &release.app_id,
                &release.version,
                &signature,
                &idempotency_key,
            )
            .await
        {
            Ok(reference) => reference,
            Err(err) => {
                self.restore_release_transition(&release_id, "publishing", "signed");
                return Err(err);
            }
        };
        let svc = self.clone();
        offload(move || svc.publish_finish(&actor, role, &trace, &release_id, &state, &reference))
            .await
    }

    /// [`Self::publish`] 的同步前段。整段在阻塞池里跑。
    fn publish_prepare(&self, role: Role, release_id: &str) -> Result<PublishPrep> {
        auth::require(role, Resource::MiniApp, Action::Write)?;
        let release = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        let state = ReleaseState::parse(&release.state)
            .ok_or_else(|| AdminError::bad_input("库里的发行状态认不出"))?;
        if state == ReleaseState::Published {
            // 幂等：重复发布返回当前状态，不再打一次上游
            return Ok(PublishPrep::Done(release));
        }
        if state != ReleaseState::Signed {
            return Err(AdminError::bad_input(format!(
                "只有 signed 能发布（当前 {}）：先由 publisher 角色签名",
                state.as_str()
            )));
        }
        // 签名在前段里读出来：锁不能跨 await 活着（MutexGuard 不是 Send）
        let signature = self
            .signature_of(release_id)?
            .ok_or_else(|| AdminError::bad_input("这条发行没有签名记录，先重新签名"))?;
        Ok(PublishPrep::Proceed {
            release,
            state,
            signature,
        })
    }

    /// [`Self::publish`] 的同步后段：UPDATE + 审计整段一个临界区。
    fn publish_finish(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        state: &ReleaseState,
        reference: &str,
    ) -> Result<Release> {
        let now = now_ms();
        let updated_rows = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, published_by = ?3, updated_at = ?4 \
             WHERE id = ?1 AND state = 'publishing'",
            params![release_id, ReleaseState::Published.as_str(), actor, now],
        )?;
        if updated_rows != 1 {
            return Err(AdminError::bad_input("发布预占状态已变化，发布结果未落库"));
        }
        let updated = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "mini.publish",
                "mini_release",
                release_id,
            )
            .reason("发布小程序版本")
            .trace(trace)
            .before(serde_json::json!({"state": state.as_str()}))
            .after(serde_json::json!({
                "state": ReleaseState::Published.as_str(),
                "upstream": reference,
            })),
        )?;
        Ok(updated)
    }

    /// ADR-28：前段（准入/状态）与后段（UPDATE+审计）进阻塞池，撤回 await 留 async。
    pub async fn revoke(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
        reason: &str,
    ) -> Result<Release> {
        let svc = self.clone();
        let (actor, trace, release_id, reason) = (
            actor.to_string(),
            trace.to_string(),
            release_id.to_string(),
            reason.to_string(),
        );
        let (a, rid, r) = (actor.clone(), release_id.clone(), reason.clone());
        let (release, state, reason) =
            offload(move || svc.revoke_prepare(&a, role, &rid, &r)).await?;
        let idempotency_key = format!("mini:{}:{}:revoke", release.app_id, release.version);
        let svc = self.clone();
        let rid = release_id.clone();
        let reserved =
            offload(move || svc.transition_release(&rid, "published", "revoking")).await?;
        if !reserved {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，请刷新后重试",
            ));
        }
        let reference = match self
            .port
            .revoke_release(
                &actor,
                &release.app_id,
                &release.version,
                &reason,
                &idempotency_key,
            )
            .await
        {
            Ok(reference) => reference,
            Err(err) => {
                self.restore_release_transition(&release_id, "revoking", "published");
                return Err(err);
            }
        };
        let svc = self.clone();
        offload(move || {
            svc.revoke_finish(&RevokeFinishInput {
                actor: &actor,
                role,
                trace: &trace,
                release_id: &release_id,
                reason: &reason,
                state: &state,
                reference: &reference,
            })
        })
        .await
    }

    /// [`Self::revoke`] 的同步前段。整段在阻塞池里跑。
    fn revoke_prepare(
        &self,
        actor: &str,
        role: Role,
        release_id: &str,
        reason: &str,
    ) -> Result<(Release, ReleaseState, String)> {
        auth::require(role, Resource::MiniApp, Action::Destructive)?;
        self.stepup.require(actor, Action::Destructive)?;
        let reason = required_reason(reason)?;
        let release = self.release(release_id)?.ok_or(AdminError::NotFound)?;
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

    /// [`Self::revoke`] 的同步后段：UPDATE + 审计整段一个临界区。
    fn revoke_finish(&self, input: &RevokeFinishInput<'_>) -> Result<Release> {
        let RevokeFinishInput {
            actor,
            role,
            trace,
            release_id,
            reason,
            state,
            reference,
        } = *input;
        let now = now_ms();
        let updated_rows = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, updated_at = ?3 \
             WHERE id = ?1 AND state = 'revoking'",
            params![release_id, ReleaseState::Revoked.as_str(), now],
        )?;
        if updated_rows != 1 {
            return Err(AdminError::bad_input("撤回预占状态已变化，撤回结果未落库"));
        }
        let updated = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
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
            .after(serde_json::json!({
                "state": ReleaseState::Revoked.as_str(),
                "upstream": reference,
            })),
        )?;
        Ok(updated)
    }

    /// H-12：把进程中断留下的瞬时状态退回可重试状态。
    ///
    /// `signing -> draft`、`publishing -> signed`、`revoking -> published`。
    /// 退回后调用方用同一幂等键重试，不会产生第二次外部副作用。
    pub fn reconcile_release(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        release_id: &str,
    ) -> Result<Release> {
        auth::require(role, Resource::MiniApp, Action::Write)?;
        let release = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        let (from, to) = match ReleaseState::parse(&release.state) {
            Some(ReleaseState::Signing) => ("signing", "draft"),
            Some(ReleaseState::Publishing) => ("publishing", "signed"),
            Some(ReleaseState::Revoking) => ("revoking", "published"),
            _ => return Ok(release),
        };
        let now = now_ms();
        let updated = self.store.lock().execute(
            "UPDATE g14_mini_release SET state = ?2, updated_at = ?3 \
             WHERE id = ?1 AND state = ?4",
            params![release_id, to, now, from],
        )?;
        if updated != 1 {
            return Err(AdminError::bad_input(
                "发行状态已被其他操作改变，reconcile 未生效",
            ));
        }
        let after = self.release(release_id)?.ok_or(AdminError::NotFound)?;
        self.audit.append(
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
        )?;
        Ok(after)
    }

    /// 读签名串。单独一个方法而不是内联在发布流程里：锁不该跨 `await`。
    fn signature_of(&self, id: &str) -> Result<Option<String>> {
        let conn = self.store.lock();
        Ok(conn
            .query_row(
                "SELECT signature FROM g14_mini_release WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .unwrap_or(None))
    }

    pub fn release(&self, id: &str) -> Result<Option<Release>> {
        crate::target::check_target(id)?;
        let conn = self.store.lock();
        let row = conn
            .query_row(
                "SELECT id, app_id, version, state, signed_by, published_by, signature, \
                 created_at, updated_at FROM g14_mini_release WHERE id = ?1",
                [id],
                row_to_release,
            )
            .ok();
        Ok(row)
    }

    pub fn releases(&self, app_id: Option<&str>) -> Result<Vec<Release>> {
        let conn = self.store.lock();
        let sql = "SELECT id, app_id, version, state, signed_by, published_by, signature, \
                   created_at, updated_at FROM g14_mini_release";
        let (sql, args): (&str, Vec<Box<dyn wxlike_sqlstore::ToSql>>) = match app_id {
            Some(id) => (
                "SELECT id, app_id, version, state, signed_by, published_by, signature, \
                 created_at, updated_at FROM g14_mini_release WHERE app_id = ?1 ORDER BY created_at DESC",
                vec![Box::new(id.to_string()) as Box<dyn wxlike_sqlstore::ToSql>],
            ),
            None => (sql, Vec::new()),
        };
        let mut stmt = conn.prepare(sql)?;
        let rows = stmt
            .query_map(wxlike_sqlstore::params_from_iter(args), row_to_release)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    fn release_by_idem(
        &self,
        conn: &wxlike_sqlstore::Connection,
        idem: &str,
    ) -> std::result::Result<Release, wxlike_sqlstore::Error> {
        conn.query_row(
            "SELECT id, app_id, version, state, signed_by, published_by, signature, created_at, \
             updated_at FROM g14_mini_release WHERE idem = ?1",
            [idem],
            row_to_release,
        )
    }

    fn release_by_version(
        &self,
        conn: &wxlike_sqlstore::Connection,
        app_id: &str,
        version: &str,
    ) -> std::result::Result<Release, wxlike_sqlstore::Error> {
        conn.query_row(
            "SELECT id, app_id, version, state, signed_by, published_by, signature, created_at, \
             updated_at FROM g14_mini_release WHERE app_id = ?1 AND version = ?2",
            params![app_id, version],
            row_to_release,
        )
    }
}
