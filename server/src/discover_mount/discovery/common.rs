//! 发现域 HTTP 回复公共收尾：域错误分类、统一 JSON 回复、阻塞任务收尾。

use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use wxlike_discovery::DiscoveryError;

use crate::mount_common::err_response;

/// 域错误 → HTTP 状态码 + 稳定分类。只回分类字符串，不回显内部细节。
pub(super) fn classify(err: &DiscoveryError) -> (StatusCode, &'static str) {
    use DiscoveryError as E;
    let status = match err {
        E::InvalidArgument(_) => StatusCode::BAD_REQUEST,
        E::Unauthorized => StatusCode::UNAUTHORIZED,
        E::Forbidden | E::BlockedExternal(_) => StatusCode::FORBIDDEN,
        E::NotFound => StatusCode::NOT_FOUND,
        E::Conflict(_) | E::Cancelled => StatusCode::CONFLICT,
        E::Expired => StatusCode::GONE,
        E::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        E::DependencyUnavailable => StatusCode::SERVICE_UNAVAILABLE,
    };
    (status, err.code())
}

pub(super) fn discovery_reply(result: wxlike_discovery::Result<serde_json::Value>) -> Response {
    match result {
        Ok(value) => (StatusCode::OK, Json(value)).into_response(),
        Err(err) => {
            let (status, label) = classify(&err);
            err_response(status, label)
        }
    }
}

/// 阻塞任务的统一收尾：JoinError 如实报 INTERNAL，域结果走稳定分类。
pub(super) fn join_reply(
    ran: std::result::Result<wxlike_discovery::Result<serde_json::Value>, tokio::task::JoinError>,
    what: &str,
) -> Response {
    match ran {
        Ok(result) => discovery_reply(result),
        Err(err) => {
            tracing::error!(%err, "discovery {what} 阻塞任务异常结束");
            err_response(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL")
        }
    }
}
