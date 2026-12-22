use std::sync::Arc;

use wxlike_sqlstore::params;

use crate::audit::{AuditLog, Draft, Outcome};
use crate::auth::{self, Action, Resource, StepUp};
use crate::error::{AdminError, Result};
use crate::offload::offload;
use crate::rbac::Role;
use crate::read::{kind_state_clause, now_ms, paging, Paged};
use crate::store::Store;
use crate::upstream;

use super::helpers::{required_reason, row_to_release, row_to_service};
use super::model::{check_key_ref, row_to_item, rule_version_for, ITEM_COLS, RULES};
use super::*;

// ---------------------------------------------------------------------------
// 服务
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct PublishingService {
    store: Store,
    audit: AuditLog,
    port: Arc<dyn ContentPort>,
    stepup: StepUp,
}

/// [`PublishingService::publish_prepare`] 的结论：幂等命中直接返回，
/// 否则带着签名进入"发布 await → 落库"两段。私有搬运形状。
enum PublishPrep {
    Done(Release),
    Proceed {
        release: Release,
        state: ReleaseState,
        signature: String,
    },
}

/// 同一个幂等键重放：返回已存在的那条。
fn find_by_idem(conn: &wxlike_sqlstore::Connection, idem: &str) -> Option<Item> {
    conn.query_row(
        &format!("SELECT {ITEM_COLS} FROM g14_review_item WHERE idem = ?1"),
        [idem],
        row_to_item,
    )
    .ok()
}

/// 新建待审条目（幂等检查在调用方）。
fn new_item(sub: &Submission, rule: &str, subject_id: String, actor: &str, now: i64) -> Item {
    Item {
        id: format!("rv_{}", wxlike_platform::random_hex(8)),
        kind: sub.kind.clone(),
        subject_id,
        version: sub.version.trim().to_string(),
        rule_version: rule.to_string(),
        state: ItemState::Pending.as_str().to_string(),
        // M-11：归因只来自 AuthContext。`Submission` 上不再有 `submitted_by`，
        // 客户端即便在 body 里塞了这个字段也会被 serde 忽略。
        submitted_by: actor.to_string(),
        decided_by: None,
        reason: String::new(),
        created_at: now,
        decided_at: None,
    }
}

fn insert_item(
    conn: &wxlike_sqlstore::Connection,
    item: &Item,
    idem: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO g14_review_item (id, kind, subject_id, version, rule_version, state, \
         submitted_by, decided_by, reason, created_at, decided_at, idem) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,NULL,'',?8,NULL,?9)",
        params![
            item.id,
            item.kind,
            item.subject_id,
            item.version,
            item.rule_version,
            item.state,
            item.submitted_by,
            now,
            idem
        ],
    )?;
    Ok(())
}

/// 新草稿版本行（未签名、未发布）。
fn draft_release(app_id: String, version: String, now: i64) -> Release {
    Release {
        id: format!("rel_{}", wxlike_platform::random_hex(8)),
        app_id,
        version,
        state: ReleaseState::Draft.as_str().to_string(),
        signed_by: None,
        published_by: None,
        signature_digest: String::new(),
        created_at: now,
        updated_at: now,
    }
}

fn insert_release(
    conn: &wxlike_sqlstore::Connection,
    release: &Release,
    idem: &str,
    now: i64,
) -> Result<()> {
    conn.execute(
        "INSERT INTO g14_mini_release (id, app_id, version, state, signed_by, published_by, \
         signature, idem, created_at, updated_at) VALUES (?1,?2,?3,?4,NULL,NULL,NULL,?5,?6,?6)",
        params![
            release.id,
            release.app_id,
            release.version,
            release.state,
            idem,
            now
        ],
    )?;
    Ok(())
}

service_new!(PublishingService, ContentPort);

// 职责子模块：审核判定、小程序发行、服务卡片。
mod catalog;
mod release;
mod review;

impl PublishingService {
    pub fn audit(&self) -> &AuditLog {
        &self.audit
    }

    // -- 队列 ---------------------------------------------------------------

    pub fn submit(&self, actor: &str, role: Role, trace: &str, sub: Submission) -> Result<Item> {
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
        let subject_id = upstream::check_target(&sub.subject_id)?;
        let now = now_ms();
        let conn = self.store.lock();
        // 幂等：同一个 idem 重放，返回已存在的那条，不新建版本
        if let Some(existing) = find_by_idem(&conn, &sub.idem) {
            return Ok(existing);
        }
        let item = new_item(&sub, rule, subject_id, actor, now);
        insert_item(&conn, &item, &sub.idem, now)?;
        drop(conn);
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "publish.submit",
                "review_item",
                &item.id,
            )
            .reason("提交审核")
            .trace(trace)
            .after(serde_json::json!({
                "kind": item.kind,
                "subject_id": item.subject_id,
                "version": item.version,
                "rule_version": item.rule_version,
            })),
        )?;
        Ok(item)
    }

    pub fn queue(&self, filter: &QueueFilter) -> Result<Paged<Item>> {
        let (limit, offset) = paging(filter.limit, filter.offset);
        let mut clause =
            kind_state_clause(filter.kind.as_deref(), filter.state.map(|s| s.as_str()));
        let conn = self.store.lock();
        Paged::query(
            &conn,
            &mut clause,
            "g14_review_item",
            ITEM_COLS,
            " ORDER BY created_at ASC",
            limit,
            offset,
            row_to_item,
        )
    }

    pub fn item(&self, id: &str) -> Result<Option<Item>> {
        upstream::check_target(id)?;
        let conn = self.store.lock();
        Ok(conn
            .query_row(
                &format!("SELECT {ITEM_COLS} FROM g14_review_item WHERE id = ?1"),
                [id],
                row_to_item,
            )
            .ok())
    }
}
