//! 命令审计：**每个带 `X-Wxlike-Command` 的请求都落一条**。
//!
//! 为什么放在中间件而不是各 handler 里：写命令有十几个入口（建群、拉人、踢人…），
//! 每个都手写一次 `audit()` 一定会漏。中间件只有一个地方，漏不掉。
//!
//! 为什么用请求头而不是 URL 参数：命令 id 是调用方的语义，不是资源路径。
//! 同一个 `POST /api/groups` 既可能是人点按钮，也可能是 agent 执行
//! `group.create`——只有调用方知道。
//!
//! 审计记录形状：`action = "cmd.<id>"`，`target = 请求路径`，
//! `detail = "status=200 method=POST"`。actor 是 token 解析出的用户。
//!
//! #654 HIGH 9：**未鉴权请求不写命令审计**。旧实现对匿名 `X-Wxlike-Command`
//! 也落一条空 actor 记录，任意匿名者可反复灌库、伪造 `cmd.*` 日志；现在无有效
//! 会话时只 `next.run`（handler 会 401），不持久化。已认证请求（含被 4xx/5xx
//! 拒绝的写命令）仍如实留痕——审计的价值在于"它试过但被拒了"。

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::Response;

use crate::{AccountSessionsAsync as _, PlatformState};

/// 调用方声明"这条请求是执行哪条命令"的头。
pub const COMMAND_HEADER: &str = "x-wxlike-command";

pub async fn command_audit(
    State(platform): State<PlatformState>,
    req: Request,
    next: Next,
) -> Response {
    let Some(command) = req
        .headers()
        .get(COMMAND_HEADER)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
    else {
        return next.run(req).await;
    };
    // 命令头长度上限：避免超大 `action` 字符串灌入审计表（请求仍照常放行）。
    if command.len() > 64 {
        return next.run(req).await;
    }

    // 解析规则与 `Authed` 共用一份（`wxlike_types::Bearer`）：这里曾经
    // 自己写了一遍 `strip_prefix("Bearer ")`，大小写敏感，于是
    // `Authorization: bearer abc` 在审计里记成空 actor，而同一个请求
    // 在 handler 里是被认出来的。
    let token = req
        .headers()
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(wxlike_types::Bearer::parse)
        .map(|presented| presented.token().to_string());
    let actor = match token {
        Some(token) => match platform.clone().lookup_token_async(&token).await {
            Ok(Some(actor)) => actor,
            Ok(None) => String::new(),
            Err(err) => {
                // 会话查询失败按未鉴权处理（不写空 actor 审计），但显式告警，
                // 不用 `.ok().flatten().unwrap_or_default()` 静默吞错（#657）。
                tracing::warn!(%err, "命令审计解析 actor 失败，按未鉴权处理");
                String::new()
            }
        },
        None => String::new(),
    };
    let path = req.uri().path().to_string();
    let method = req.method().to_string();

    let response = next.run(req).await;

    // 未鉴权（无有效会话）不持久化命令行：请求本身会被 handler 以 401 拒绝，
    // 空 actor 留痕只会成为灌库/伪造 `cmd.*` 日志的面（#654 HIGH 9）。
    if actor.is_empty() {
        return response;
    }
    let action = format!("cmd.{command}");
    let detail = format!("status={} method={method}", response.status().as_u16());
    if let Err(err) = async {
        let p = &platform;
        p.audit(&actor, &action, &path, &detail).await;
        Ok::<(), crate::PlatformError>(())
    }
    .await
    {
        // 审计写失败不改变响应（审计是增强，不是可用性单点），但必须显式告警。
        tracing::warn!(%err, "命令审计落库失败");
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tower::ServiceExt as _;

    use crate::params;
    use crate::Platform;

    async fn cmd_audit_count(p: &Platform, action: &str) -> i64 {
        let conn = p.db().acquire();
        conn.query_row(
            "SELECT COUNT(*) FROM audit_log WHERE action = ?1",
            params![action],
            |row| row.get::<_, i64>(0),
        )
        .await
        .expect("count audit rows")
    }

    /// #654 HIGH 9：未鉴权的 `X-Wxlike-Command` 不得落审计——否则匿名者可反复
    /// 灌库、伪造 `cmd.*` 日志。请求仍放行到 handler（由认证闸返回 401）。
    #[tokio::test]
    async fn anonymous_command_header_is_not_audited() {
        let p = std::sync::Arc::new(Platform::in_memory().expect("in-memory platform"));
        let router = Platform::router(p.clone());

        let req = Request::builder()
            .method("GET")
            .uri("/api/me")
            .header(COMMAND_HEADER, "probe.anon")
            .body(Body::empty())
            .expect("request");
        let resp = router.clone().oneshot(req).await.expect("oneshot");
        assert!(
            resp.status().is_client_error(),
            "匿名请求应被认证闸拒绝，实际 {}",
            resp.status()
        );
        assert_eq!(
            cmd_audit_count(p.as_ref(), "cmd.probe.anon").await,
            0,
            "未鉴权命令头不得写 audit_log（防灌库/伪造日志）"
        );
    }

    /// 正面对照：已认证请求带命令头必须留痕，防止上面的负向测试因中间件整体
    /// 失效而空转（断言 0 行却其实是审计层没挂上）。
    #[tokio::test]
    async fn authenticated_command_header_is_audited() {
        let p = std::sync::Arc::new(Platform::in_memory().expect("in-memory platform"));
        let uid = p.register("alice", "pw").await.expect("register");
        let token = p.create_session(&uid, 60_000).await.expect("session");
        let router = Platform::router(p.clone());

        let req = Request::builder()
            .method("GET")
            .uri("/api/me")
            .header(axum::http::header::AUTHORIZATION, format!("Bearer {token}"))
            .header(COMMAND_HEADER, "probe.auth")
            .body(Body::empty())
            .expect("request");
        let resp = router.clone().oneshot(req).await.expect("oneshot");
        assert_eq!(
            resp.status(),
            StatusCode::OK,
            "已认证请求应放行，实际 {}",
            resp.status()
        );
        assert_eq!(
            cmd_audit_count(p.as_ref(), "cmd.probe.auth").await,
            1,
            "已认证命令必须落一条审计"
        );
    }
}
