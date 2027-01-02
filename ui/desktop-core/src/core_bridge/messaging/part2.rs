use super::super::*;

/// 历史跳转窗口 before/after 默认条数（上限 200 为分页硬顶）。
const HISTORY_JUMP_DEFAULT_WINDOW: i64 = 20;
/// 会话保留策略缺省值（服务端未配置时的兜底展示）。
const DEFAULT_RETENTION_DAYS: i64 = 180;
const DEFAULT_RETENTION_MAX_MESSAGES: i64 = 10_000;
/// 保留天数合法上限（约 10 年）。
const RETENTION_DAYS_MAX: i64 = 3650;

pub(crate) fn act_messaging_history_jump<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = param_str(params, "conv_id")?;
    let target_seq = param_i64(params, "seq")?;
    if target_seq < 0 {
        return Err(BridgeError::Validation("seq 不能为负".into()));
    }
    let before = field_i64(params, "before")
        .unwrap_or(HISTORY_JUMP_DEFAULT_WINDOW)
        .clamp(0, 200) as usize;
    let after = field_i64(params, "after")
        .unwrap_or(HISTORY_JUMP_DEFAULT_WINDOW)
        .clamp(0, 200) as usize;
    // 共享本地库只有 before 方向分页：取 <= target 的窗口（before+after+1 条）。
    let fetch = before + after + 1;
    let rows = with_local(state, |s| s.local_messages_page(&conv_id, (target_seq + 1) as i64, fetch))?;
    let items: Vec<Value> = rows.iter().map(|r| r.to_json()).collect();
    let target_index = items
        .iter()
        .position(|v| v.get("seq").and_then(Value::as_i64) == Some(target_seq));
    Ok(json!({
        "conv_id": conv_id,
        "target_seq": target_seq,
        "items": items,
        "target_index": target_index,
        "source": "local",
        "note": "本地窗口为 target 之前方向；target 不在本地库时返回最近窗口",
    }))
}

pub(crate) fn act_messaging_history_retention_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let conv_id = opt_str(&req.params, "conv_id").unwrap_or_default();
    let key = chat_retention_key(&conv_id);
    let stored = with_local(state, |s| Ok(s.kv_get(&key)))?;
    match stored.and_then(|raw| serde_json::from_str::<Value>(&raw).ok()) {
        Some(policy) => Ok(policy),
        None => Ok(json!({
            "conv_id": conv_id,
            "retention_days": DEFAULT_RETENTION_DAYS,
            "max_messages": DEFAULT_RETENTION_MAX_MESSAGES,
            "source": "default",
        })),
    }
}

pub(crate) fn act_messaging_history_retention_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = opt_str(params, "conv_id").unwrap_or_default();
    let days = field_i64(params, "retention_days");
    let max = field_i64(params, "max_messages");
    if days.is_none() && max.is_none() {
        return Err(BridgeError::Validation(
            "至少提供 retention_days 或 max_messages".into(),
        ));
    }
    if let Some(d) = days {
        if !(0..=RETENTION_DAYS_MAX).contains(&d) {
            return Err(BridgeError::Validation(
                "retention_days 必须在 0~3650".into(),
            ));
        }
    }
    if let Some(m) = max {
        if !(0..=1_000_000).contains(&m) {
            return Err(BridgeError::Validation(
                "max_messages 必须在 0~1_000_000".into(),
            ));
        }
    }
    let key = chat_retention_key(&conv_id);
    let mut policy = with_local(state, |s| {
        Ok(s.kv_get(&key)
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .unwrap_or(json!({
                "conv_id": conv_id,
                "retention_days": DEFAULT_RETENTION_DAYS,
                "max_messages": DEFAULT_RETENTION_MAX_MESSAGES,
                "source": "default",
            })))
    })?;
    if let Some(d) = days {
        policy["retention_days"] = json!(d);
    }
    if let Some(m) = max {
        policy["max_messages"] = json!(m);
    }
    policy["source"] = json!("conv");
    with_local(state, |s| s.kv_put(&key, &policy.to_string()))?;
    Ok(policy)
}

pub(crate) fn act_messaging_history_purge<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core, state, req);
    // [WIRING] 真实清理在 wxlike-message::local_history_purge（按保留期/容量 DELETE）。
    // 桥内共享本地库未暴露删除原语，R1 登记 wxlike-features-messaging 依赖后接通。
    Err(BridgeError::NotImpl(
        "本地历史保留期/容量清理由 wxlike-features-messaging::ChatService::history_purge 提供；\
         待 R1 登记 workspace member 与 ui 依赖后接通，当前桥不做假删除"
            .into(),
    ))
}

pub(crate) fn act_messaging_history_clear<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core, state, req);
    // [WIRING] 真实清空在 wxlike-message::local_history_clear（只清本机副本，不动服务端）。
    Err(BridgeError::NotImpl(
        "清空本机历史由 wxlike-features-messaging::ChatService::history_clear 提供；\
         待 R1 接线，当前不做假清空"
            .into(),
    ))
}

pub(crate) fn act_messaging_history_stats<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core, state, req);
    // [WIRING] 统计在 wxlike-message::local_history_stats。
    Err(BridgeError::NotImpl(
        "本地历史占用统计由 wxlike-features-messaging::ChatService::history_stats 提供；\
         待 R1 接线"
            .into(),
    ))
}

// ===========================================================================
// 会话管理
// ===========================================================================

pub(crate) fn act_messaging_session_list<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    // 复用既有会话列表（置顶→时间排序、未读派生、服务端未读），再叠加本机 kv 状态。
    let mut value = conversations_list(state, &req.params)?;
    if let Some(items) = value.get_mut("items").and_then(Value::as_array_mut) {
        for item in items.iter_mut() {
            let Some(conv_id_ref) = item.get("conv_id").and_then(Value::as_str) else {
                continue;
            };
            // 先把 conv_id 转成 owned String，结束对 `item` 的不可变借用，
            // 否则下方 `item["archived"] = ..` 等可变写入会触发 E0502。
            let conv_id = conv_id_ref.to_string();
            // 归档标志（conv_flags 与 pin/mute 同源）。
            if let Some(flags_raw) =
                with_local(state, |s| Ok(s.kv_get(&chat_conv_flags_key(&conv_id))))?
            {
                if let Ok(flags) = serde_json::from_str::<Value>(&flags_raw) {
                    if let Some(archived) = flags.get("archived").and_then(Value::as_bool) {
                        item["archived"] = json!(archived);
                    }
                }
            }
            // 手动未读标记。
            let mark_key = chat_unread_mark_key(&conv_id);
            if with_local(state, |s| Ok(s.kv_get(&mark_key)))?.is_some() {
                item["manual_unread"] = json!(true);
            }
            // 本机删除墓碑（恢复窗口内默认列表已由前端过滤；这里如实带状态）。
            let del_key = chat_local_delete_key(&conv_id);
            if let Some(raw) = with_local(state, |s| Ok(s.kv_get(&del_key)))? {
                if let Ok(tomb) = serde_json::from_str::<Value>(&raw) {
                    item["local_delete"] = tomb;
                }
            }
        }
    }
    Ok(value)
}

/// 置顶/免打扰/归档共用的本地 kv 写入 + 事件广播（幂等：同值覆盖不产生额外状态）。
pub(crate) fn chat_session_set_flag<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    conv_id: &str,
    field: &str,
    value: bool,
) -> Result<Value, BridgeError> {
    let key = chat_conv_flags_key(conv_id);
    let mut flags = with_local(state, |s| {
        Ok(s.kv_get(&key)
            .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
            .unwrap_or(json!({})))
    })?;
    flags[field] = json!(value);
    with_local(state, |s| s.kv_put(&key, &flags.to_string()))?;
    let mut conv = conversation_summary(state, conv_id)?;
    conv[field] = json!(value);
    emit_core(app, "conversation.upsert", conv_id, conv.clone());
    Ok(conv)
}

pub(crate) fn act_messaging_session_pin<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let conv_id = param_str(&req.params, "conv_id")?;
    let value = req
        .params
        .get("value")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    chat_session_set_flag(app, state, &conv_id, "pinned", value)
}

pub(crate) fn act_messaging_session_mute<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let conv_id = param_str(&req.params, "conv_id")?;
    let value = req
        .params
        .get("value")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    chat_session_set_flag(app, state, &conv_id, "muted", value)
}

pub(crate) fn act_messaging_session_archive<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let conv_id = param_str(&req.params, "conv_id")?;
    let value = req
        .params
        .get("value")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    chat_session_set_flag(app, state, &conv_id, "archived", value)
}

pub(crate) fn act_messaging_session_mark_unread<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let conv_id = param_str(&req.params, "conv_id")?;
    let now = wxlike_core::types::now_ms();
    let key = chat_unread_mark_key(&conv_id);
    with_local(state, |s| {
        s.kv_put(&key, &json!({ "marked_at_ms": now }).to_string())
    })?;
    emit_core(
        app,
        "conversation.upsert",
        &conv_id,
        json!({ "conv_id": conv_id, "manual_unread": true }),
    );
    Ok(json!({ "marked": true, "conv_id": conv_id }))
}

pub(crate) fn act_messaging_session_mark_read<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let conv_id = param_str(&req.params, "conv_id")?;
    // 清本机手动未读标记。
    let mark_key = chat_unread_mark_key(&conv_id);
    with_local(state, |s| s.kv_delete(&mark_key))?;
    // 服务端已读游标（失败如实报错，不伪装已读）。
    state.http().mark_conv_read(&conv_id)?;
    emit_core(
        app,
        "conversation.upsert",
        &conv_id,
        json!({ "conv_id": conv_id, "unread": 0, "manual_unread": false }),
    );
    Ok(json!({ "read": true, "conv_id": conv_id }))
}

pub(crate) fn act_messaging_session_delete_local<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let conv_id = param_str(&req.params, "conv_id")?;
    let now = wxlike_core::types::now_ms();
    let recover_until = now + CHAT_DELETE_RECOVER_WINDOW_MS;
    let key = chat_local_delete_key(&conv_id);
    // 幂等：恢复窗口内重复删除返回原墓碑，不延长窗口、不重复发事件。
    if let Some(raw) = with_local(state, |s| Ok(s.kv_get(&key)))? {
        if let Ok(existing) = serde_json::from_str::<Value>(&raw) {
            if existing.get("status").and_then(Value::as_str) == Some("deleted")
                && existing
                    .get("recover_until_ms")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    > now
            {
                return Ok(json!({
                    "deleted": true,
                    "idempotent": true,
                    "conv_id": conv_id,
                    "recover_until_ms": existing["recover_until_ms"],
                    "recoverable": true,
                    "window_ms": CHAT_DELETE_RECOVER_WINDOW_MS,
                }));
            }
        }
    }
    let tomb = json!({
        "status": "deleted",
        "deleted_at_ms": now,
        "recover_until_ms": recover_until,
    });
    with_local(state, |s| s.kv_put(&key, &tomb.to_string()))?;
    emit_core(
        app,
        "conversation.deleted_local",
        &conv_id,
        json!({ "conv_id": conv_id, "recover_until_ms": recover_until }),
    );
    Ok(json!({
        "deleted": true,
        "conv_id": conv_id,
        "recover_until_ms": recover_until,
        "recoverable": true,
        "window_ms": CHAT_DELETE_RECOVER_WINDOW_MS,
    }))
}

pub(crate) fn act_messaging_session_restore<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let conv_id = param_str(&req.params, "conv_id")?;
    let now = wxlike_core::types::now_ms();
    let key = chat_local_delete_key(&conv_id);
    let mut restored = false;
    if let Some(raw) = with_local(state, |s| Ok(s.kv_get(&key)))? {
        if let Ok(mut tomb) = serde_json::from_str::<Value>(&raw) {
            if tomb.get("status").and_then(Value::as_str) == Some("deleted") {
                tomb["status"] = json!("restored");
                tomb["restored_at_ms"] = json!(now);
                with_local(state, |s| s.kv_put(&key, &tomb.to_string()))?;
                restored = true;
                emit_core(
                    app,
                    "conversation.restored_local",
                    &conv_id,
                    json!({ "conv_id": conv_id }),
                );
            }
        }
    }
    Ok(json!({ "restored": restored, "conv_id": conv_id }))
}

pub(crate) fn act_messaging_session_delete_everywhere<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core, req);
    // 服务端全端删除路由当前未挂载（server/src/history 仅有 send/recall/forward/search）。
    // 不把本地删除伪装成全端删除；本地删除请用 messaging.session.delete_local。
    Err(BridgeError::NotImpl(
        "全端删除（服务端语义）路由尚未在 server/src/history 挂载；\
         本机删除请使用 messaging.session.delete_local（7 天可恢复）"
            .into(),
    ))
}

/// 批量单条操作核心：供 batch 与单条 handler 复用。
pub(crate) fn chat_session_op<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    action: &str,
    conv_id: &str,
    value: Option<bool>,
) -> Result<Value, BridgeError> {
    match action {
        "pin" => chat_session_set_flag(app, state, conv_id, "pinned", value.unwrap_or(false)),
        "mute" => chat_session_set_flag(app, state, conv_id, "muted", value.unwrap_or(false)),
        "archive" => chat_session_set_flag(app, state, conv_id, "archived", value.unwrap_or(false)),
        "mark_read" => {
            let mark_key = chat_unread_mark_key(conv_id);
            with_local(state, |s| s.kv_delete(&mark_key))?;
            state.http().mark_conv_read(conv_id)?;
            Ok(json!({ "read": true, "conv_id": conv_id }))
        }
        "delete_local" => {
            // 复用单条处理器的幂等逻辑：构造一个最小 CoreRequest 不现实，
            // 这里直接内联等价的 kv 写入（与 act_messaging_session_delete_local 同口径）。
            let now = wxlike_core::types::now_ms();
            let recover_until = now + CHAT_DELETE_RECOVER_WINDOW_MS;
            let key = chat_local_delete_key(conv_id);
            if let Some(raw) = with_local(state, |s| Ok(s.kv_get(&key)))? {
                if let Ok(existing) = serde_json::from_str::<Value>(&raw) {
                    if existing.get("status").and_then(Value::as_str) == Some("deleted")
                        && existing
                            .get("recover_until_ms")
                            .and_then(Value::as_u64)
                            .unwrap_or(0)
                            > now
                    {
                        return Ok(
                            json!({ "deleted": true, "idempotent": true, "conv_id": conv_id }),
                        );
                    }
                }
            }
            let tomb = json!({
                "status": "deleted",
                "deleted_at_ms": now,
                "recover_until_ms": recover_until,
            });
            with_local(state, |s| s.kv_put(&key, &tomb.to_string()))?;
            emit_core(
                app,
                "conversation.deleted_local",
                conv_id,
                json!({ "conv_id": conv_id, "recover_until_ms": recover_until }),
            );
            Ok(json!({ "deleted": true, "conv_id": conv_id, "recover_until_ms": recover_until }))
        }
        "restore" => {
            let now = wxlike_core::types::now_ms();
            let key = chat_local_delete_key(conv_id);
            let mut restored = false;
            if let Some(raw) = with_local(state, |s| Ok(s.kv_get(&key)))? {
                if let Ok(mut tomb) = serde_json::from_str::<Value>(&raw) {
                    if tomb.get("status").and_then(Value::as_str) == Some("deleted") {
                        tomb["status"] = json!("restored");
                        tomb["restored_at_ms"] = json!(now);
                        with_local(state, |s| s.kv_put(&key, &tomb.to_string()))?;
                        restored = true;
                    }
                }
            }
            Ok(json!({ "restored": restored, "conv_id": conv_id }))
        }
        other => Err(BridgeError::Validation(format!(
            "批量操作不支持 action：{other}"
        ))),
    }
}

pub(crate) fn act_messaging_session_batch<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let ops = req
        .params
        .get("ops")
        .and_then(Value::as_array)
        .ok_or_else(|| BridgeError::Validation("缺少参数 ops（数组）".into()))?;
    let mut results = Vec::new();
    let mut succeeded = 0u64;
    let mut failed = 0u64;
    for op in ops {
        let action = op.get("action").and_then(Value::as_str).unwrap_or("");
        let conv_id = op.get("conv_id").and_then(Value::as_str).unwrap_or("");
        let value = op.get("value").and_then(Value::as_bool);
        if conv_id.is_empty() || action.is_empty() {
            failed += 1;
            results.push(json!({
                "conv_id": conv_id, "action": action, "ok": false,
                "error": "缺少 conv_id 或 action",
            }));
            continue;
        }
        match chat_session_op(app, state, action, conv_id, value) {
            Ok(_) => {
                succeeded += 1;
                results.push(json!({ "conv_id": conv_id, "action": action, "ok": true }));
            }
            Err(e) => {
                failed += 1;
                results.push(json!({
                    "conv_id": conv_id, "action": action, "ok": false,
                    "error": format!("{}: {}", e.code(), e.message()),
                }));
            }
        }
    }
    Ok(json!({
        "total": ops.len(),
        "succeeded": succeeded,
        "failed": failed,
        "results": results,
    }))
}

pub(crate) fn act_messaging_session_recover_window<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core, req);
    Ok(json!({
        "window_ms": CHAT_DELETE_RECOVER_WINDOW_MS,
        "policy": "local_delete_recoverable_7d",
    }))
}

// ===========================================================================
// 秘密聊天（协商 NOT_IMPLEMENTED；内存计时/策略/退出即清真实可用）
// ===========================================================================

pub(crate) fn act_secret_session_agree<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let conv_id = opt_str(&req.params, "conv_id").unwrap_or_default();
    // 初始化本机 Olm 身份并发布预密钥包（幂等）。真正的会话密钥在首条
    // 消息按对端 bundle 建立（send_secret_text_status），不伪造协商密钥。
    let fingerprint = state.secret_enable().map_err(BridgeError::Other)?;
    Ok(json!({
        "agreement": "prekey_bundle",
        "conv_id": conv_id,
        "fingerprint": fingerprint,
        "identity_ready": true,
        "note": "本机 Curve25519 身份与预密钥包已发布；首条秘密消息按对端预密钥建链（失败 fail-closed）",
    }))
}

pub(crate) fn act_secret_session_enable<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let conv_id = param_str(&req.params, "conv_id")?;
    let ttl_ms = field_i64(&req.params, "ttl_ms").unwrap_or(CHAT_SECRET_DEFAULT_TTL_MS as i64);
    if !(1_000..=CHAT_SECRET_MAX_TTL_MS as i64).contains(&ttl_ms) {
        return Err(BridgeError::Validation(
            "ttl_ms 必须在 1000~604800000 之间".into(),
        ));
    }
    // 真实路径：secret_enable 初始化/持久化本机密钥并发布 bundle，再 PUT
    // /api/secret/{conv} 打开服务端开关；严格解析成功后 AppState 才写缓存。
    let server_state = state
        .secret_configure(&conv_id, true, ttl_ms as u64)
        .map_err(BridgeError::Other)?;
    let enabled = server_state
        .get("enabled")
        .and_then(Value::as_bool)
        .ok_or_else(|| BridgeError::Other("服务端秘密会话响应缺少 enabled".into()))?;
    let confirmed_ttl = server_state
        .get("ttl_ms")
        .and_then(Value::as_u64)
        .unwrap_or(ttl_ms as u64);
    let key = format!("chat:secret_policy:{conv_id}");
    with_local(state, |s| {
        s.kv_put(
            &key,
            &json!({ "enabled": enabled, "ttl_ms": confirmed_ttl }).to_string(),
        )
    })?;
    let out = json!({
        "conv_id": conv_id,
        "enabled": enabled,
        "ttl_ms": confirmed_ttl,
        "agreement": "prekey_bundle",
        "identity_ready": state.secret_enabled(),
        "server_state": server_state,
        "policy": secret_policy_json(),
    });
    emit_core(app, "secret.session.enabled", &conv_id, out.clone());
    Ok(out)
}

pub(crate) fn secret_policy_json() -> Value {
    json!({
        "screenshot_blocked": true,
        "forward_disabled": true,
        "copy_disabled": true,
        "exit_clear": true,
        "burn_after_read": true,
        "content_e2ee": "olm_dm_prekey_bundle",
        "enforcement": "e2ee_dm_for_content_ui_only_for_screenshot",
    })
}
