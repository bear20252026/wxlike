use super::*;

// ---------------------------------------------------------------------------
// 桌面本地直连翻译（进程内腾讯混元）：7 个 raw IPC command 收进 core_dispatch
// 的 translate.local.* action 命名空间（方案 A，old-UI retirement guard）。
//
// 与 domains/discover.inc 里的 translate.* 服务端代理臂（authed_json 打我方
// /api/v1/translation*，需登录 Bearer）是**两条数据面**：本碎片走
// TranslationState 托管的 Arc<DirectTranslationClient>，进程内直连混元、
// 不经过我方服务器、不要求服务端会话；本地“授权”是 consent，不是登录。
//
// 语义保真（搬家不丢行为）：
// * consent 前置 / 滑动限流 / 上游 429·503·超时·无网·401 区分都在内核
//   DirectTranslationClient::translate()，handler 只做参数适配与错误信封；
// * 错误码经 BridgeError::Domain 原样透传 TRANSLATION_*，不退化成 INTERNAL；
// * translate.local.text 入口先 reset_cancel()，修掉旧 raw 路径“取消一次后
//   永久 CANCELLED”的粘性缺陷（旧 Tauri 命令路径从不调 reset_cancel）；
// * SERVER_PROXY_UNCONFIGURED / DISABLED 由内核诚实报错，不静默回退直连。
// ---------------------------------------------------------------------------

use wxlike_translation::{
    DirectErrorCode, DirectTranslateRequest, DirectTranslationError, TranslationMode,
};

/// translate.local.* 域路由：只接本地直连翻译的 7 个 action；未命中诚实 unrouted。
/// 签名与 dispatch.inc 的 `Route<R>` 一致，可被 g07_discover_domain_router 兜底委托。
pub(crate) fn translate_local_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (state, core);
    match req.action_id.as_str() {
        "translate.local.text" => act_translate_local_text(app, req),
        "translate.local.consent.status" => act_translate_local_consent_status(app, req),
        "translate.local.consent.grant" => act_translate_local_consent_grant(app, req),
        "translate.local.consent.revoke" => act_translate_local_consent_revoke(app, req),
        "translate.local.mode.get" => act_translate_local_mode_get(app, req),
        "translate.local.mode.set" => act_translate_local_mode_set(app, req),
        "translate.local.cancel" => act_translate_local_cancel(app, req),
        _ => Err(unrouted(req)),
    }
}

/// 取组合根唯一托管的翻译客户端状态（缺失回 NOT_READY，不 panic、不惰性 manage）。
pub(crate) fn translate_client<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<tauri::State<'_, crate::translate_local::TranslationState>, BridgeError> {
    app.bridge_state::<crate::translate_local::TranslationState>()
}

/// 内核错误 → 桥域错误信封：稳定码与静态中文文案原样透传；
/// 无网/超时/本地与上游限流/上游 5xx 标可重试，consent/取消/配置缺失/鉴权不可重试。
pub(crate) fn translate_domain_error(error: DirectTranslationError) -> BridgeError {
    let retryable = matches!(
        error.code_enum(),
        DirectErrorCode::NoNetwork
            | DirectErrorCode::Timeout
            | DirectErrorCode::RateLimited
            | DirectErrorCode::UpstreamRateLimited
            | DirectErrorCode::UpstreamUnavailable
    );
    BridgeError::Domain {
        code: error.code(),
        message: error.user_message().to_string(),
        retryable,
    }
}

/// translate.local.text：翻译主入口。入口先 reset 取消标志（修粘性），
/// 再同步调内核（core_dispatch 是 async 命令，路由内阻塞 IO 与既有 wallet 臂同口径）。
pub(crate) fn act_translate_local_text<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let ts = translate_client(app)?;
    // text/target 只校验“存在且为字符串”，空串/超长交给内核返回 TRANSLATION_* 码，
    // 不在桥边界提前折成 VALIDATION，保持与旧 raw 命令一致的可区分错误码。
    let text = field_str(&req.params, "text").ok_or_else(|| missing_param("text"))?;
    let target = field_str(&req.params, "target").ok_or_else(|| missing_param("target"))?;
    // source 可选：缺省/null → None（自动检测源语言）；给了非字符串 → VALIDATION。
    let source = match req.params.get("source") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => {
            return Err(BridgeError::Validation("source 必须是字符串或 null".into()));
        }
    };
    // 新一次翻译开始：清掉上一次的协作式取消标志，避免一次取消后永久 CANCELLED。
    ts.client.reset_cancel();
    let outcome = ts.client.translate_now(DirectTranslateRequest {
        text,
        source,
        target,
    });
    match outcome {
        Ok(out) => {
            let dto = crate::translate_local::TranslateLocalResultDto {
                text: out.text,
                source_language: out.source_language,
                target_language: out.target_language,
                confidence: out.confidence,
                provider: out.provider,
                mode: out.mode.as_str().to_string(),
            };
            serde_json::to_value(dto)
                .map_err(|e| BridgeError::Other(format!("翻译结果序列化失败：{e}")))
        }
        Err(error) => Err(translate_domain_error(error)),
    }
}

/// translate.local.consent.status：查询本地 consent（不联网）。
pub(crate) fn act_translate_local_consent_status<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let ts = translate_client(app)?;
    let status = ts.client.consent_status(crate::translate_local::now_ms());
    let dto = crate::translate_local::ConsentStatusDto {
        granted: status.granted,
        expires_at_ms: status.expires_at_ms,
    };
    serde_json::to_value(dto)
        .map_err(|e| BridgeError::Other(format!("consent 状态序列化失败：{e}")))
}

/// translate.local.consent.grant：授予 consent，返回到期时间戳（毫秒）。
pub(crate) fn act_translate_local_consent_grant<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let ts = translate_client(app)?;
    let ttl_ms = req.params.get("ttlMs").and_then(Value::as_i64);
    let expires_at_ms = ts
        .client
        .grant_consent(crate::translate_local::now_ms(), ttl_ms)
        .map_err(translate_domain_error)?;
    Ok(json!({ "expiresAtMs": expires_at_ms }))
}

/// translate.local.consent.revoke：撤回 consent。
pub(crate) fn act_translate_local_consent_revoke<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let ts = translate_client(app)?;
    ts.client.revoke_consent().map_err(translate_domain_error)?;
    Ok(json!({ "ok": true }))
}

/// translate.local.mode.get：读取当前模式字符串（local_direct/server_proxy/off）。
pub(crate) fn act_translate_local_mode_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let ts = translate_client(app)?;
    Ok(Value::String(ts.client.mode().as_str().to_string()))
}

/// translate.local.mode.set：切换模式；未知值回 TRANSLATION_INVALID_ARGUMENT
/// （对齐旧 translate_set_mode 的稳定域码与中文文案）。
pub(crate) fn act_translate_local_mode_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let ts = translate_client(app)?;
    let mode_raw = param_str(&req.params, "mode")?;
    let parsed = TranslationMode::parse(&mode_raw).ok_or_else(|| BridgeError::Domain {
        code: DirectErrorCode::InvalidArgument.code(),
        message: "未知翻译模式，仅支持 local_direct / server_proxy / off".to_string(),
        retryable: false,
    })?;
    ts.client.set_mode(parsed);
    Ok(json!({ "ok": true }))
}

/// translate.local.cancel：协作式取消（阶段边界生效；进行中的阻塞 HTTP 由 60s 超时兜底）。
pub(crate) fn act_translate_local_cancel<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let ts = translate_client(app)?;
    ts.client.cancel();
    Ok(json!({ "ok": true }))
}
