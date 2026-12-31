//! 域挂载的公共前置：会话鉴权 / JSON 解析 / 稳定错误形状。
//!
//! commerce/discovery/ai 三个挂载原本各自抄了一份同样的鉴权 /
//! err_response / parse_json——质量闸门的跨文件重复窗口把它们抓了出来。
//! 语义只有一份：**actor 只来自平台 sessions 表，不信请求体自报**；
//! 错误只回稳定分类字符串，不回显内部细节。
//!
//! #636 P1/P2：旧的 `actor_of` 把 DB 故障 `.ok().flatten()` 折叠成 `None`，
//! 调用方一律回 401，掩盖了存储故障。现在统一走 [`actor_of_checked`]
//! （`Ok(None)`=无效凭据→401，`Err`=存储故障→500）或 [`actor_or_response`]
//! （直接返回装箱 `Response`）；[`authed_json`] 在此基础上再解析 JSON。
//! 这些 helper 是原生 async：PostgreSQL 直接 `await sqlx` 查询，SQLite 由平台
//! 内部投到 blocking pool，不在 Tokio worker 上同步阻塞。

use axum::body::Bytes;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use wxlike_platform::{AccountSessionsAsync as _, Authed, PlatformError, PlatformState};

/// 会话鉴权严格版：缺失/无效凭据 → `Ok(None)`（调用方回 401）；平台存储故障 →
/// `Err`（调用方应回 500，不能把 DB 故障折叠成 401，#636 P1 错误保真）。
pub(crate) async fn actor_of_checked(
    platform: &PlatformState,
    headers: &HeaderMap,
) -> Result<Option<String>, PlatformError> {
    let Some(token) = Authed::bearer_from(headers) else {
        return Ok(None);
    };
    platform.clone().lookup_token_async(token).await
}

/// 把 [`actor_of_checked`] 的结果归一为 HTTP 前置响应：
/// * `Ok(Some(actor))` → 成功，返回 actor；
/// * `Ok(None)`（缺凭据 / 无效会话）→ `Err(401)`；
/// * `Err(_)`（平台存储故障）→ `Err(500)`，**不折叠成 401**（#636 P1 错误保真）。
///
/// 抽成纯函数便于单测：无需真实数据库即可锁定 401/500 分流。
pub(crate) fn classify_actor_result(
    result: Result<Option<String>, PlatformError>,
) -> Result<String, Box<Response>> {
    match result {
        Ok(Some(actor)) => Ok(actor),
        Ok(None) => Err(Box::new(err_response(
            StatusCode::UNAUTHORIZED,
            "UNAUTHORIZED",
        ))),
        Err(_) => Err(Box::new(err_response(
            StatusCode::INTERNAL_SERVER_ERROR,
            "INTERNAL",
        ))),
    }
}

/// HTTP 处理器前置鉴权：成功返回 actor；无凭据/无效 → `Err(401)`；存储故障 →
/// `Err(500)`。供身份/commerce 等在 #636 范围内的挂载使用。
///
/// `Err` 装箱：axum `Response` 超过 clippy `result_large_err` 阈值，错误是冷路径。
pub(crate) async fn actor_or_response(
    platform: &PlatformState,
    headers: &HeaderMap,
) -> Result<String, Box<Response>> {
    classify_actor_result(actor_of_checked(platform, headers).await)
}

/// 稳定错误形状：`{"error": "<分类>"}`。只回分类，不回显内部细节。
pub(crate) fn err_response(status: StatusCode, label: &str) -> Response {
    (status, Json(serde_json::json!({"error": label}))).into_response()
}

/// 请求体 JSON 解析：空体 = `{}`（动作面允许无参）；坏 JSON = `None` → 400。
pub(crate) fn parse_json(body: &Bytes) -> Option<serde_json::Value> {
    if body.is_empty() {
        return Some(serde_json::json!({}));
    }
    serde_json::from_slice(body).ok()
}

/// 为落盘文件生成进程内唯一的临时路径（pid + 纳秒），避免多线程/多进程共用固定
/// `.tmp` 名互相覆盖（#636 P2 多节点/并发状态）。写后仍由调用方 `rename` 原子替换；
/// 同一进程内的写串行由各 store 自己的 Mutex 保证，跨进程靠 pid 区分。
pub(crate) fn unique_tmp_path(path: &std::path::Path) -> std::path::PathBuf {
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("state");
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    path.with_file_name(format!(".{file_name}.tmp.{}.{nanos}", std::process::id()))
}

/// 会话 + JSON 的公共前置：一次拿齐 actor 与 payload，失败即回响应。
/// 三个挂载的 handler 开头不再各抄八行。
///
/// `Err` 装箱：axum `Response` 本体超过 clippy `result_large_err` 的 128 字节
/// 阈值；错误是冷路径（鉴权失败/坏输入才走），装箱不影响热路径。
pub(crate) async fn authed_json(
    platform: &PlatformState,
    headers: &HeaderMap,
    body: &Bytes,
) -> Result<(String, serde_json::Value), Box<Response>> {
    // 区分无效凭据（401）与平台存储故障（500），不把 DB 错误折叠成 401（#636 P1）。
    let actor = classify_actor_result(actor_of_checked(platform, headers).await)?;
    let Some(payload) = parse_json(body) else {
        return Err(Box::new(err_response(StatusCode::BAD_REQUEST, "BAD_INPUT")));
    };
    Ok((actor, payload))
}

#[cfg(test)]
mod tests {
    use super::classify_actor_result;
    use axum::http::StatusCode;
    use wxlike_platform::PlatformError;

    /// 缺凭据 / 无效会话（`Ok(None)`）必须是 401，不能与存储故障混淆。
    #[tokio::test]
    async fn classify_invalid_credential_is_401() {
        let err = classify_actor_result(Ok(None)).expect_err("None 必须被拒绝");
        assert_eq!(err.status(), StatusCode::UNAUTHORIZED);
    }

    /// 平台存储故障（`Err`）必须保真为 500，不能被旧 `actor_of` 折叠成 401（#636）。
    #[tokio::test]
    async fn classify_storage_failure_is_500_not_401() {
        let err = classify_actor_result(Err(PlatformError::Storage("db down".into())))
            .expect_err("存储故障必须返回错误响应");
        assert_eq!(err.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }

    /// 有效会话返回 actor，不产生错误响应。
    #[tokio::test]
    async fn classify_valid_session_returns_actor() {
        let actor = classify_actor_result(Ok(Some("alice".to_string()))).expect("有效会话");
        assert_eq!(actor, "alice");
    }
}
