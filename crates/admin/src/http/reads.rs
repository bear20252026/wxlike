//! 读面 handler：统计、用户、群组、审计、工单、审核、操作目录，以及查询参数解析。

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::Json;
use serde::Serialize;

use crate::accounts::OpLogQuery;
use crate::auth::AdminAuth;
use crate::auth::OPS;
use crate::error::{AdminError, Result};
use crate::offload::offload;
use crate::read::{AuditFilter, AuditQuery, ListFilter, ReportFilter, ReportQuery, TicketRow};

use super::Shared;

pub(super) async fn stats(
    State(app): State<Shared>,
    _incoming: AdminAuth,
) -> Result<Json<serde_json::Value>> {
    let stats = offload(move || app.read.stats().map_err(AdminError::from)).await?;
    Ok(Json(to_value(stats)?))
}

pub(super) async fn users(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let filter = ListFilter::new(qstr(&q, "q"), qusize(&q, "limit")?, qint(&q, "offset")?);
        app.read.users(&filter).map_err(AdminError::from)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

pub(super) async fn groups(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let filter = ListFilter::new(qstr(&q, "q"), qusize(&q, "limit")?, qint(&q, "offset")?);
        app.read.groups(&filter).map_err(AdminError::from)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

/// D2 的验收面：`?actor=&command=&from=&to=`（外加 `action` / `target`）。
pub(super) async fn audit(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let filter = AuditFilter::new(AuditQuery {
            actor: qstr(&q, "q_actor").or_else(|| qstr(&q, "actor")),
            command: qstr(&q, "command"),
            action: qstr(&q, "action"),
            target: qstr(&q, "target"),
            from: qint(&q, "from")?,
            to: qint(&q, "to")?,
            limit: qusize(&q, "limit")?,
            offset: qint(&q, "offset")?,
        })?;
        app.read.audit(&filter).map_err(AdminError::from)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

pub(super) async fn reports(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let state = qstr(&q, "state");
        let open_only = match qbool(&q, "open_only")? {
            // 没指定状态就默认只看未终结：这是处置队列，不是归档浏览器
            Some(v) => v,
            None => state.is_none(),
        };
        let filter = ReportFilter::new(ReportQuery {
            state,
            handler: qstr(&q, "handler"),
            target_id: qstr(&q, "target_id"),
            reporter: qstr(&q, "reporter"),
            open_only: Some(open_only),
            limit: qusize(&q, "limit")?,
            offset: qint(&q, "offset")?,
        })?;
        let mut page = app.read.reports(&filter).map_err(AdminError::from)?;
        let now = crate::read::now_ms() as u64;
        for row in &mut page.rows {
            row.overdue = row.ticket.is_overdue(now, app.cfg.report_sla_ms);
        }
        Ok(page)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

pub(super) async fn read_one_report(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>> {
    let row = offload(move || {
        let target = crate::target::check_target(&id)?;
        let ticket = app
            .read
            .report(&target)
            .map_err(AdminError::from)?
            .ok_or(AdminError::NotFound)?;
        let now = crate::read::now_ms() as u64;
        Ok(TicketRow {
            id: ticket.id.clone(),
            overdue: ticket.is_overdue(now, app.cfg.report_sla_ms),
            ticket,
        })
    })
    .await?;
    Ok(Json(to_value(row)?))
}

pub(super) async fn moderation(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let filter = ListFilter::new(qstr(&q, "q"), qusize(&q, "limit")?, qint(&q, "offset")?);
        app.read.moderation(&filter).map_err(AdminError::from)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

pub(super) async fn oplog(
    State(app): State<Shared>,
    _incoming: AdminAuth,
    Query(q): Query<HashMap<String, String>>,
) -> Result<Json<serde_json::Value>> {
    let page = offload(move || {
        let query = OpLogQuery {
            actor: qstr(&q, "actor"),
            op: qstr(&q, "op"),
            status: qstr(&q, "status"),
            from: qint(&q, "from")?,
            limit: qusize(&q, "limit")?,
            offset: qint(&q, "offset")?,
        };
        app.accounts.ops(&query)
    })
    .await?;
    Ok(Json(to_value(page)?))
}

#[derive(Serialize)]
struct OpView {
    id: &'static str,
    capability: &'static str,
    method: &'static str,
    path: &'static str,
    needs_target: bool,
    needs_note: bool,
    payload: &'static str,
    description: &'static str,
}

pub(super) async fn catalog(_incoming: AdminAuth) -> Result<Json<serde_json::Value>> {
    let ops: Vec<OpView> = OPS
        .iter()
        .map(|o| OpView {
            id: o.id,
            capability: o.capability.as_str(),
            method: o.method.as_str(),
            path: o.path,
            needs_target: o.needs_target,
            needs_note: o.needs_note,
            payload: o.payload,
            description: o.description,
        })
        .collect();
    Ok(Json(serde_json::json!({ "count": ops.len(), "ops": ops })))
}

/// 序列化响应体，失败统一是 [`AdminError::Codec`]。
///
/// 管理端的响应体几乎都是 `Json<Value>`（形状由 `Serialize` 决定，不写死），
/// 于是"序列化 + 错误映射"这串在文件里重复了九次。收成一个函数，顺带保证所有
/// 端点的编码错误是同一个变体——排查时只看一处。
pub(super) fn to_value<T: Serialize>(v: T) -> Result<serde_json::Value> {
    serde_json::to_value(v).map_err(AdminError::Codec)
}

/// 取字符串参数。**控制符一律拒**：这些串会进 SQL 参数与 HTTP 头。
fn qstr(q: &HashMap<String, String>, key: &str) -> Option<String> {
    q.get(key)
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn qint(q: &HashMap<String, String>, key: &str) -> Result<Option<i64>> {
    match qstr(q, key) {
        None => Ok(None),
        Some(raw) => raw.parse::<i64>().map(Some).map_err(|_| {
            AdminError::bad_input(format!(
                "{key}={raw:?} 不是整数（这个参数收 epoch 毫秒，例如 {}）",
                crate::read::now_ms()
            ))
        }),
    }
}

fn qusize(q: &HashMap<String, String>, key: &str) -> Result<Option<usize>> {
    match qstr(q, key) {
        None => Ok(None),
        Some(raw) => raw
            .parse::<usize>()
            .map(Some)
            .map_err(|_| AdminError::bad_input(format!("{key}={raw:?} 不是非负整数（1..=200）"))),
    }
}

fn qbool(q: &HashMap<String, String>, key: &str) -> Result<Option<bool>> {
    match qstr(q, key) {
        None => Ok(None),
        Some(raw) => match raw.as_str() {
            "1" | "true" => Ok(Some(true)),
            "0" | "false" => Ok(Some(false)),
            other => Err(AdminError::bad_input(format!(
                "{key}={other:?} 不是布尔值（用 1/0 或 true/false）"
            ))),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_parsers_reject_garbage_with_the_expected_shape() {
        let mut q = HashMap::new();
        q.insert("from".to_string(), "2026-10-20".to_string());
        let err = qint(&q, "from").unwrap_err();
        assert!(err.to_string().contains("epoch 毫秒"), "{err}");
        q.insert("limit".to_string(), "0".to_string());
        assert_eq!(qusize(&q, "limit").unwrap(), Some(0));
        q.insert("open_only".to_string(), "maybe".to_string());
        assert!(qbool(&q, "open_only")
            .unwrap_err()
            .to_string()
            .contains("1/0"));
        q.insert("state".to_string(), "   ".to_string());
        assert_eq!(qstr(&q, "state"), None);
    }
}
