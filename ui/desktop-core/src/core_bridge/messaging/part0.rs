use super::super::*;

pub(crate) fn act_messaging_conversations_list<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    conversations_list(state, params)
}

pub(crate) fn act_messaging_messages_page<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    messages_page(state, params)
}

pub(crate) fn act_messaging_send<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let params = &req.params;
    let conv_id = params
        .get("conv_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let client_msg_id = params
        .get("client_msg_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // 请求级幂等键（契约 §4.2，形如 messaging.send:${convId}:${clientMsgId}）是
    // 发送硬前提：缺失时用 conv_id + client_msg_id 派生，仍缺失则拒绝——绝不再走
    // 无幂等键 QUIC 直发（无键无法在 HTTP 重放 / QUIC 回退 / 服务端间共享消息身份）。
    let Some(idempotency_key) =
        messaging_effective_key(conv_id, client_msg_id, req.idempotency_key.as_deref())
    else {
        return Err(BridgeError::Validation(
            "messaging.send 缺少幂等键（idempotency_key 与 client_msg_id 均为空）".into(),
        ));
    };
    message_send(
        app,
        state,
        core,
        params,
        conv_id,
        client_msg_id,
        &idempotency_key,
    )
}

pub(crate) fn act_messaging_retry<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let msg_id = param_str_or_empty(params, "msg_id");
    if msg_id.is_empty() {
        return Err(BridgeError::Validation("消息不存在".into()));
    }
    let session = state
        .require_client_core_session()
        .map_err(BridgeError::Other)?;
    let _ = crate::util::wait(session.retry_outbox(&msg_id))
        .map_err(|e| BridgeError::Other(e.to_string()))?;
    Ok(json!({ "msg_id": msg_id, "state": "LOCAL_QUEUED" }))
}

pub(crate) fn act_messaging_recall<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = param_str_or_empty(params, "conv_id");
    let msg_id = param_str_or_empty(params, "msg_id");
    state.recall_msg(&conv_id, &msg_id)?;
    emit_core(
        app,
        "message.updated",
        &conv_id,
        json!({
            "msg_id": msg_id, "conv_id": conv_id,
            "body": { "kind": "system", "text": "你撤回了一条消息" },
            "state": "RECALLED", "recalled": true,
        }),
    );
    Ok(json!({ "recalled": true }))
}

pub(crate) fn act_messaging_forward<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let msg_ids: Vec<String> = params
        .get("msg_ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let source_conv = params
        .get("from_conv_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let targets: Vec<String> = params
        .get("target_conv_ids")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    if source_conv.is_empty() || msg_ids.is_empty() || targets.is_empty() {
        return Err(BridgeError::Validation("转发参数不合法".into()));
    }
    let me = current_user_id(state)?;
    let mut created = 0usize;
    for target in &targets {
        let to = recipients_of(target, &me);
        for msg_id in &msg_ids {
            let item = json!({
                "from_conv": source_conv,
                "conv_id": target,
                "msg_id": msg_id,
            });
            state.forward_message(target, to.clone(), &item)?;
            created += 1;
        }
    }
    Ok(json!({ "created": created }))
}

pub(crate) fn act_messaging_read<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = param_str_or_empty(params, "conv_id");
    state.http().mark_conv_read(&conv_id)?;
    emit_core(
        app,
        "conversation.upsert",
        &conv_id,
        json!({ "conv_id": conv_id, "unread": 0 }),
    );
    emit_core(app, "unread.updated", "me", json!({ "total": 0 }));
    Ok(json!({ "unread": 0 }))
}

pub(crate) fn act_messaging_conversation_pin<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = param_str_or_empty(params, "conv_id");
    let value = params
        .get("value")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let key = format!("conv_flags:{conv_id}");
    let mut flags = with_local(state, |s| {
        Ok(s.kv_get(&key)
            .and_then(|v| serde_json::from_str::<Value>(&v).ok())
            .unwrap_or(json!({})))
    })?;
    let field = if req.action_id.ends_with("pin") {
        "pinned"
    } else {
        "muted"
    };
    flags[field] = json!(value);
    with_local(state, |s| s.kv_put(&key, &flags.to_string()))?;
    let mut conv = conversation_summary(state, &conv_id)?;
    // 投影补齐另一侧标志：kv 里没写过的字段必须是 bool 而不是 null，
    // 否则契约里的 Conversation.pinned/muted（boolean）会被写成 null
    // （conversation-list.tsx 读 conv.pinned 时就是看这个字段）。
    conv["pinned"] = json!(flags["pinned"].as_bool().unwrap_or(false));
    conv["muted"] = json!(flags["muted"].as_bool().unwrap_or(false));
    emit_core(app, "conversation.upsert", &conv_id, conv.clone());
    Ok(conv)
}

pub(crate) fn act_messaging_conversation_read_all<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let convs = with_local(state, |s| s.local_messages_conversations())?;
    for (conv, _, _) in convs {
        let unread = state
            .http()
            .conv_unread(&conv)
            .ok()
            .and_then(|v| v["unread"].as_i64())
            .unwrap_or(0);
        if unread > 0 {
            state.http().mark_conv_read(&conv)?;
            emit_core(
                app,
                "conversation.upsert",
                &conv,
                json!({ "conv_id": conv, "unread": 0 }),
            );
        }
    }
    emit_core(app, "unread.updated", "me", json!({ "total": 0 }));
    Ok(json!({ "total": 0 }))
}

pub(crate) fn act_messaging_conversation_ensure<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let peer = param_str_or_empty(params, "user_id");
    let me = current_user_id(state)?;
    let conv_id = wxlike_client::direct_conv_id(&me, &peer);
    let mut conv = conversation_summary(state, &conv_id)?;
    conv["peer_user_id"] = json!(peer);
    emit_core(app, "conversation.upsert", &conv_id, conv.clone());
    Ok(conv)
}

pub(crate) fn act_messaging_draft_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = param_str_or_empty(params, "conv_id");
    let text = with_local(state, |s| {
        Ok(s.kv_get(&format!("draft:{conv_id}")).unwrap_or_default())
    })?;
    Ok(json!({ "text": text }))
}

pub(crate) fn act_messaging_draft_save<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = param_str_or_empty(params, "conv_id");
    let text = param_str_or_empty(params, "text");
    with_local(state, |s| {
        if text.is_empty() {
            s.kv_delete(&format!("draft:{conv_id}"))
        } else {
            s.kv_put(&format!("draft:{conv_id}"), &text)
        }
    })?;
    Ok(json!({ "saved": true }))
}

pub(crate) fn act_messaging_draft_clear<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = param_str_or_empty(params, "conv_id");
    with_local(state, |s| s.kv_delete(&format!("draft:{conv_id}")))?;
    Ok(json!({ "cleared": true }))
}

pub(crate) fn outbox_pending(state: &AppState) -> i64 {
    let slot = state.local_arc();
    let guard = slot.lock().unwrap_or_else(PoisonError::into_inner);
    guard
        .as_ref()
        .and_then(|store| store.outbox_pending_count().ok())
        .map(|n| n as i64)
        .unwrap_or(0)
}

pub(crate) fn session_projection<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
) -> Result<Value, BridgeError> {
    // 有凭据 → 服务端确证；凭据缺失 → signed_out；锁优先于一切。
    // （本地库没开时读不到安全存储：投影如实说 signed_out，restore 负责开库。）
    if let Some(account) = core.account() {
        let phase = if core.lock_state().locked {
            "locked"
        } else {
            "authenticated"
        };
        let mut v = json!({ "phase": phase, "account": account });
        if phase == "locked" {
            v["lock_reason"] = json!("manual");
        }
        return Ok(v);
    }
    // 凭据以系统钥匙串 / 加密文件为准（旧明文 kv 仅作迁移回退）。
    let token = load_auth_token_secure(app, state).unwrap_or_default();
    if token.is_empty() {
        return Ok(json!({ "phase": "signed_out" }));
    }
    state.set_auth_token(&token);
    let Ok(me) = state.me() else {
        return Ok(json!({ "phase": "signed_out" }));
    };
    let account = json!({
        "user_id": me["user_id"].clone(),
        "name": me["name"].clone(),
        "avatar": me["avatar"].clone(),
        "device_id": "desktop-tauri",
        "session_id": short_hash(&token),
    });
    *core.account.lock().unwrap_or_else(PoisonError::into_inner) = Some(account.clone());
    Ok(json!({ "phase": "authenticated", "account": account }))
}

// ---------------------------------------------------------------------------
// 会话列表 / 消息页
// ---------------------------------------------------------------------------

pub(crate) fn conversations_list(state: &AppState, params: &Value) -> Result<Value, BridgeError> {
    let filter = params
        .get("filter")
        .and_then(Value::as_str)
        .unwrap_or("all");
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE) as usize;
    let offset = cursor_usize(params);

    let me = current_user_id(state)?;
    let mut rows = Vec::new();
    for (conv, max_seq, max_at) in with_local(state, |s| s.local_messages_conversations())? {
        rows.push(conversation_summary_parts(
            state, &conv, &me, max_seq, max_at,
        ));
    }
    if filter == "unread" {
        rows.retain(|c| c["unread"].as_i64().unwrap_or(0) > 0);
    }
    if filter == "groups" {
        rows.retain(|c| c["kind"] == json!("group"));
    }
    if !query.is_empty() {
        rows.retain(|c| conversation_matches_query(c, &query));
    }
    rows.sort_by(|a, b| {
        b["pinned"]
            .as_bool()
            .cmp(&a["pinned"].as_bool())
            .then(b["last_at_ms"].as_str().cmp(&a["last_at_ms"].as_str()))
    });
    let total = rows.len();
    let items: Vec<Value> = rows.into_iter().skip(offset).take(limit).collect();
    let has_more = offset + items.len() < total;
    let next = if has_more {
        json!(offset + items.len())
    } else {
        Value::Null
    };
    Ok(json!({ "items": items, "next_cursor": next, "has_more": has_more }))
}

/// 会话卡片的标题或最后一条预览里（已小写）有没有这段查询词。
pub(crate) fn conversation_matches_query(conversation: &Value, query: &str) -> bool {
    ["title", "last_preview"].iter().any(|field| {
        conversation[*field]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains(query)
    })
}

/// 单个会话卡片（含最新一条消息的预览）。
pub(crate) fn conversation_summary(state: &AppState, conv_id: &str) -> Result<Value, BridgeError> {
    let me = current_user_id(state)?;
    let last = with_local(state, |s| {
        Ok(s.local_messages_page(conv_id, 0, 1)
            .map(|mut rows| rows.pop())
            .unwrap_or(None))
    })?;
    match last {
        Some(row) => {
            let payload = row.to_json();
            let mut c = conversation_summary_parts(state, conv_id, &me, row.seq, row.sent_at_ms);
            c["last_preview"] = json!(preview_of(&payload));
            c["last_at_ms"] = json!(iso_ms(row.sent_at_ms));
            Ok(c)
        }
        None => Ok(conversation_summary_parts(
            state,
            conv_id,
            &me,
            0,
            wxlike_core::types::now_ms() as i64,
        )),
    }
}

/// 会话标题：直聊用 kv 缓存的对端名（缺失时拉一次 profile 并缓存）；
/// 群聊用 group_info 的名字（同样缓存）。
pub(crate) fn conv_title(state: &AppState, conv_id: &str, me: &str, kind: &str) -> String {
    match kind {
        "direct" => {
            let peer = peer_of(conv_id, me).unwrap_or_else(|| conv_id.to_string());
            cached_or_fetch(state, &format!("peer_name:{peer}"), || {
                state
                    .http()
                    .expect_json("GET", &format!("/api/profile/{peer}"), None)
                    .ok()
                    .and_then(|p| p["name"].as_str().map(str::to_string))
                    .unwrap_or_else(|| peer.clone())
            })
        }
        _ => cached_or_fetch(state, &format!("group_name:{conv_id}"), || {
            state
                .group_info(conv_id)
                .ok()
                .and_then(|g| g["name"].as_str().map(str::to_string))
                .unwrap_or_else(|| conv_id.to_string())
        }),
    }
}

/// kv 缓存读取 + 未命中时取值并回写。
pub(crate) fn cached_or_fetch(
    state: &AppState,
    cache_key: &str,
    fetch: impl FnOnce() -> String,
) -> String {
    let cached = with_local(state, |s| Ok(s.kv_get(cache_key)))
        .ok()
        .flatten()
        .unwrap_or_default();
    if !cached.is_empty() {
        return cached;
    }
    let name = fetch();
    let _ = with_local(state, |s| s.kv_put(cache_key, &name));
    name
}

pub(crate) fn conversation_summary_parts(
    state: &AppState,
    conv_id: &str,
    me: &str,
    max_seq: i64,
    max_at: i64,
) -> Value {
    let kind = conv_kind(conv_id);
    // 标题：直聊用 kv 缓存的对端名（缺失时拉一次 profile 并缓存）；
    // 群聊用 group_info 的名字（同样缓存）。
    let title = conv_title(state, conv_id, me, kind);
    let unread = state
        .http()
        .conv_unread(conv_id)
        .ok()
        .and_then(|v| v["unread"].as_i64())
        .unwrap_or(0);
    let flags = with_local(state, |s| {
        Ok(s.kv_get(&format!("conv_flags:{conv_id}"))
            .and_then(|v| serde_json::from_str::<Value>(&v).ok())
            .unwrap_or(json!({})))
    })
    .unwrap_or(json!({}));
    let draft = with_local(state, |s| {
        Ok(s.kv_get(&format!("draft:{conv_id}")).unwrap_or_default())
    })
    .unwrap_or_default();
    let at = if max_seq > 0 {
        max_at
    } else {
        wxlike_core::types::now_ms() as i64
    };
    json!({
        "conv_id": conv_id,
        "kind": kind,
        "title": title,
        "unread": unread,
        "pinned": flags["pinned"].as_bool().unwrap_or(false),
        "muted": flags["muted"].as_bool().unwrap_or(false),
        "last_preview": "",
        "last_at_ms": iso_ms(at),
        "draft": draft,
    })
}

/// 服务端这一页并入本地库（INSERT OR IGNORE）：本地是唯一渲染源。
pub(crate) fn merge_server_history(state: &AppState, conv_id: &str, before: i64, limit: i64) {
    let Ok(reply) = state.http().expect_json(
        "GET",
        &format!("/api/history/{conv_id}?before_seq={before}&limit={limit}"),
        None,
    ) else {
        return;
    };
    let Some(rows) = reply["messages"].as_array() else {
        return;
    };
    let _ = with_local(state, |s| {
        for row in rows {
            let _ = s.local_messages_append(row);
        }
        Ok(())
    });
}
