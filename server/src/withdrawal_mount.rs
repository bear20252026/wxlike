//! G06 提现只读面：`GET /api/withdrawals`、`GET /api/withdrawals/{id}`、
//! `GET /api/withdrawals/{id}/status`。
//!
//! 这是**只读投影**：以只读连接查 commerce sidecar 库的 `commerce_withdrawals` 表，
//! 按平台会话 actor 过滤（`actor_id = ?`），不写任何表、不改账本历史分录
//! （提现的创建/刷新/出款仍走既有 `commerce_mount` 的 `withdrawal.create/get/refresh`
//! 动作与 commerce 域账本内核）。
//!
//! 鉴权：平台会话；查不到属于他人或不存在的提现一律 404（不泄露存在性）。

use std::path::PathBuf;

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use wxlike_platform::PlatformState;

use crate::mount_common::{actor_of, err_response};

#[derive(Clone)]
struct WithdrawalState {
    platform: PlatformState,
    db_path: Option<PathBuf>,
}

/// 装配提现只读路由。commerce 库由 `commerce_mount::assemble` 先建表。
pub fn assemble(platform: &PlatformState, db_path: Option<&str>) -> Router {
    let path = db_path.map(|p| crate::sidecar_dir(Some(p), "commerce").join("commerce.db"));
    let state = WithdrawalState {
        platform: platform.clone(),
        db_path: path,
    };
    Router::new()
        .route("/api/withdrawals", get(list_withdrawals))
        .route("/api/withdrawals/{id}", get(get_withdrawal))
        .route("/api/withdrawals/{id}/status", get(withdrawal_status))
        .with_state(state)
}

/// 以只读标志打开 commerce 库；文件缺失/打不开时返回 `None`（列表按空集处理，
/// 详情按 404 处理，不伪造数据）。
fn open_readonly(path: &Option<PathBuf>) -> Option<Connection> {
    let p = path.as_ref()?;
    if !p.exists() {
        return None;
    }
    Connection::open_with_flags(p, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok()
}

fn row_to_json(row: &rusqlite::Row<'_>) -> rusqlite::Result<serde_json::Value> {
    Ok(serde_json::json!({
        "id": row.get::<_, String>(0)?,
        "amount_minor": row.get::<_, i64>(1)?,
        "currency": row.get::<_, String>(2)?,
        "status": row.get::<_, String>(3)?,
        "provider_ref": row.get::<_, Option<String>>(4)?,
        "account_ref": row.get::<_, String>(5)?,
        "created_at": row.get::<_, i64>(6)?,
        "updated_at": row.get::<_, i64>(7)?
    }))
}

/// `GET /api/withdrawals`：当前用户的提现申请列表（只读，按创建时间倒序，上限 100）。
async fn list_withdrawals(State(state): State<WithdrawalState>, headers: HeaderMap) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    let db_path = state.db_path.clone();
    let ran = tokio::task::spawn_blocking(move || -> Result<Vec<serde_json::Value>, String> {
        let Some(conn) = open_readonly(&db_path) else {
            return Ok(Vec::new());
        };
        let mut stmt = conn
            .prepare(
                "SELECT id, amount_minor, currency, status, provider_ref, account_ref, \
                 created_at, updated_at FROM commerce_withdrawals \
                 WHERE actor_id = ?1 ORDER BY created_at DESC LIMIT 100",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([actor], row_to_json)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        for row in rows {
            out.push(row.map_err(|e| e.to_string())?);
        }
        Ok(out)
    })
    .await;

    match ran {
        Ok(Ok(items)) => (
            StatusCode::OK,
            Json(serde_json::json!({ "withdrawals": items })),
        )
            .into_response(),
        Ok(Err(_)) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    }
}

/// `GET /api/withdrawals/{id}`：详情（必须属于当前用户，否则 404）。
async fn get_withdrawal(
    State(state): State<WithdrawalState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    let db_path = state.db_path.clone();
    let ran = tokio::task::spawn_blocking(move || -> Option<serde_json::Value> {
        let conn = open_readonly(&db_path)?;
        conn.query_row(
            "SELECT id, amount_minor, currency, status, provider_ref, account_ref, \
                 created_at, updated_at FROM commerce_withdrawals \
                 WHERE id = ?1 AND actor_id = ?2",
            rusqlite::params![id, actor],
            row_to_json,
        )
        .ok()
    })
    .await;

    match ran {
        Ok(Some(value)) => (StatusCode::OK, Json(value)).into_response(),
        Ok(None) => err_response(StatusCode::NOT_FOUND, "NOT_FOUND"),
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    }
}

/// `GET /api/withdrawals/{id}/status`：状态投影（只读，按用户过滤）。
async fn withdrawal_status(
    State(state): State<WithdrawalState>,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Response {
    let Some(actor) = actor_of(&state.platform, &headers) else {
        return err_response(StatusCode::UNAUTHORIZED, "UNAUTHORIZED");
    };
    let db_path = state.db_path.clone();
    let ran = tokio::task::spawn_blocking(move || -> Option<serde_json::Value> {
        let conn = open_readonly(&db_path)?;
        conn.query_row(
            "SELECT id, status, provider_ref, updated_at FROM commerce_withdrawals \
             WHERE id = ?1 AND actor_id = ?2",
            rusqlite::params![id, actor],
            |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "status": r.get::<_, String>(1)?,
                    "provider_ref": r.get::<_, Option<String>>(2)?,
                    "updated_at": r.get::<_, i64>(3)?
                }))
            },
        )
        .ok()
    })
    .await;

    match ran {
        Ok(Some(value)) => (StatusCode::OK, Json(value)).into_response(),
        Ok(None) => err_response(StatusCode::NOT_FOUND, "NOT_FOUND"),
        Err(_) => err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL"),
    }
}
