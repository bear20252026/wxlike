use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wxlike_sqlstore::{params, OptionalExtension, Row};

use crate::audit::{AuditLog, Draft, Outcome};
use crate::auth::{self, Action, Resource};
use crate::error::{AdminError, Result};
use crate::privacy_port::{DomainPrivacyJob, SharedPrivacyPort};
use crate::rbac::Role;
use crate::read::now_ms;
use crate::store::Store;

use super::model::PRIVACY_TOKEN_TTL_MS;

// ---------------------------------------------------------------------------
// 隐私请求
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrivacyKind {
    Export,
    Delete,
}

impl PrivacyKind {
    pub fn as_str(self) -> &'static str {
        match self {
            PrivacyKind::Export => "export",
            PrivacyKind::Delete => "delete",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "export" => Some(PrivacyKind::Export),
            "delete" => Some(PrivacyKind::Delete),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct PrivacyRequest {
    pub id: String,
    pub user_id: String,
    pub kind: String,
    pub state: String,
    pub requested_by: String,
    pub requested_at: i64,
    pub fulfilled_at: Option<i64>,
    pub expires_at: i64,
    pub note: String,
    /// M-07：域侧作业句柄。空 = 还没发起（发起失败时本地票据会回滚）。
    pub domain_job_id: String,
    /// 域侧原文：`queued` / `running` / `done` / `failed`。
    pub domain_state: String,
    /// 产物摘要与体积；`artifact_ready` 才是"能取件"。
    pub artifact_sha: String,
    pub artifact_bytes: i64,
    pub artifact_ready: bool,
    /// 一次性令牌被兑换的时间。第二次兑换直接拒。
    pub claimed_at: Option<i64>,
}

/// 隐私请求的读列：票据字段 + 证据字段（LEFT JOIN，历史票据没有证据行）。
const PRIVACY_COLS: &str = "r.id, r.user_id, r.kind, r.state, r.requested_by, r.requested_at, \
    r.fulfilled_at, r.expires_at, r.note, COALESCE(e.domain_job_id, ''), \
    COALESCE(e.domain_state, ''), COALESCE(e.artifact_sha, ''), \
    COALESCE(e.artifact_size, 0), e.artifact IS NOT NULL, e.claimed_at";

const PRIVACY_FROM: &str =
    " FROM g14_privacy_request r LEFT JOIN g14_privacy_evidence e ON e.request_id = r.id";

/// 隐私申请/交付。M-07 之后这里**不再**只看自己的状态机：
///
/// * `request` 当场把作业发起给域侧（平台 `privacy/export|delete`），回执的
///   `job_id` 落进证据表；发起失败就删掉本地票据，不留"排队中"的假象；
/// * `fulfill` 前必须 `refresh` 到 `domain_state = done` 且产物就绪，
///   否则拒——"显示完成"不能先于"真的导出/真的清理"；
/// * `claim` 在同一个锁里验令牌、验状态、记 `claimed_at`，第二次兑换 403。
#[derive(Clone)]
pub struct PrivacyService {
    store: Store,
    audit: AuditLog,
    stepup: crate::auth::StepUp,
    port: SharedPrivacyPort,
}

/// 令牌只回一次，库里只存哈希。
fn ensure_pending(current: &PrivacyRequest) -> Result<()> {
    if current.state != "pending" {
        return Err(AdminError::bad_input(format!(
            "请求状态是 {}：只有 pending 能标记交付",
            current.state
        )));
    }
    Ok(())
}

fn ensure_domain_ready(refreshed: &PrivacyRequest) -> Result<()> {
    if refreshed.domain_state != "done" {
        return Err(AdminError::bad_input(format!(
            "域侧作业还在 {}：导出未完成 / 数据未清理前不能标记交付",
            if refreshed.domain_state.is_empty() {
                "未发起"
            } else {
                refreshed.domain_state.as_str()
            }
        )));
    }
    if !refreshed.artifact_ready {
        return Err(AdminError::bad_input(
            "域侧作业 done 但没有产物：拒绝把空结果当交付",
        ));
    }
    Ok(())
}

fn fulfillment_note(note: &str, refreshed: &PrivacyRequest) -> String {
    let evidence = format!(
        "domain_job={} state=done artifact_sha={} bytes={}",
        refreshed.domain_job_id, refreshed.artifact_sha, refreshed.artifact_bytes
    );
    if note.trim().is_empty() {
        evidence
    } else {
        format!("{} | {}", note.trim(), evidence)
    }
}

fn token_hash(token: &str) -> String {
    hex::encode(Sha256::digest(token.as_bytes()))
}

impl PrivacyService {
    pub fn new(
        store: Store,
        audit: AuditLog,
        stepup: crate::auth::StepUp,
        port: SharedPrivacyPort,
    ) -> Self {
        Self {
            store,
            audit,
            stepup,
            port,
        }
    }

    /// 申请并当场发起域侧作业。返回 (请求, 明文令牌)——令牌只在这里出现一次。
    pub async fn request(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        user_id: &str,
        kind: PrivacyKind,
        reason: &str,
    ) -> Result<(PrivacyRequest, String)> {
        let (request, token) = self.prepare_request(actor, role, user_id, kind, reason)?;
        self.insert_request(&request, &token).await?;
        self.start_request(actor, role, trace, request, token, kind)
            .await
    }

    fn prepare_request(
        &self,
        actor: &str,
        role: Role,
        user_id: &str,
        kind: PrivacyKind,
        reason: &str,
    ) -> Result<(PrivacyRequest, String)> {
        let action = match kind {
            PrivacyKind::Export => Action::ExportPii,
            PrivacyKind::Delete => Action::Destructive,
        };
        auth::require(role, Resource::Privacy, action)?;
        self.stepup.require(actor, action)?;
        let user_id = crate::upstream::check_target(user_id)?;
        if reason.trim().is_empty() {
            return Err(AdminError::bad_input(
                "隐私请求必须写依据（谁申请的、凭什么）",
            ));
        }
        let now = now_ms();
        let token = format!("prv_{}", wxlike_platform::random_hex(24));
        let request = PrivacyRequest {
            id: format!("pr_{}", wxlike_platform::random_hex(8)),
            user_id,
            kind: kind.as_str().to_string(),
            state: "pending".into(),
            requested_by: actor.to_string(),
            requested_at: now,
            fulfilled_at: None,
            expires_at: now + PRIVACY_TOKEN_TTL_MS,
            note: reason.trim().to_string(),
            domain_job_id: String::new(),
            domain_state: String::new(),
            artifact_sha: String::new(),
            artifact_bytes: 0,
            artifact_ready: false,
            claimed_at: None,
        };
        Ok((request, token))
    }

    async fn insert_request(&self, request: &PrivacyRequest, token: &str) -> Result<()> {
        let request = request.clone();
        let token = token.to_string();
        self.store
            .blocking(move |c| insert_privacy_row(c, &request, &token))
            .await
    }

    async fn start_request(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        request: PrivacyRequest,
        token: String,
        kind: PrivacyKind,
    ) -> Result<(PrivacyRequest, String)> {
        match self
            .port
            .start(&request.user_id, kind, actor, &request.note, trace)
            .await
        {
            Ok(job) => {
                let id = request.id.clone();
                let domain_job_id = job.job_id.clone();
                self.store
                    .blocking(move |c| attach_domain_job(c, &id, &job))
                    .await?;
                self.audit.append(
                    Draft::new(
                        actor,
                        role.as_str(),
                        "privacy.request",
                        "privacy_request",
                        &request.id,
                    )
                    .reason(request.note.clone())
                    .trace(trace)
                    .after(serde_json::json!({
                        "user_id": request.user_id,
                        "kind": request.kind,
                        "domain_job_id": domain_job_id,
                    })),
                )?;
                let stored = self.get(&request.id)?.unwrap_or(request);
                Ok((stored, token))
            }
            Err(err) => {
                self.discard_request(&request.id).await;
                self.audit_failed_request(actor, role, trace, &request, &err);
                Err(err)
            }
        }
    }

    async fn discard_request(&self, id: &str) {
        let id = id.to_string();
        let _ = self
            .store
            .blocking(move |c| {
                c.execute("DELETE FROM g14_privacy_request WHERE id = ?1", [&id])?;
                Ok(())
            })
            .await;
    }

    fn audit_failed_request(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        request: &PrivacyRequest,
        err: &AdminError,
    ) {
        // 审计是旁路：写失败不能覆盖真正的域侧错误（与原实现一致）。
        let _ = self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "privacy.request",
                "privacy_request",
                &request.id,
            )
            .reason(request.note.clone())
            .trace(trace)
            .outcome(Outcome::Failed)
            .after(serde_json::json!({"error": err.to_string()})),
        );
    }

    /// 复读域侧终态；`done` 时把产物原文取回并落证据（摘要 + 体积 + 字节）。
    ///
    /// 体积校验是硬条件：域侧回执说 N 字节，拿到的就必须是 N 字节——
    /// 少一个字节都可能是截断的导出，不能当成功。
    pub async fn refresh(&self, id: &str) -> Result<PrivacyRequest> {
        crate::upstream::check_target(id)?;
        let request = self.get_async(id).await?.ok_or(AdminError::NotFound)?;
        if request.domain_job_id.is_empty() {
            return Err(AdminError::bad_input(
                "这条请求没有域侧作业句柄：先发起作业，不能凭票据标记完成",
            ));
        }
        let job = self
            .port
            .job(&request.user_id, &request.domain_job_id)
            .await?;
        if job.status == "done" {
            let bytes = self
                .port
                .artifact(&request.user_id, &request.domain_job_id)
                .await?;
            if bytes.is_empty() {
                return Err(AdminError::bad_input(
                    "域侧作业 done 但产物为空：不是一次成功交付",
                ));
            }
            if job.bytes > 0 && bytes.len() as i64 != job.bytes {
                return Err(AdminError::bad_input(format!(
                    "产物体量对不上：域侧回执 {} 字节，实际取到 {} 字节",
                    job.bytes,
                    bytes.len()
                )));
            }
            let sha = hex::encode(Sha256::digest(&bytes));
            let size = bytes.len() as i64;
            let id_owned = id.to_string();
            self.store
                .blocking(move |c| {
                    c.execute(
                        "UPDATE g14_privacy_evidence SET domain_state = 'done', artifact_sha = ?2, \
                         artifact_size = ?3, artifact = ?4, fetched_at = ?5 WHERE request_id = ?1",
                        params![id_owned, sha, size, bytes, now_ms()],
                    )?;
                    Ok(())
                })
                .await?;
        } else {
            let id_owned = id.to_string();
            let state = job.status.clone();
            self.store
                .blocking(move |c| {
                    c.execute(
                        "UPDATE g14_privacy_evidence SET domain_state = ?2 WHERE request_id = ?1",
                        params![id_owned, state],
                    )?;
                    Ok(())
                })
                .await?;
        }
        self.get_async(id).await?.ok_or(AdminError::NotFound)
    }

    /// 标记已交付。**只有域侧 `done` + 产物就绪才允许**；否则拒。
    pub async fn fulfill(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        note: &str,
    ) -> Result<PrivacyRequest> {
        auth::require(role, Resource::Privacy, Action::Write)?;
        crate::upstream::check_target(id)?;
        let current = self.get_async(id).await?.ok_or(AdminError::NotFound)?;
        ensure_pending(&current)?;
        let refreshed = self.refresh(id).await?;
        ensure_domain_ready(&refreshed)?;
        let merged = fulfillment_note(note, &refreshed);
        self.mark_fulfilled(actor, role, trace, id, merged).await
    }

    async fn mark_fulfilled(
        &self,
        actor: &str,
        role: Role,
        trace: &str,
        id: &str,
        merged: String,
    ) -> Result<PrivacyRequest> {
        let now = now_ms();
        let id_owned = id.to_string();
        let merged_for_db = merged.clone();
        let changed = self
            .store
            .blocking(move |c| {
                Ok(c.execute(
                    "UPDATE g14_privacy_request SET state = 'fulfilled', fulfilled_at = ?2, \
                     note = ?3 WHERE id = ?1 AND state = 'pending'",
                    params![id_owned, now, merged_for_db],
                )?)
            })
            .await?;
        if changed == 0 {
            return Err(AdminError::bad_input(
                "请求状态刚刚变了：只有 pending 能标记交付",
            ));
        }
        let request = self.get_async(id).await?.ok_or(AdminError::NotFound)?;
        self.audit.append(
            Draft::new(
                actor,
                role.as_str(),
                "privacy.fulfill",
                "privacy_request",
                id,
            )
            .reason(merged)
            .trace(trace)
            .after(serde_json::json!({
                "state": "fulfilled",
                "domain_job_id": request.domain_job_id,
                "artifact_sha": request.artifact_sha,
                "artifact_bytes": request.artifact_bytes,
            })),
        )?;
        Ok(request)
    }

    /// 凭令牌取件。只发一次：令牌错、过期、未交付、已领取都拒。
    pub fn claim(&self, id: &str, token: &str) -> Result<(PrivacyRequest, Vec<u8>)> {
        crate::upstream::check_target(id)?;
        let conn = self.store.lock();
        let stored_hash: String = conn
            .query_row(
                "SELECT token_hash FROM g14_privacy_request WHERE id = ?1",
                [id],
                |r| r.get(0),
            )
            .map_err(|_| AdminError::NotFound)?;
        let request = conn
            .query_row(
                &format!("SELECT {PRIVACY_COLS}{PRIVACY_FROM} WHERE r.id = ?1"),
                [id],
                row_to_privacy,
            )
            .map_err(|_| AdminError::NotFound)?;
        if token_hash(token) != stored_hash {
            return Err(AdminError::Forbidden("令牌不对".into()));
        }
        if request.expires_at <= now_ms() {
            return Err(AdminError::Forbidden("令牌已过期，重新申请".into()));
        }
        if request.state != "fulfilled" {
            return Err(AdminError::bad_input(format!(
                "请求状态是 {}：域侧作业完成并交付后才能取件",
                request.state
            )));
        }
        let artifact: Option<Vec<u8>> = conn
            .query_row(
                "SELECT artifact FROM g14_privacy_evidence WHERE request_id = ?1",
                [id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(bytes) = artifact else {
            return Err(AdminError::bad_input("没有产物：拒绝返回空文件充当交付"));
        };
        let changed = conn.execute(
            "UPDATE g14_privacy_evidence SET claimed_at = ?2 \
             WHERE request_id = ?1 AND claimed_at IS NULL",
            params![id, now_ms()],
        )?;
        if changed == 0 {
            return Err(AdminError::Forbidden("令牌已使用或已过期".into()));
        }
        Ok((request, bytes))
    }

    pub fn get(&self, id: &str) -> Result<Option<PrivacyRequest>> {
        crate::upstream::check_target(id)?;
        let conn = self.store.lock();
        load_privacy(&conn, id)
    }

    /// ADR-28：async 调用方查票据走 blocking 池，锁不跨 `await`。
    async fn get_async(&self, id: &str) -> Result<Option<PrivacyRequest>> {
        crate::upstream::check_target(id)?;
        let id = id.to_string();
        self.store.blocking(move |c| load_privacy(c, &id)).await
    }

    pub fn list(&self, user_id: Option<&str>) -> Result<Vec<PrivacyRequest>> {
        let conn = self.store.lock();
        let (sql, args): (String, Vec<Box<dyn wxlike_sqlstore::ToSql>>) = match user_id {
            Some(u) => (
                format!(
                    "SELECT {PRIVACY_COLS}{PRIVACY_FROM} WHERE r.user_id = ?1 \
                     ORDER BY r.requested_at DESC"
                ),
                vec![Box::new(u.to_string()) as Box<dyn wxlike_sqlstore::ToSql>],
            ),
            None => (
                format!("SELECT {PRIVACY_COLS}{PRIVACY_FROM} ORDER BY r.requested_at DESC"),
                Vec::<Box<dyn wxlike_sqlstore::ToSql>>::new(),
            ),
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(wxlike_sqlstore::params_from_iter(args), row_to_privacy)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// 真分页：COUNT 与当前页 SELECT 共用同一套 `user_id` 过滤，LIMIT/OFFSET 下推到
    /// SQL（不在内存里切全量）。`limit`/`offset` 由 handler 严格校验（默认 20、上限 100）。
    pub fn list_page(
        &self,
        user_id: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<crate::read::Paged<PrivacyRequest>> {
        let conn = self.store.lock();
        let (where_sql, mut args): (String, Vec<Box<dyn wxlike_sqlstore::ToSql>>) = match user_id {
            Some(u) => (
                " WHERE r.user_id = ?1".to_string(),
                vec![Box::new(u.to_string()) as Box<dyn wxlike_sqlstore::ToSql>],
            ),
            None => (String::new(), Vec::new()),
        };

        // 总数只数请求主表（证据表是 1:1 LEFT JOIN，不参与计数，避免重复行）。
        let total: i64 = {
            let count_sql = format!("SELECT COUNT(*) FROM g14_privacy_request r{where_sql}");
            conn.query_row(
                &count_sql,
                wxlike_sqlstore::params_from_iter(args.iter()),
                |r| r.get(0),
            )?
        };

        let limit_idx = args.len() + 1;
        let offset_idx = args.len() + 2;
        args.push(Box::new(limit));
        args.push(Box::new(offset));
        let sql = format!(
            "SELECT {PRIVACY_COLS}{PRIVACY_FROM}{where_sql} ORDER BY r.requested_at DESC \
             LIMIT ?{limit_idx} OFFSET ?{offset_idx}"
        );
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt
            .query_map(wxlike_sqlstore::params_from_iter(args), row_to_privacy)?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(crate::read::Paged {
            total,
            limit,
            offset,
            rows,
        })
    }
}

/// 写票据行（不含证据）。抽成自由函数是为了能整段进 `Store::blocking`。
fn insert_privacy_row(
    c: &mut wxlike_sqlstore::Connection,
    request: &PrivacyRequest,
    token: &str,
) -> Result<()> {
    c.execute(
        "INSERT INTO g14_privacy_request (id, user_id, kind, state, token_hash, requested_by, \
         requested_at, fulfilled_at, expires_at, note) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,NULL,?8,?9)",
        params![
            request.id,
            request.user_id,
            request.kind,
            request.state,
            token_hash(token),
            request.requested_by,
            request.requested_at,
            request.expires_at,
            request.note
        ],
    )?;
    Ok(())
}

/// 域侧回执落到证据行。`kind` 用域侧回答的（回执是权威），不用本地猜的。
fn attach_domain_job(
    c: &mut wxlike_sqlstore::Connection,
    id: &str,
    job: &DomainPrivacyJob,
) -> Result<()> {
    c.execute(
        "INSERT INTO g14_privacy_evidence (request_id, domain_job_id, domain_kind, domain_state) \
         VALUES (?1, ?2, ?3, ?4) \
         ON CONFLICT(request_id) DO UPDATE SET domain_job_id = excluded.domain_job_id, \
         domain_kind = excluded.domain_kind, domain_state = excluded.domain_state",
        params![id, job.job_id, job.kind, job.status],
    )?;
    Ok(())
}

fn load_privacy(conn: &wxlike_sqlstore::Connection, id: &str) -> Result<Option<PrivacyRequest>> {
    Ok(conn
        .query_row(
            &format!("SELECT {PRIVACY_COLS}{PRIVACY_FROM} WHERE r.id = ?1"),
            [id],
            row_to_privacy,
        )
        .optional()?)
}

fn row_to_privacy(row: &Row) -> std::result::Result<PrivacyRequest, wxlike_sqlstore::Error> {
    Ok(PrivacyRequest {
        id: row.get(0)?,
        user_id: row.get(1)?,
        kind: row.get(2)?,
        state: row.get(3)?,
        requested_by: row.get(4)?,
        requested_at: row.get(5)?,
        fulfilled_at: row.get(6)?,
        expires_at: row.get(7)?,
        note: row.get(8)?,
        domain_job_id: row.get(9)?,
        domain_state: row.get(10)?,
        artifact_sha: row.get(11)?,
        artifact_bytes: row.get(12)?,
        artifact_ready: row.get(13)?,
        claimed_at: row.get(14)?,
    })
}
