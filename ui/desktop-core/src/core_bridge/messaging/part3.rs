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
    if !conv_id.is_empty() {
        let key = format!("chat:secret_policy:{conv_id}");
        if let Some(raw) = with_local(state, |s| Ok(s.kv_get(&key)))? {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                enabled = v.get("enabled").and_then(Value::as_bool).unwrap_or(false);
            }
        }
    }
    Ok(json!({
        "conv_id": conv_id,
        "enabled": enabled,
        "agreement": "unavailable",
        "reason": "桌面桥尚未接入真实 E2EE 会话密钥协商通道；当前仅提供阅后即焚计时与策略标记",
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
    // 清该会话的内存计时器（不持久化）。
    let mut burns = chat_burns()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let prefix = format!("{conv_id}\u{1}");
    let before = burns.len();
    burns.retain(|k, _| !k.starts_with(&prefix));
    let cleared_burns = before - burns.len();
    drop(burns);
    // 清本机策略 kv（仅策略标记，不含密钥/明文）。
    let key = format!("chat:secret_policy:{conv_id}");
    let _ = with_local(state, |s| s.kv_delete(&key));
    emit_core(
        app,
        "secret.session.disabled",
        &conv_id,
        json!({ "conv_id": conv_id, "local_only": true, "cleared_burns": cleared_burns }),
    );
    Ok(json!({
        "disabled": true,
        "local_only": true,
        "conv_id": conv_id,
        "cleared_burns": cleared_burns,
    }))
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
