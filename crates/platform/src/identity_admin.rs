//! **handler 层**（`identity_admin`）：G02-09 账户治理的管理端 HTTP 面。
//!
//! 与 `crates/admin/src/identity.rs::HttpPort` 的转发路径**逐字对应**（集成
//! 请求 REQ-G00-governance-http-mount）：adminx 经 `Upstream::call` 发
//! `x-admin-token` + `x-admin-actor`，这四个写端点 + 一个元数据视图就挂在这里。
//!
//! # 鉴权（与静态管理面的差别）
//!
//! `x-admin-token` 在这里**不是**静态密钥，而是 identity 域签发的
//! **Admin audience 会话令牌**：域函数内部的 `authenticate_operator` 走
//! `session::authenticate(.., Audience::Admin)`（G02-01 受众分离，普通用户
//! 令牌进不来）。四个 identity 端点把令牌原样交给域做服务端二次鉴权；
//! 群治理端点的域函数（relations）不带令牌参数，鉴权在本 handler 先行。
//! 与 `/api/admin/reports` 的 `AdminAuth`（静态 `admin_ok`）是两套口径，
//! 互不通用——静态密钥不是会话，会话不是静态密钥。
//!
//! # ADR-28
//!
//! 域 API 纯同步（`&Connection` 进、`Result` 出），整段包进
//! `spawn_blocking`；连接锁在闭包里拿、闭包里放，async handler 不跨 await
//! 持锁。端口（联动/计数）走平台侧第二条连接，见 `domain::governance`。
//!
//! # 错误形状
//!
//! 沿平台惯例：错误只回稳定分类与可行动消息（`ApiError`），不回显内部细节；
//! identity/relations 的错误映射随治理编排一起收进
//! `domain::identity_admin`，handler 只负责 HTTP 形状与 `spawn_blocking`。

use axum::extract::{Path, State};
use axum::http::{header, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;

use crate::auth::AdminAuthSession;
use crate::error::ApiError;
use crate::extract::ApiJson;
use crate::PlatformState;
use wxlike_identity::governance::{GovernCommand, GovernEffect};
use wxlike_relations::governance::{GroupGovernCommand, GroupGovernEffect};

pub fn routes() -> Router<PlatformState> {
    Router::new()
        .route("/api/admin/identity/users/{id}/suspend", post(suspend_user))
        .route(
            "/api/admin/identity/users/{id}/unsuspend",
            post(unsuspend_user),
        )
        .route(
            "/api/admin/identity/devices/{id}/revoke",
            post(revoke_device),
        )
        .route("/api/admin/identity/groups/{id}/govern", post(govern_group))
        .route(
            "/api/admin/identity/users/{id}/privacy/{kind}",
            post(privacy_start),
        )
        .route(
            "/api/admin/identity/users/{id}/privacy/jobs/{job}",
            get(privacy_job),
        )
        .route(
            "/api/admin/identity/users/{id}/privacy/jobs/{job}/artifact",
            get(privacy_artifact),
        )
        .route("/api/admin/identity/users/{id}", get(user_metadata_view))
        .route(
            "/api/admin/identity/devices/{id}",
            get(device_metadata_view),
        )
        .route("/api/admin/identity/groups/{id}", get(group_metadata_view))
}

/// spawn_blocking 的 JoinError：阻塞任务 panic/被取消时结论不可信，
/// 一律 500 并落日志（与 admin `offload` 同口径）。
fn join_err(err: tokio::task::JoinError) -> ApiError {
    tracing::error!(%err, "治理阻塞任务异常结束");
    ApiError::new(StatusCode::INTERNAL_SERVER_ERROR, "governance task aborted")
}

#[derive(Deserialize)]
pub struct SuspendBody {
    pub reason: String,
    #[serde(default)]
    pub until_ms: Option<i64>,
    pub actor: String,
    #[serde(default)]
    pub trace: String,
}

#[derive(Deserialize)]
pub struct ReasonBody {
    pub reason: String,
    pub actor: String,
    #[serde(default)]
    pub trace: String,
}

#[derive(Deserialize)]
pub struct GroupGovernBody {
    pub reason: String,
    pub actor: String,
    #[serde(default)]
    pub trace: String,
    /// `freeze` / `unfreeze` / `transfer` / `dissolve`（域侧封闭集合）。
    pub action: String,
    /// 仅 `transfer` 用：新群主 user_id（adminx 当前未透传，见集成请求 note）。
    #[serde(default)]
    pub new_owner: Option<String>,
}

fn command(target: String, body: SuspendBody) -> GovernCommand {
    GovernCommand {
        target,
        reason: body.reason,
        until_ms: body.until_ms,
        actor: body.actor,
        trace: body.trace,
        verb: None,
        new_owner: None,
    }
}

fn command_from_reason(target: String, body: ReasonBody) -> GovernCommand {
    GovernCommand {
        target,
        reason: body.reason,
        until_ms: None,
        actor: body.actor,
        trace: body.trace,
        verb: None,
        new_owner: None,
    }
}

/// `POST /api/admin/identity/users/{id}/suspend`：封禁（`until_ms` 缺省永久）。
/// 域内即时撤销该用户全部会话；平台镜像与事件经端口执行。
async fn suspend_user(
    State(platform): State<PlatformState>,
    Path(id): Path<String>,
    operator: AdminAuthSession,
    ApiJson(body): ApiJson<SuspendBody>,
) -> Result<Json<GovernEffect>, ApiError> {
    let cmd = command(id, body);
    let ran =
        tokio::task::spawn_blocking(move || platform.admin_suspend(&operator.token, &cmd)).await;
    match ran {
        Ok(Ok(effect)) => Ok(Json(effect)),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(join_err(err)),
    }
}

/// `POST /api/admin/identity/users/{id}/unsuspend`：解封（可逆，留痕）。
async fn unsuspend_user(
    State(platform): State<PlatformState>,
    Path(id): Path<String>,
    operator: AdminAuthSession,
    ApiJson(body): ApiJson<ReasonBody>,
) -> Result<Json<GovernEffect>, ApiError> {
    let cmd = command_from_reason(id, body);
    let ran =
        tokio::task::spawn_blocking(move || platform.admin_unsuspend(&operator.token, &cmd)).await;
    match ran {
        Ok(Ok(effect)) => Ok(Json(effect)),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(join_err(err)),
    }
}

/// `POST /api/admin/identity/devices/{id}/revoke`：撤销设备
/// （同事务作废该设备的会话/刷新链/step-up）。
async fn revoke_device(
    State(platform): State<PlatformState>,
    Path(id): Path<String>,
    operator: AdminAuthSession,
    ApiJson(body): ApiJson<ReasonBody>,
) -> Result<Json<GovernEffect>, ApiError> {
    let cmd = command_from_reason(id, body);
    let ran =
        tokio::task::spawn_blocking(move || platform.admin_revoke_device(&operator.token, &cmd))
            .await;
    match ran {
        Ok(Ok(effect)) => Ok(Json(effect)),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(join_err(err)),
    }
}

/// `POST /api/admin/identity/groups/{id}/govern`：群治理
/// （freeze/unfreeze/transfer/dissolve）。audience 鉴权、域调用与群缓存失效
/// 都在 `domain::identity_admin`，handler 只负责 HTTP 形状与阻塞边界。
async fn govern_group(
    State(platform): State<PlatformState>,
    Path(id): Path<String>,
    operator: AdminAuthSession,
    ApiJson(body): ApiJson<GroupGovernBody>,
) -> Result<Json<GroupGovernEffect>, ApiError> {
    let action = wxlike_relations::governance::GroupAction::parse(&body.action)
        .ok_or_else(|| ApiError::unprocessable("bad input: unknown action"))?;
    let cmd = GroupGovernCommand {
        group_id: id,
        action,
        reason: body.reason,
        actor: body.actor,
        trace: body.trace,
        new_owner: body.new_owner,
    };
    let ran =
        tokio::task::spawn_blocking(move || platform.admin_govern_group(&operator.token, &cmd))
            .await;
    match ran {
        Ok(Ok(effect)) => Ok(Json(effect)),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(join_err(err)),
    }
}

#[derive(Deserialize)]
pub struct PrivacyStartBody {
    pub reason: String,
    pub actor: String,
    #[serde(default)]
    pub trace: String,
}

/// `POST /api/admin/identity/users/{id}/privacy/{export|delete}`：管理端发起隐私作业。
///
/// 导出只排队，打包由域侧 worker 完成；注销当场撤销全部会话并在事务里清数据。
/// 响应带作业 handle，管理端必须拿它去复读终态，不能凭 202 就标记完成。
async fn privacy_start(
    State(platform): State<PlatformState>,
    Path((id, kind)): Path<(String, String)>,
    operator: AdminAuthSession,
    ApiJson(body): ApiJson<PrivacyStartBody>,
) -> Result<Json<crate::domain::identity_admin::AdminPrivacyJobView>, ApiError> {
    let ran = tokio::task::spawn_blocking(move || {
        platform.admin_privacy_start(
            &operator.token,
            &id,
            &kind,
            &body.actor,
            &body.reason,
            &body.trace,
        )
    })
    .await;
    match ran {
        Ok(Ok(view)) => Ok(Json(view)),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(join_err(err)),
    }
}

/// `GET /api/admin/identity/users/{id}/privacy/jobs/{job}`：复读作业终态。
async fn privacy_job(
    State(platform): State<PlatformState>,
    Path((id, job)): Path<(String, String)>,
    operator: AdminAuthSession,
) -> Result<Json<crate::domain::identity_admin::AdminPrivacyJobView>, ApiError> {
    let ran =
        tokio::task::spawn_blocking(move || platform.admin_privacy_job(&operator.token, &id, &job))
            .await;
    match ran {
        Ok(Ok(view)) => Ok(Json(view)),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(join_err(err)),
    }
}

/// `GET /api/admin/identity/users/{id}/privacy/jobs/{job}/artifact`：取产物原文。
///
/// 未完成 → 409（`artifact only exists after done`）；产物摘要取不到 → 404。
/// 这条路由**不**落一次性链接：adminx 领到字节后自己按一次性令牌发给申请者。
async fn privacy_artifact(
    State(platform): State<PlatformState>,
    Path((id, job)): Path<(String, String)>,
    operator: AdminAuthSession,
) -> Result<([(axum::http::HeaderName, &'static str); 1], Vec<u8>), ApiError> {
    let token = operator.token.clone();
    let p = platform.clone();
    let sha =
        tokio::task::spawn_blocking(move || p.admin_privacy_artifact_ref(&token, &id, &job)).await;
    let (kind, reference) = match sha {
        Ok(Ok(pair)) => pair,
        Ok(Err(err)) => return Err(err),
        Err(err) => return Err(join_err(err)),
    };
    // 注销的产物是每域清点摘要本身；导出的产物是媒体仓里的内容摘要。
    let bytes = if kind == "delete" {
        reference.into_bytes()
    } else {
        platform
            .admin_job_artifact(&reference)
            .await
            .map_err(ApiError::from)?
    };
    Ok(([(header::CONTENT_TYPE, "application/json")], bytes))
}

/// `GET /api/admin/identity/users/{id}`：管理员元数据视图（白名单投影，
/// 绝不含消息正文）。群数/举报数是跨域计数，经 `UserMetadataPort` 注入。
async fn user_metadata_view(
    State(platform): State<PlatformState>,
    Path(id): Path<String>,
    operator: AdminAuthSession,
) -> Result<Json<wxlike_identity::governance::AdminUserView>, ApiError> {
    let ran =
        tokio::task::spawn_blocking(move || platform.admin_user_view(&operator.token, &id)).await;
    match ran {
        Ok(Ok(view)) => Ok(Json(view)),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(join_err(err)),
    }
}

/// `GET /api/admin/identity/devices/{id}`：设备元数据视图。设备身份密钥材料
/// 不在视图里；只给管理端预览撤销所必需的字段。
async fn device_metadata_view(
    State(platform): State<PlatformState>,
    Path(id): Path<String>,
    operator: AdminAuthSession,
) -> Result<Json<wxlike_identity::governance::AdminDeviceView>, ApiError> {
    let ran =
        tokio::task::spawn_blocking(move || platform.admin_device_view(&operator.token, &id)).await;
    match ran {
        Ok(Ok(view)) => Ok(Json(view)),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(join_err(err)),
    }
}

/// `GET /api/admin/identity/groups/{id}`：群当前状态视图（含冻结/解散态）。
async fn group_metadata_view(
    State(platform): State<PlatformState>,
    Path(id): Path<String>,
    operator: AdminAuthSession,
) -> Result<Json<wxlike_relations::governance::AdminGroupView>, ApiError> {
    let ran =
        tokio::task::spawn_blocking(move || platform.admin_group_view(&operator.token, &id)).await;
    match ran {
        Ok(Ok(view)) => Ok(Json(view)),
        Ok(Err(err)) => Err(err),
        Err(err) => Err(join_err(err)),
    }
}
