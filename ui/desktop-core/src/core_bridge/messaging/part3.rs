use super::super::*;

pub(crate) fn act_secret_session_status<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let conv_id = opt_str(&req.params, "conv_id").unwrap_or_default();
    let mut enabled = false;
    let mut ttl_ms = 0u64;
    let mut source = "idle";
    let mut reason: Option<String> = None;
    if !conv_id.is_empty() {
        let key = format!("chat:secret_policy:{conv_id}");
        match state.secret_state(&conv_id) {
            Ok(server_state) => {
                enabled = server_state
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                ttl_ms = server_state
                    .get("ttl_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                source = "server";
                let _ = with_local(state, |s| {
                    s.kv_put(
                        &key,
                        &json!({ "enabled": enabled, "ttl_ms": ttl_ms }).to_string(),
                    )
                });
            }
            Err(err) => {
                // 离线时回退到最近一次服务端确认的本地策略标记（不猜启用态）。
                if let Some(v) = with_local(state, |s| Ok(s.kv_get(&key)))?
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
                {
                    enabled = v.get("enabled").and_then(Value::as_bool).unwrap_or(false);
                    ttl_ms = v.get("ttl_ms").and_then(Value::as_u64).unwrap_or(0);
                    source = "local_cache";
                } else {
                    source = "unavailable";
                }
                reason = Some(err);
            }
        }
    }
    Ok(json!({
        "conv_id": conv_id,
        "enabled": enabled,
        "ttl_ms": ttl_ms,
        "agreement": "prekey_bundle",
        "identity_ready": state.secret_enabled(),
        "source": source,
        "reason": reason,
        "policy": secret_policy_json(),
    }))
}

pub(crate) fn act_secret_session_disable<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let conv_id = param_str(&req.params, "conv_id")?;
    // 先让服务端关闭并严格校验响应；失败直接返回，不清本地缓存（避免假装已关）。
    state
        .secret_configure(&conv_id, false, 0)
        .map_err(BridgeError::Other)?;
    let mut burns = chat_burns()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let prefix = format!("{conv_id}\u{1}");
    let before = burns.len();
    burns.retain(|k, _| !k.starts_with(&prefix));
    let cleared_burns = before - burns.len();
    drop(burns);
    let key = format!("chat:secret_policy:{conv_id}");
    with_local(state, |s| s.kv_delete(&key))?;
    let out = json!({
        "disabled": true,
        "conv_id": conv_id,
        "cleared_burns": cleared_burns,
        "server_configured": true,
        "enabled": false,
    });
    emit_core(app, "secret.session.disabled", &conv_id, out.clone());
    Ok(out)
}

pub(crate) fn act_secret_session_exit_clear<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (state, core, req);
    let mut burns = chat_burns()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cleared = burns.len();
    burns.clear();
    drop(burns);
    emit_core(
        app,
        "secret.session.exit_cleared",
        "me",
        json!({ "cleared_burns": cleared }),
    );
    Ok(json!({ "cleared": true, "burns": cleared }))
}

pub(crate) fn act_secret_message_burn<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core);
    let params = &req.params;
    let conv_id = param_str(params, "conv_id")?;
    let msg_id = param_str(params, "msg_id")?;
    let ttl_ms = field_i64(params, "ttl_ms").unwrap_or(CHAT_SECRET_DEFAULT_TTL_MS as i64);
    if !(1_000..=CHAT_SECRET_MAX_TTL_MS as i64).contains(&ttl_ms) {
        return Err(BridgeError::Validation(
            "ttl_ms 必须在 1000~604800000 之间".into(),
        ));
    }
    let now = wxlike_core::types::now_ms();
    let burn_at = now + ttl_ms as u64;
    let mut burns = chat_burns()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    burns.insert(
        chat_burn_key(&conv_id, &msg_id),
        (conv_id.clone(), burn_at, ttl_ms as u64),
    );
    Ok(json!({
        "armed": true,
        "conv_id": conv_id,
        "msg_id": msg_id,
        "burn_at_ms": burn_at,
        "ttl_ms": ttl_ms,
        "persisted": false,
    }))
}

pub(crate) fn act_secret_message_tick<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core);
    let now = field_i64(&req.params, "now_ms")
        .unwrap_or_else(|| wxlike_core::types::now_ms() as i64) as u64;
    let mut burns = chat_burns()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut destroyed = Vec::new();
    burns.retain(|key, (conv_id, burn_at, _ttl)| {
        if *burn_at <= now {
            if let Some(msg_id) = key.split('\u{1}').nth(1) {
                destroyed.push(json!({ "conv_id": conv_id, "msg_id": msg_id }));
            }
            false
        } else {
            true
        }
    });
    Ok(json!({ "destroyed": destroyed, "count": destroyed.len() }))
}

pub(crate) fn act_secret_policy_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core, req);
    Ok(secret_policy_json())
}
