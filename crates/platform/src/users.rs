//! **handler 层**（`users`）：路由 + 提取器 + 响应组装。
//! 不碰 SQL——`crate::domain::repo` 对本模块不可见。

use crate::auth::{Authed, OptionalAuthed};
use crate::error::{ApiError, PlatformError};
use crate::extract::{ApiJson, PeerAddr};
use crate::validate;
use crate::PlatformState;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;

use crate::domain::profile_visibility::ProfileView;
use crate::domain::users::{auth_reply, client_key, AuthReply, Credentials, Profile, ProfilePatch};

pub fn routes() -> Router<PlatformState> {
    Router::new()
        .route("/api/register", post(register))
        .route("/api/login", post(login))
        .route("/api/2fa/enable", post(totp_enable))
        .route("/api/2fa/confirm", post(totp_confirm))
        .route("/api/2fa/disable", post(totp_disable))
        .route("/api/me", get(me))
        .route("/api/profile", put(update_profile))
        .route("/api/profile/avatar", post(set_avatar))
        .route("/api/profile/{user_id}", get(public_profile))
        .route("/api/logout", post(logout))
}

async fn register(
    State(platform): State<PlatformState>,
    PeerAddr(peer): PeerAddr,
    headers: axum::http::HeaderMap,
    ApiJson(req): ApiJson<Credentials>,
) -> std::result::Result<(StatusCode, Json<AuthReply>), ApiError> {
    // P4 风控：注册按来源限流；命中挑战则必须过人机校验（428 让客户端取题）。
    // 来源默认取真实 peer（issue #19），没有时按账号名计数。
    let client = client_key(peer, &headers, platform.options().trust_proxy);
    let register_key = client
        .clone()
        .unwrap_or_else(|| format!("name:{}", req.name));
    let captcha = req
        .captcha()
        .map(|(id, answer)| (id.to_string(), answer.to_string()));
    let name = req.name;
    let password = req.password;
    let device_id = req.device_id;
    let device_name = req.device_name;
    let client_for_task = client.clone();
    let session_ttl = platform.options().session_ttl_ms;
    platform
        .risk_gate(
            wxlike_risk::Action::Register,
            &register_key,
            captcha
                .as_ref()
                .map(|(id, answer)| (id.as_str(), answer.as_str())),
        )
        .await?;
    let user_id = platform.register(&name, &password).await?;
    platform.risk_record(wxlike_risk::Action::Register, &register_key)?;
    let token = platform
        .create_session_for_device(
            &user_id,
            session_ttl,
            &device_id,
            &device_name,
            client_for_task.as_deref().unwrap_or(""),
        )
        .await?;
    let reply = auth_reply(&platform, user_id, token, "").await;
    Ok((StatusCode::OK, Json(reply)))
}

/// 重新 enroll 时要求带上**当前第二因子或密码**（issue #5）。
///
/// 两者都可空：首次 enroll（还没启用）不需要任何凭据——那时候也没什么可保护
/// 的；但**已启用**之后必须证明是本人，否则持有 Bearer 的人可以直接把
/// `totp_enabled` 清成 0，二次认证就没了。
#[derive(Deserialize, Default)]
pub struct TotpEnroll {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub password: String,
}

async fn totp_enable(
    State(platform): State<PlatformState>,
    authed: Authed,
    ApiJson(body): ApiJson<TotpEnroll>,
) -> std::result::Result<Json<serde_json::Value>, ApiError> {
    let actor = authed.user_id.clone();
    let code = body.code;
    let password = body.password;
    let secret = async {
        let p = &platform;
        if p.totp_enabled(&actor).await? {
            if !p.confirm_identity(&actor, &code, &password).await? {
                p.audit(&actor, "user.2fa.re_enroll", &actor, "denied")
                    .await;
                return Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "re-enrolling 2FA requires the current code or password",
                ));
            }
            p.audit(&actor, "user.2fa.re_enroll", &actor, "ok").await;
        }
        p.totp_enable(&actor).await.map_err(ApiError::from)
    }
    .await?;
    Ok(Json(serde_json::json!({ "secret": secret })))
}

#[derive(Deserialize)]
struct TotpCode {
    code: String,
}

async fn totp_confirm(
    State(platform): State<PlatformState>,
    authed: Authed,
    ApiJson(body): ApiJson<TotpCode>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    let code = body.code;
    async {
        let p = &platform;
        p.totp_confirm(&actor, &code).await
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn totp_disable(
    State(platform): State<PlatformState>,
    authed: Authed,
    ApiJson(body): ApiJson<TotpCode>,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    let code = body.code;
    async {
        let p = &platform;
        p.totp_disable(&actor, &code).await
    }
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

struct LoginAttempt {
    account_key: String,
    client: Option<String>,
    captcha: Option<(String, String)>,
    name: String,
    password: String,
    totp_code: Option<String>,
    device_id: String,
    device_name: String,
    session_ttl: u64,
}

async fn login(
    State(platform): State<PlatformState>,
    PeerAddr(peer): PeerAddr,
    headers: axum::http::HeaderMap,
    ApiJson(req): ApiJson<Credentials>,
) -> std::result::Result<(StatusCode, Json<AuthReply>), ApiError> {
    // 失败计数按账号 + 来源双键：只按账号会被"换号撞库"绕过，只按来源会
    // 让同一 NAT 后的正常用户互相连坐——两个键都记，取更严的那个。
    let account_key = format!("login:{}", req.name);
    let client = client_key(peer, &headers, platform.options().trust_proxy);
    let captcha = req
        .captcha()
        .map(|(id, answer)| (id.to_string(), answer.to_string()));
    let attempt = LoginAttempt {
        account_key,
        client,
        captcha,
        name: req.name,
        password: req.password,
        totp_code: req.totp_code,
        device_id: req.device_id,
        device_name: req.device_name,
        session_ttl: platform.options().session_ttl_ms,
    };
    let reply = login_inner(&platform, attempt).await?;
    Ok((StatusCode::OK, Json(reply)))
}

/// 登录失败：账号键与来源键都记，再留审计；返回 `Ok` 让调用方决定 HTTP 错误。
async fn login_failed(
    p: &crate::Platform,
    attempt: &LoginAttempt,
    reason: &str,
) -> std::result::Result<(), ApiError> {
    p.risk_record(wxlike_risk::Action::Login, &attempt.account_key)?;
    if let Some(c) = attempt.client.as_deref() {
        p.risk_record(wxlike_risk::Action::Login, c)?;
    }
    p.audit(&attempt.name, "user.login", "", reason).await;
    Ok(())
}

/// 登录前置风控：账号键 + 来源键都过闸，验证码按需带上。
async fn login_risk_gate(
    p: &crate::Platform,
    attempt: &LoginAttempt,
) -> std::result::Result<(), ApiError> {
    let mut checks = vec![(wxlike_risk::Action::Login, attempt.account_key.as_str())];
    if let Some(c) = attempt.client.as_deref() {
        checks.push((wxlike_risk::Action::Login, c));
    }
    p.risk_gate_many(
        &checks,
        attempt
            .captcha
            .as_ref()
            .map(|(id, answer)| (id.as_str(), answer.as_str())),
    )
    .await?;
    Ok(())
}

/// 登录主流程：风控 → 口令 → TOTP → 清计数 → 建会话。
///
/// 顺序不能动：**全部因子通过之后才清空失败计数**（issue #6）。先清再验
/// TOTP 会让知道密码的人用错误 6 位码无限尝试，等于 TOTP 没有失败限流。
async fn login_inner(
    p: &crate::Platform,
    attempt: LoginAttempt,
) -> std::result::Result<AuthReply, ApiError> {
    login_risk_gate(p, &attempt).await?;
    let verified = p
        .verify_credentials(&attempt.name, &attempt.password)
        .await?;
    let Some(user_id) = verified else {
        login_failed(p, &attempt, "failed").await?;
        return Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "invalid credentials",
        ));
    };
    if let Err(err) = p
        .totp_check_login(&user_id, attempt.totp_code.as_deref())
        .await
    {
        login_failed(p, &attempt, "totp_failed").await?;
        return Err(err.into());
    }
    p.risk_clear(wxlike_risk::Action::Login, &attempt.account_key)?;
    if let Some(c) = attempt.client.as_deref() {
        p.risk_clear(wxlike_risk::Action::Login, c)?;
    }
    let token = p
        .create_session_for_device(
            &user_id,
            attempt.session_ttl,
            &attempt.device_id,
            &attempt.device_name,
            attempt.client.as_deref().unwrap_or(""),
        )
        .await?;
    p.audit(&user_id, "user.login", &user_id, "ok").await;
    Ok(auth_reply(p, user_id, token, &attempt.device_id).await)
}

async fn me(
    State(platform): State<PlatformState>,
    authed: Authed,
) -> std::result::Result<Json<Profile>, ApiError> {
    let actor = authed.user_id.clone();
    let profile = async {
        let p = &platform;
        p.profile_of(&actor).await
    }
    .await?;
    Ok(Json(profile))
}

async fn update_profile(
    State(platform): State<PlatformState>,
    authed: Authed,
    ApiJson(patch): ApiJson<ProfilePatch>,
) -> std::result::Result<Json<Profile>, ApiError> {
    let changed = patch.changed_fields();
    if changed.is_empty() {
        // 六个字段（name/avatar/signature/gender/region/phone）都没给：
        // 更可能是客户端漏了字段，而不是"故意什么都不改"。
        // 回一个 200 + 原样资料会把这次调用记成一次成功的 profile.update。
        return Err(ApiError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "empty profile patch",
        ));
    }
    let actor = authed.user_id.clone();
    let profile = async {
        let p = &platform;
        let profile = p.update_profile(&actor, &patch).await?;
        // 审计记**改了哪些字段**，不记改成什么：昵称/签名/头像路径都是个人数据。
        p.audit(&actor, "profile.update", "profile", &changed.join(","))
            .await;
        Ok::<_, crate::PlatformError>(profile)
    }
    .await?;
    Ok(Json(profile))
}

#[derive(Deserialize)]
struct AvatarBody {
    /// 本人经 `/api/v1/uploads` 会话分片上传完成的对象 id（sha256 hex）。
    media_id: String,
}

/// `POST /api/profile/avatar`：把本人上传完成的图片对象设为头像。
///
/// #683：媒体上传/下载统一到 `/api/v1/*`（wxlike-media）；领域层
/// [`crate::Platform::set_avatar`] 经 media 资产端口校验对象存在、属主是本人、
/// MIME 为 `image/*`，并登记公开头像引用。失败分别返回明确 code
/// （`MEDIA_NOT_FOUND` / `MEDIA_NOT_OWNER` / `MEDIA_TYPE_NOT_ALLOWED`），
/// 而不是 200 空对象。成功返回更新后的本人 profile（含 gender/region/phone）。
async fn set_avatar(
    State(platform): State<PlatformState>,
    authed: Authed,
    ApiJson(body): ApiJson<AvatarBody>,
) -> std::result::Result<Json<Profile>, ApiError> {
    let actor = authed.user_id.clone();
    let media_id = body.media_id;
    let profile = async {
        let p = &platform;
        p.set_avatar(&actor, &media_id).await.map_err(|e| match e {
            PlatformError::NotFound => ApiError::with_code(
                StatusCode::NOT_FOUND,
                "媒体不存在或已被删除",
                "MEDIA_NOT_FOUND",
            ),
            PlatformError::Forbidden => ApiError::with_code(
                StatusCode::FORBIDDEN,
                "只能使用本人上传的媒体作为头像",
                "MEDIA_NOT_OWNER",
            ),
            PlatformError::BadInput(_) => ApiError::with_code(
                StatusCode::BAD_REQUEST,
                "仅支持 image/* 类型的媒体作为头像",
                "MEDIA_TYPE_NOT_ALLOWED",
            ),
            other => ApiError::from(other),
        })
    }
    .await?;
    Ok(Json(profile))
}

/// `GET /api/profile/{user_id}`（S-01/IR-071）。
///
/// 鉴权与字段可见性**不在 handler 里判断**：可选会话提取器只负责取出
/// `Option<actor>`，真正的访问决策（匿名统一 401、关系角色、字段投影）全部在
/// `crate::Platform::profile_view` 这一个权限判定点。匿名请求在查库前即被
/// 拒绝，existing/nonexistent 目标响应一致，不泄露存在性。
async fn public_profile(
    State(platform): State<PlatformState>,
    OptionalAuthed(authed): OptionalAuthed,
    Path(user_id): Path<String>,
) -> std::result::Result<Json<ProfileView>, ApiError> {
    let user_id = validate::id(&user_id)?.to_string();
    let viewer = authed.map(|a| a.user_id);
    let view = async {
        let p = &platform;
        p.profile_view(viewer.as_deref(), &user_id)
            .await
            .map_err(ApiError::from)
    }
    .await?;
    Ok(Json(view))
}

async fn logout(
    State(platform): State<PlatformState>,
    authed: Authed,
) -> std::result::Result<StatusCode, ApiError> {
    let actor = authed.user_id.clone();
    let token = authed.token;
    // P2-1：原子登出——同事务删 sessions + identity_session_meta +
    // refresh 链 + step-up，避免只删 access 行导致旧 refresh 仍可续期。
    platform.logout_current_session(&actor, &token).await?;
    platform.audit(&actor, "user.logout", "", "").await;
    Ok(StatusCode::NO_CONTENT)
}
