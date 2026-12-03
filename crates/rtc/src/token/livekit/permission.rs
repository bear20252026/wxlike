//! LiveKit 侧权限硬闸：[`assert_sidecar_grant_allowed`] /
//! [`assert_participant_kind_allowed`] 与一组 `ensure_*` 校验，以及
//! [`bearer_token`] 提取。
//!
//! 从原 `livekit.rs` 按"权限校验"职责原样搬来；客户端令牌不得带
//! `recorder`/`hidden`/`roomAdmin`/`ingressAdmin` 的硬闸口径不变。

use super::*;

/// ADR-25 硬闸：给**客户端**签的 sidecar 令牌不得带服务端录制能力，也不得带
/// 房间管理权。
///
/// 返回 `Err` 时调用方**不能**再签这枚令牌——LiveKit 的 `recorder`/`hidden`
/// 参与者是 Egress 自动录制的唯一入口，`roomAdmin` 则会让 sidecar 里长出
/// 第二套房间事实（静音/踢人/录制状态对不齐）。
///
/// 注意作用域：这道闸只管 [`LiveKitIssuer::issue`] 的签发路径。服务端自己的
/// API 令牌（要调 sidecar 的 RoomService）另有 [`ensure_admin_permission`] 等
/// 判定，那是"服务对服务"的信任边界，与"给客户端放行"是两回事。
pub fn assert_sidecar_grant_allowed(grant: &VideoGrant) -> Result<(), TokenError> {
    if grant.recorder || grant.hidden {
        return Err(TokenError::ServerEgressGrantForbidden);
    }
    if grant.room_admin || grant.ingress_admin {
        return Err(TokenError::SidecarAdminForbidden);
    }
    if !grant.can_publish_sources.is_empty() {
        // 我们不下发 TrackSource 白名单：一旦下发，判定就落到 sidecar 侧的
        // `livekit/protocol` 里（本 checkout 未含其源码），房间事实会分叉。
        return Err(TokenError::GrantMismatch);
    }
    Ok(())
}

/// 参与者种类的硬闸：`EGRESS`（服务端录制器）与 `INGRESS`（外部注入源）都不
/// 是 wxlike 客户端该有的身份。上游把 `kind` 当自由字符串写进 claims
/// （`Claims::kind`），服务端据此决定 `IsRecorder`/`IsDependent`
/// （`pkg/rtc/participant.go:605-622`），所以只封 `video.recorder` 不够——
/// `kind = "egress"` 同样会打开 Egress 语义。
pub fn assert_participant_kind_allowed(kind: &str) -> Result<(), TokenError> {
    // 上游的正常客户端令牌就是不写 `kind`（`Claims::kind` 为空即不序列化），
    // 所以空串等价于 STANDARD；其余一律拒签，认不出来也拒（fail closed）。
    if kind.is_empty()
        || matches!(
            ParticipantKind::from_claim(kind),
            Some(ParticipantKind::Standard)
        )
    {
        return Ok(());
    }
    Err(TokenError::ParticipantKindForbidden(kind.to_string()))
}

// ---- 以下 `ensure_*` 判定逐条对应服务端 `pkg/service/auth.go` ----
//
// 上游这些函数从 `context` 里取 grants；我们没有 Go 的 context，改成显式收
// `Option<&AccessClaims>`（`None` 就是上游 `claims == nil` 的那一支，单独报
// [`TokenError::NoGrants`]，不折成 `PermissionDenied`）。判定条件与顺序照抄。

/// `pkg/service/auth.go:172-185` `EnsureJoinPermission`：只有 `roomJoin` 为真
/// 才允许入房，并把授权的房间名交回调用方（房间名以令牌为准，不以请求参数为准）。
pub fn ensure_join_permission(claims: Option<&AccessClaims>) -> Result<String, TokenError> {
    let claims = claims.ok_or(TokenError::NoGrants)?;
    if !claims.video.room_join {
        return Err(TokenError::PermissionDenied);
    }
    Ok(claims.video.room.clone())
}

/// `pkg/service/auth.go:187-198` `EnsureAdminPermission`：既要 `roomAdmin`，
/// 又必须正好是令牌里那间房——一把 admin 钥匙不能开所有门。
pub fn ensure_admin_permission(
    claims: Option<&AccessClaims>,
    room: &str,
) -> Result<(), TokenError> {
    let claims = claims.ok_or(TokenError::NoGrants)?;
    if !claims.video.room_admin || claims.video.room != room {
        return Err(TokenError::PermissionDenied);
    }
    Ok(())
}

/// `pkg/service/auth.go:200-206` `EnsureCreatePermission`。
pub fn ensure_create_permission(claims: Option<&AccessClaims>) -> Result<(), TokenError> {
    let claims = claims.ok_or(TokenError::NoGrants)?;
    if !claims.video.room_create {
        return Err(TokenError::PermissionDenied);
    }
    Ok(())
}

/// `pkg/service/auth.go:208-214` `EnsureListPermission`。
pub fn ensure_list_permission(claims: Option<&AccessClaims>) -> Result<(), TokenError> {
    let claims = claims.ok_or(TokenError::NoGrants)?;
    if !claims.video.room_list {
        return Err(TokenError::PermissionDenied);
    }
    Ok(())
}

/// `pkg/service/auth.go:216-222` `EnsureRecordPermission`。这是**授权面**，
/// 不等于我们能签：ADR-25 下客户端令牌的 `recorder` 已被
/// [`assert_sidecar_grant_allowed`] 关死，这里只回答"这把令牌本身有没有
/// roomRecord"，供服务端对服务端调用与审计使用。
pub fn ensure_record_permission(claims: Option<&AccessClaims>) -> Result<(), TokenError> {
    let claims = claims.ok_or(TokenError::NoGrants)?;
    if !claims.video.room_record {
        return Err(TokenError::PermissionDenied);
    }
    Ok(())
}

/// `pkg/service/auth.go:224-230` `EnsureIngressAdminPermission`。
pub fn ensure_ingress_admin_permission(claims: Option<&AccessClaims>) -> Result<(), TokenError> {
    let claims = claims.ok_or(TokenError::NoGrants)?;
    if !claims.video.ingress_admin {
        return Err(TokenError::PermissionDenied);
    }
    Ok(())
}

/// `pkg/service/auth.go:232-238` `EnsureSIPAdminPermission`。
pub fn ensure_sip_admin_permission(claims: Option<&AccessClaims>) -> Result<(), TokenError> {
    let claims = claims.ok_or(TokenError::NoGrants)?;
    if !claims.sip.admin {
        return Err(TokenError::PermissionDenied);
    }
    Ok(())
}

/// `pkg/service/auth.go:240-246` `EnsureSIPCallPermission`。
pub fn ensure_sip_call_permission(claims: Option<&AccessClaims>) -> Result<(), TokenError> {
    let claims = claims.ok_or(TokenError::NoGrants)?;
    if !claims.sip.call {
        return Err(TokenError::PermissionDenied);
    }
    Ok(())
}

/// `pkg/service/auth.go:248-259` `EnsureDestRoomPermission`：转发到另一间房
/// （`destinationRoom`）要求 `roomAdmin` + 源房与目标房都和令牌一致。
pub fn ensure_dest_room_permission(
    claims: Option<&AccessClaims>,
    source: &str,
    destination: &str,
) -> Result<(), TokenError> {
    let claims = claims.ok_or(TokenError::NoGrants)?;
    if !claims.video.room_admin
        || claims.video.room != source
        || claims.video.destination_room != destination
    {
        return Err(TokenError::PermissionDenied);
    }
    Ok(())
}

/// `pkg/service/auth.go:68-84` `APIKeyAuthMiddleware.ServeHTTP` 的取令牌部分：
/// 优先 `Authorization: Bearer <jwt>`，否则退回 `?access_token=<jwt>`（上游
/// 刻意不读 form body，为了让代理转发的请求体保持原样）。
///
/// 解析用 [`wxlike_types::Bearer`]（全服务端一份），因此这里比上游的 Go
/// 中间件**多接受**几种合法写法：上游写的是 `strings.HasPrefix(h,
/// "Bearer ")`，大小写敏感，而 RFC 6750 §2.1 规定 scheme 大小写不敏感。
/// 多接受不是放宽鉴权：令牌后面还要过 `verify_access`，错一个字符就
/// `PermissionDenied`。
pub fn bearer_token(
    auth_header: Option<&str>,
    query_token: Option<&str>,
) -> Result<String, TokenError> {
    if let Some(header) = auth_header.filter(|h| !h.is_empty()) {
        return wxlike_types::Bearer::parse(header)
            .map(|presented| presented.token().to_string())
            .ok_or(TokenError::MissingAuthorization);
    }
    query_token
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .ok_or(TokenError::MissingAuthorization)
}
