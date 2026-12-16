fn act_messaging_conversations_list<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    conversations_list(state, params)
}

fn act_messaging_messages_page<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    messages_page(state, params)
}

fn act_messaging_send<R: tauri::Runtime>(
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
    // 请求级幂等键（契约 §4.2，形如 messaging.send:${convId}:${clientMsgId}）；
    // 空白键视为缺失，回退到 client_msg_id 组合去重。
    let idempotency_key = req
        .idempotency_key
        .as_deref()
        .map(str::trim)
        .filter(|k| !k.is_empty());
    message_send(
        app,
        state,
        core,
        params,
        conv_id,
        client_msg_id,
        idempotency_key,
    )
}

fn act_messaging_retry<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let msg_id = str_param("msg_id");
    if msg_id.is_empty() {
        return Err(BridgeError::Validation("消息不存在".into()));
    }
    let ob = state
        .outbox()
        .ok_or_else(|| BridgeError::Other("本地库未打开".into()))?;
    ob.requeue(&msg_id, wxlike_core::types::now_ms() as i64)
        .map_err(|e| BridgeError::Other(e.to_string()))?;
    Ok(json!({ "msg_id": msg_id, "state": "LOCAL_QUEUED" }))
}

fn act_messaging_recall<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let conv_id = str_param("conv_id");
    let msg_id = str_param("msg_id");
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

fn act_messaging_forward<R: tauri::Runtime>(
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

fn act_messaging_read<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let conv_id = str_param("conv_id");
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

fn act_messaging_conversation_pin<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let conv_id = str_param("conv_id");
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

fn act_messaging_conversation_read_all<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let convs = with_local(state, |s| s.conversations())?;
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

fn act_messaging_conversation_ensure<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let peer = str_param("user_id");
    let me = current_user_id(state)?;
    let conv_id = wxlike_client::direct_conv_id(&me, &peer);
    let mut conv = conversation_summary(state, &conv_id)?;
    conv["peer_user_id"] = json!(peer);
    emit_core(app, "conversation.upsert", &conv_id, conv.clone());
    Ok(conv)
}

fn act_messaging_draft_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let conv_id = str_param("conv_id");
    let text = with_local(state, |s| {
        Ok(s.kv_get(&format!("draft:{conv_id}")).unwrap_or_default())
    })?;
    Ok(json!({ "text": text }))
}

fn act_messaging_draft_save<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let conv_id = str_param("conv_id");
    let text = str_param("text");
    with_local(state, |s| {
        if text.is_empty() {
            s.kv_delete(&format!("draft:{conv_id}"))
        } else {
            s.kv_put(&format!("draft:{conv_id}"), &text)
        }
    })?;
    Ok(json!({ "saved": true }))
}

fn act_messaging_draft_clear<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let str_param = |key: &str| -> String {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let conv_id = str_param("conv_id");
    with_local(state, |s| s.kv_delete(&format!("draft:{conv_id}")))?;
    Ok(json!({ "cleared": true }))
}

fn outbox_pending(state: &AppState) -> i64 {
    state
        .outbox()
        .and_then(|ob| ob.pending_count().ok())
        .map(|n| n as i64)
        .unwrap_or(0)
}

fn session_projection(state: &AppState, core: &CoreState) -> Result<Value, BridgeError> {
    // 有凭据 → 服务端确证；凭据缺失 → signed_out；锁优先于一切。
    // （本地库没开时读不到 kv：投影如实说 signed_out，restore 负责开库。）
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
    let token = with_local(state, |s| Ok(s.kv_get("auth_token")))
        .ok()
        .flatten()
        .unwrap_or_default();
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

fn conversations_list(state: &AppState, params: &Value) -> Result<Value, BridgeError> {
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
    for (conv, max_seq, max_at) in with_local(state, |s| s.conversations())? {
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
fn conversation_matches_query(conversation: &Value, query: &str) -> bool {
    ["title", "last_preview"].iter().any(|field| {
        conversation[*field]
            .as_str()
            .unwrap_or_default()
            .to_lowercase()
            .contains(query)
    })
}

/// 单个会话卡片（含最新一条消息的预览）。
fn conversation_summary(state: &AppState, conv_id: &str) -> Result<Value, BridgeError> {
    let me = current_user_id(state)?;
    let last = with_local(state, |s| {
        Ok(s.page(conv_id, 0, 1)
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
fn conv_title(state: &AppState, conv_id: &str, me: &str, kind: &str) -> String {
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
fn cached_or_fetch(state: &AppState, cache_key: &str, fetch: impl FnOnce() -> String) -> String {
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

fn conversation_summary_parts(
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
fn merge_server_history(state: &AppState, conv_id: &str, before: i64, limit: i64) {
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
            let _ = s.append(row);
        }
        Ok(())
    });
}

fn messages_page(state: &AppState, params: &Value) -> Result<Value, BridgeError> {
    let conv_id = params
        .get("conv_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .unwrap_or(DEFAULT_PAGE_SIZE)
        .clamp(1, MAX_PAGE_SIZE) as i64;
    let before = cursor_i64(params);
    merge_server_history(state, conv_id, before, limit);
    let me = current_user_id(state)?;
    let page = state.local_history(conv_id, before, limit as usize)?;
    let rows = page["messages"].as_array().cloned().unwrap_or_default();
    let items: Vec<Value> = rows.iter().map(|r| row_to_message(r, &me)).collect();
    let has_more = (rows.len() as i64) == limit;
    let next = if has_more {
        rows.first()
            .and_then(|r| r.get("seq"))
            .map(|v| Value::String(v.to_string()))
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    Ok(json!({ "items": items, "next_cursor": next, "has_more": has_more }))
}

fn recipients_of(conv_id: &str, me: &str) -> Vec<String> {
    if conv_id.starts_with("d-") {
        peer_of(conv_id, me).into_iter().collect()
    } else {
        Vec::new() // 群消息由 hub 按成员表扇出
    }
}

fn message_send<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    params: &Value,
    conv_id: &str,
    client_msg_id: &str,
    idempotency_key: Option<&str>,
) -> Result<Value, BridgeError> {
    // 去重 key 组合：有 idempotency_key 用 conv_id + idempotency_key；
    // 没有就用 conv_id + client_msg_id；两者都没有则不进缓存（保持原行为，不凭空造 key）。
    let dedupe_token = idempotency_key
        .map(str::to_string)
        .or_else(|| {
            let c = client_msg_id.trim();
            (!c.is_empty()).then(|| c.to_string())
        });
    let dedupe_key = dedupe_token.map(|token| (conv_id.to_string(), token));
    // 缓存命中直接返回首次 Value（不二次发送、不二次 emit message.created）；
    // 并发同 key 由 CoreState 的进行中占位合并，错误不缓存。
    core.send_dedupe(dedupe_key.as_ref(), || {
        message_send_once(
            app,
            state,
            params,
            conv_id,
            client_msg_id,
            idempotency_key,
        )
    })
}

/// 实际发送：参数校验 → 按 body.kind 发送 → 本地回显 / emit。
/// 幂等缓存与并发合并由外层 [`message_send`] 负责。
///
/// `idempotency_key` 是请求级幂等键（契约 §4.2）：除了外层本地去重缓存，
/// 还会在 text/image 分支作为 `idempotency_key` 字段发给服务端
/// `POST /api/conv/{conv}/send`，由服务端按 `(user, conv, key)` 真去重。
fn message_send_once<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    params: &Value,
    conv_id: &str,
    client_msg_id: &str,
    idempotency_key: Option<&str>,
) -> Result<Value, BridgeError> {
    let body = params.get("body").cloned().unwrap_or(Value::Null);
    if conv_id.is_empty() || !body.is_object() {
        return Err(BridgeError::Validation("消息参数不合法".into()));
    }
    let me = current_user_id(state)?;
    let accepted = send_body_by_kind(state, conv_id, &me, &body, idempotency_key)?;
    if !accepted {
        // 只落本地 outbox：绝不伪造 `message.created`，也不报 SERVER_ACCEPTED。
        return Ok(json!({ "client_msg_id": client_msg_id, "state": "LOCAL_QUEUED" }));
    }
    notify_sent_message(app, state, conv_id, &me, client_msg_id)
}

/// 构造 `POST /api/conv/{conv}/send` 的 JSON body（服务端 `SendBody` 契约，
/// 见 `server/src/history/model.rs:109-133`）。
///
/// 幂等键放在 **body 字段**（服务端不读 `Idempotency-Key` 头）；无键 / 空白键时
/// 不插入该字段——绝不替调用方编键，那会让服务端把两条不同消息认成同一条。
/// 仅支持服务端 `/send` 接受的 `text` / `image`；其它 kind（file/voice/…）返回
/// `None`，调用方回退既有 QUIC 发送路径。
pub fn messaging_send_wire_body(
    kind: &str,
    text: &str,
    media_id: &str,
    key: Option<&str>,
) -> Option<Value> {
    let mut wire = serde_json::Map::new();
    match kind {
        "text" => {
            wire.insert("kind".to_string(), json!("text"));
            wire.insert("text".to_string(), json!(text));
        }
        "image" => {
            wire.insert("kind".to_string(), json!("image"));
            wire.insert("media_id".to_string(), json!(media_id));
        }
        _ => return None,
    }
    if let Some(key) = key.map(str::trim).filter(|k| !k.is_empty()) {
        wire.insert("idempotency_key".to_string(), json!(key));
    }
    Some(Value::Object(wire))
}

/// 把请求级幂等键规整为非空字面量；空白键视为缺失（绝不替调用方编造键）。
pub fn messaging_request_idempotency_key(idempotency_key: Option<&str>) -> Option<String> {
    idempotency_key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(str::to_string)
}

/// HTTP 失败回退 QUIC 时，用**同一字面幂等键**派生稳定的 QUIC 帧 `msg_id`。
///
/// 派生算法与服务端 `server/src/history/model/core.rs::idempotent_msg_id` 完全一致
/// （`SHA-256(key || user || conv)` 前 16 字节），使 HTTP 尝试与 QUIC 回退共享同一
/// 逻辑消息身份；QUIC hub 入站按 `env.msg_id` 做 replay 去重
/// （`crates/net/src/mq_hub/guards.rs::check_replay`）。同一 key 重试/重启重发都得到
/// 同一 `msg_id`，不会因回退通道不同而 mint 出新身份。
pub fn messaging_quic_fallback_msg_id(key: &str, user_id: &str, conv_id: &str) -> [u8; 16] {
    use sha2::Digest as _;
    let mut hasher = sha2::Sha256::new();
    for part in [key, user_id, conv_id] {
        hasher.update(part.as_bytes());
    }
    let digest = hasher.finalize();
    let mut id = [0u8; 16];
    id.copy_from_slice(&digest[..16]);
    id
}

/// HTTP 传输歧义（首次 `Ok(None)`，响应可能已到服务端但丢失）后，同键幂等重放的裁决。
///
/// - 重放成功 `Ok(Some)`：服务端已确认（首条已落库则返回原消息，否则重放创建），不再回退；
/// - 重放被明确拒绝 `Err`：服务端有响应但拒绝（如同键异参 409），直接报错，**不回退 QUIC**；
/// - 重放仍传输失败 `Ok(None)`：服务端不可达，才回退 QUIC 并复用同一 key 派生身份。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpIdemReplayDecision {
    /// 服务端已接受（含同键重放），无需 QUIC 回退。
    Accepted,
    /// 服务端明确拒绝，不得回退。
    Rejected,
    /// 仍不可达，回退 QUIC。
    QuicFallback,
}

/// 依据同键重放结果给出回退裁决（纯函数，便于单测钉死分支）。
pub fn decide_http_idem_replay(
    replay_transport_ok: bool,
    replay_rejected: bool,
) -> HttpIdemReplayDecision {
    if replay_transport_ok {
        HttpIdemReplayDecision::Accepted
    } else if replay_rejected {
        HttpIdemReplayDecision::Rejected
    } else {
        HttpIdemReplayDecision::QuicFallback
    }
}

/// 秘密会话只收密文：明文 text/image 走 QUIC 回退前必须与
/// `AppState::send_body_with_echo_status` 保持同一拦截，不能因回退路径绕过加密承诺。
fn ensure_plaintext_allowed(state: &AppState, conv_id: &str) -> Result<(), String> {
    if state.conv_is_secret(conv_id) {
        return Err("这是秘密聊天会话：只能发送加密消息，明文已取消发送".into());
    }
    Ok(())
}

impl AppState {
    /// HTTP 传输失败回退 QUIC 的文本发送：用同一 key 派生稳定 `msg_id`，
    /// 发送失败仍走既有 outbox 持久化（task_id=msg_id，重启后泵重发同一条 envelope）。
    /// 返回 `accepted`：true=QUIC 直连成功并已回显；false=已落 outbox 排队。
    pub(crate) fn send_text_status_idem(
        &self,
        conv_id: &str,
        to: Vec<String>,
        text: &str,
        key: &str,
    ) -> Result<bool, String> {
        ensure_plaintext_allowed(self, conv_id)?;
        let me = self.user_id()?;
        let mut env = wxlike_core::Envelope::with_body(
            conv_id,
            me.clone(),
            to,
            self.next_seq(),
            wxlike_core::MsgBody::Text(text.to_string()),
        );
        env.msg_id = messaging_quic_fallback_msg_id(key, &me, conv_id);
        match crate::wait(self.client()?.send(&env)) {
            Ok(()) => {
                self.append_own_echo(&env, None);
                Ok(true)
            }
            Err(err) => self.queue_for_retry(&env, &err, None).map(|_| false),
        }
    }

    /// 图片版 [`AppState::send_text_status_idem`]：QUIC 帧携带同一 key 派生的 msg_id。
    pub(crate) fn send_image_status_idem(
        &self,
        conv_id: &str,
        to: Vec<String>,
        media_id: &str,
        key: &str,
    ) -> Result<bool, String> {
        ensure_plaintext_allowed(self, conv_id)?;
        let me = self.user_id()?;
        let mut env = wxlike_core::Envelope::with_body(
            conv_id,
            me.clone(),
            to,
            self.next_seq(),
            wxlike_core::MsgBody::Bytes(media_id.as_bytes().to_vec()),
        );
        env.msg_id = messaging_quic_fallback_msg_id(key, &me, conv_id);
        match crate::wait(self.client()?.send(&env)) {
            Ok(()) => {
                self.append_own_echo(&env, None);
                Ok(true)
            }
            Err(err) => self.queue_for_retry(&env, &err, None).map(|_| false),
        }
    }
}

/// 带键文本发送：HTTP 幂等优先；首次传输歧义（响应丢失）时用**同一 key 重放**做
/// 「先查后发」确认，仍不可达才以同一 key 派生身份回退 QUIC。服务端明确拒绝则上抛，
/// 绝不回退 QUIC 绕过服务端幂等。
fn send_text_idem_fallback(
    state: &AppState,
    conv_id: &str,
    to: Vec<String>,
    text: &str,
    key: &str,
) -> Result<bool, BridgeError> {
    let wire = messaging_send_wire_body("text", text, "", Some(key))
        .ok_or_else(|| BridgeError::Other("构造文本发送体失败".into()))?;
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => return Ok(true),
        Err(e) => return Err(BridgeError::Other(e)),
        Ok(None) => {}
    }
    // 首次响应丢失/传输失败：同键幂等重放即服务端确认（首条已落库则返回原消息）。
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => Ok(true),
        Err(e) => Err(BridgeError::Other(e)),
        Ok(None) => Ok(state.send_text_status_idem(conv_id, to, text, key)?),
    }
}

/// 图片版 [`send_text_idem_fallback`]：HTTP 幂等 + 同键 QUIC 回退。
fn send_image_idem_fallback(
    state: &AppState,
    conv_id: &str,
    to: Vec<String>,
    media_id: &str,
    key: &str,
) -> Result<bool, BridgeError> {
    let wire = messaging_send_wire_body("image", "", media_id, Some(key))
        .ok_or_else(|| BridgeError::Other("构造图片发送体失败".into()))?;
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => return Ok(true),
        Err(e) => return Err(BridgeError::Other(e)),
        Ok(None) => {}
    }
    match state.send_message_http(conv_id, to.clone(), &wire) {
        Ok(Some(_)) => Ok(true),
        Err(e) => Err(BridgeError::Other(e)),
        Ok(None) => Ok(state.send_image_status_idem(conv_id, to, media_id, key)?),
    }
}

/// 按 body.kind 分派到对应的 AppState 发送方法。
///
/// text/image 在带请求级 `idempotency_key` 时优先走服务端 HTTP 幂等发送
/// （`AppState::send_message_http`）：服务端按 `(user, conv, key)` 去重，同键重放
/// 返回同一 `msg_id`。传输层失败（`Ok(None)`）先同键重放确认，再回退 QUIC 保投递；
/// 服务端明确拒绝（`Err`，含同键异参 409）直接报错，不回退以免绕过服务端幂等。
/// 无键或其它 kind 保持既有 QUIC 行为不变。
fn send_body_by_kind(
    state: &AppState,
    conv_id: &str,
    me: &str,
    body: &Value,
    idempotency_key: Option<&str>,
) -> Result<bool, BridgeError> {
    let to = recipients_of(conv_id, me);
    let kind = body["kind"].as_str().unwrap_or_default();
    let key = messaging_request_idempotency_key(idempotency_key);
    match kind {
        "text" => {
            let text = body["text"].as_str().unwrap_or_default();
            if text.trim().is_empty() {
                return Err(BridgeError::Validation("不能发送空消息".into()));
            }
            match key.as_deref() {
                Some(key) => send_text_idem_fallback(state, conv_id, to, text, key),
                None => Ok(state.send_text_status(conv_id, to, text)?),
            }
        }
        "image" => {
            let media_id = body["media_id"].as_str().unwrap_or_default();
            if media_id.is_empty() {
                return Err(BridgeError::Validation("图片尚未上传".into()));
            }
            match key.as_deref() {
                Some(key) => send_image_idem_fallback(state, conv_id, to, media_id, key),
                None => Ok(state.send_image_status(conv_id, to, media_id)?),
            }
        }
        "file" => Ok(state.send_file_status(
            conv_id,
            to,
            body["media_id"].as_str().unwrap_or_default(),
            body["name"].as_str().unwrap_or_default(),
            body["size"].as_u64().unwrap_or(0),
            body["sha256"].as_str().unwrap_or(""),
        )?),
        "voice" => Ok(state.send_voice_status(
            conv_id,
            to,
            body["media_id"].as_str().unwrap_or_default(),
            body["duration_ms"].as_u64().unwrap_or(0) as u32,
            Vec::new(),
        )?),
        "sticker" => Ok(state.send_sticker_status(
            conv_id,
            to,
            body["media_id"].as_str().unwrap_or_default(),
            "default",
            body["sticker"].as_str().unwrap_or_default(),
        )?),
        other => {
            return Err(BridgeError::NotImpl(format!("暂不支持发送 {other} 消息")));
        }
    }
}

/// 发送落库后的本地回显：最新一条推给 UI 立即上屏。
fn notify_sent_message<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    conv_id: &str,
    me: &str,
    client_msg_id: &str,
) -> Result<Value, BridgeError> {
    let last = with_local(state, |s| {
        Ok(s.page(conv_id, 0, 1)
            .map(|mut rows| rows.pop())
            .unwrap_or(None))
    })?;
    let Some(row) = last else {
        return Ok(json!({ "client_msg_id": client_msg_id, "state": "SERVER_ACCEPTED" }));
    };
    let payload = row.to_json();
    let message = row_to_message(&payload, me);
    let msg_id = message["msg_id"].clone();
    emit_core(app, "message.created", conv_id, message.clone());
    emit_core(
        app,
        "conversation.upsert",
        conv_id,
        json!({ "conv_id": conv_id, "last_preview": preview_of(&payload), "last_at_ms": message["created_at_ms"] }),
    );
    Ok(json!({ "msg_id": msg_id, "client_msg_id": client_msg_id, "state": "SERVER_ACCEPTED" }))
}

// ---------------------------------------------------------------------------
// 关系 / 搜索 / 偏好
// ---------------------------------------------------------------------------

// ===== 合并自 domains/chat.inc（B1 双套域碎片收口，符号不重叠）=====

// ===========================================================================
// G03 桌面聊天三块桥碎片：本地历史 / 会话管理 / 秘密聊天。
//
// 注册协议（desktop-bridge-contract.md 第七节）——本文件**只定义处理器，不注册**：
//   1. R1 在 `core_bridge.rs` 中、`dispatch.inc`/`messaging.inc` 之后加
//      `include!("domains/chat.inc");`（与 domains/calls.inc 同范式）。
//   2. R1 在 `dispatch.inc` 的 `route_for` 加路由臂：
//        `("secret", _) => chat_router,`
//      并在 `messaging_router` 的 match 中加：
//        `"messaging.history.page" | "messaging.history.search" |
//         "messaging.history.jump" | "messaging.history.retention.get" |
//         "messaging.history.retention.set" | "messaging.history.purge" |
//         "messaging.history.clear" | "messaging.history.stats" =>
//            act_messaging_history_*（或直接 `chat_router(app, state, core, req)`）,
//        `"messaging.session.list" | ... "messaging.session.recover_window" =>
//            chat_router(app, state, core, req),`
//      （`messaging.history.*`/`messaging.session.*` 前缀仍属 `messaging` 域，
//        必须进 `messaging_router`，不能只靠 route_for 的前缀路由。）
//   3. R1/W1 把下列 action id 加入 `support_state.inc` 的 `IMPLEMENTED_ACTIONS`
//      （或先 `STUBBED_ACTIONS`，但本碎片对未接通项返回的是 NOT_IMPLEMENTED 错误，
//        不是 stub 成功）：
//        messaging.history.page/search/jump/retention.get/retention.set/
//          purge/clear/stats
//        messaging.session.list/pin/mute/archive/mark_unread/mark_read/
//          delete_local/restore/delete_everywhere/batch/recover_window
//        secret.session.agree/enable/status/disable/exit_clear/
//          secret.message.burn/tick/secret.policy.get
//   4. 可选：R1 登记 `wxlike-features-messaging` workspace member 并给
//      `ui/src-tauri/Cargo.toml` 加依赖后，把本碎片中标记
//      `// [WIRING]` 的 NOT_IMPLEMENTED 处理器改为调用 `ChatService`
//      （本地历史 purge/clear/stats、全端删除、秘密协商）。
//
// 诚实口径：
//   * 本碎片当前**不依赖** wxlike-features-messaging（R1 未登记），因此会话本地
//     状态用既有 `core_kv` 持久化（真实落盘、幂等），历史分页走既有 LocalStore；
//     域 crate `crates/message` + `crates/features/messaging` 提供权威实现与测试。
//   * 秘密聊天**没有真实 E2EE 协商通道**：`secret.session.agree/enable` 显式
//     `BridgeError::NotImpl`，绝不返回伪造密钥或 enabled=true。阅后即焚计时器只在
//     进程内存（static Mutex），密钥/明文不落盘。
//   * 不使用 raw IPC；全部经 `CoreRequest`/`BridgeError`/`emit_core` 既有通道。
// ===========================================================================

// ---- 会话本地状态的 kv 键（与既有 conv_flags 同库，按用户隔离的新键带 user 前缀）----
fn chat_conv_flags_key(conv_id: &str) -> String {
    format!("conv_flags:{conv_id}") // 复用 messaging.inc 既有键，保证列表/菜单同源
}
fn chat_unread_mark_key(conv_id: &str) -> String {
    format!("chat:unread_mark:{conv_id}")
}
fn chat_local_delete_key(conv_id: &str) -> String {
    format!("chat:local_delete:{conv_id}")
}
fn chat_retention_key(conv_id: &str) -> String {
    if conv_id.trim().is_empty() {
        "chat:retention:*".to_string()
    } else {
        format!("chat:retention:{conv_id}")
    }
}

/// 本地删除恢复窗口：7 天（与 wxlike-message::DELETE_RECOVER_WINDOW_MS 同值）。
const CHAT_DELETE_RECOVER_WINDOW_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// 秘密消息阅后即焚默认 TTL：60 秒；合法区间 1 秒 ~ 7 天。
const CHAT_SECRET_DEFAULT_TTL_MS: u64 = 60_000;
const CHAT_SECRET_MAX_TTL_MS: u64 = 7 * 24 * 3600 * 1000;

/// 进程内秘密消息销毁计时器（只存 id/时间，不存明文/密钥；退出即清空）。
/// 用 `OnceLock` 做首次访问初始化：`Mutex::new(HashMap::new())` 不能作为 static
/// 初始化表达式（E0015，非 const），`get_or_init` 内部完成惰性构造，不使用 unsafe。
static CHAT_SECRET_BURNS: std::sync::OnceLock<
    std::sync::Mutex<std::collections::HashMap<String, (String, u64, u64)>>,
> = std::sync::OnceLock::new();

fn chat_burns() -> &'static std::sync::Mutex<
    std::collections::HashMap<String, (String, u64, u64)>,
> {
    CHAT_SECRET_BURNS.get_or_init(|| {
        std::sync::Mutex::new(std::collections::HashMap::new())
    })
}

fn chat_burn_key(conv_id: &str, msg_id: &str) -> String {
    format!("{conv_id}\u{1}{msg_id}")
}

/// 极简 query 编码（不引新依赖）：unreserved 原样，其余百分号编码。
fn chat_url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char)
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

// ===========================================================================
// 路由总入口（R1 在 dispatch.inc 注册后生效；当前文件未被 include，不参与编译）
// ===========================================================================
pub(crate) fn chat_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        // 本地历史
        "messaging.history.page" => act_messaging_history_page(app, state, core, req),
        "messaging.history.search" => act_messaging_history_search(app, state, core, req),
        "messaging.history.jump" => act_messaging_history_jump(app, state, core, req),
        "messaging.history.retention.get" => {
            act_messaging_history_retention_get(app, state, core, req)
        }
        "messaging.history.retention.set" => {
            act_messaging_history_retention_set(app, state, core, req)
        }
        "messaging.history.purge" => act_messaging_history_purge(app, state, core, req),
        "messaging.history.clear" => act_messaging_history_clear(app, state, core, req),
        "messaging.history.stats" => act_messaging_history_stats(app, state, core, req),
        // 会话管理
        "messaging.session.list" => act_messaging_session_list(app, state, core, req),
        "messaging.session.pin" => act_messaging_session_pin(app, state, core, req),
        "messaging.session.mute" => act_messaging_session_mute(app, state, core, req),
        "messaging.session.archive" => act_messaging_session_archive(app, state, core, req),
        "messaging.session.mark_unread" => act_messaging_session_mark_unread(app, state, core, req),
        "messaging.session.mark_read" => act_messaging_session_mark_read(app, state, core, req),
        "messaging.session.delete_local" => {
            act_messaging_session_delete_local(app, state, core, req)
        }
        "messaging.session.restore" => act_messaging_session_restore(app, state, core, req),
        "messaging.session.delete_everywhere" => {
            act_messaging_session_delete_everywhere(app, state, core, req)
        }
        "messaging.session.batch" => act_messaging_session_batch(app, state, core, req),
        "messaging.session.recover_window" => {
            act_messaging_session_recover_window(app, state, core, req)
        }
        // 秘密聊天
        "secret.session.agree" => act_secret_session_agree(app, state, core, req),
        "secret.session.enable" => act_secret_session_enable(app, state, core, req),
        "secret.session.status" => act_secret_session_status(app, state, core, req),
        "secret.session.disable" => act_secret_session_disable(app, state, core, req),
        "secret.session.exit_clear" => act_secret_session_exit_clear(app, state, core, req),
        "secret.message.burn" => act_secret_message_burn(app, state, core, req),
        "secret.message.tick" => act_secret_message_tick(app, state, core, req),
        "secret.policy.get" => act_secret_policy_get(app, state, core, req),
        other => Err(BridgeError::Other(format!(
            "chat.inc 未登记 action：{other}"
        ))),
    }
}

// ===========================================================================
// 本地历史
// ===========================================================================

fn act_messaging_history_page<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let conv_id = param_str(params, "conv_id")?;
    let before_seq = field_i64(params, "before_seq").unwrap_or(0).max(0) as u64;
    let limit = field_i64(params, "limit").unwrap_or(50).clamp(1, 500) as usize;
    // 多取一条判断 has_more；LocalStore.page 内部按 DESC 取后反转为升序。
    let rows = with_local(state, |s| s.page(&conv_id, before_seq as i64, limit + 1))?;
    let has_more = rows.len() > limit;
    let items: Vec<Value> = rows.iter().take(limit).map(|r| r.to_json()).collect();
    let next_before_seq = if has_more {
        items
            .first()
            .and_then(|v| v.get("seq").and_then(Value::as_i64))
    } else {
        None
    };
    Ok(json!({
        "items": items,
        "next_before_seq": next_before_seq,
        "has_more": has_more,
        "source": "local",
    }))
}

fn act_messaging_history_search<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let query = param_str(params, "query")?;
    let conv_id = opt_str(params, "conv_id")?;
    let limit = field_i64(params, "limit").unwrap_or(50).clamp(1, 200);
    // 在线搜索走既有服务端路由 GET /api/search/messages（server/src/history/mod.rs）。
    // 离线时 authed_json 传输层失败如实折成 OFFLINE，不返回假结果。
    let mut path = format!(
        "/api/search/messages?q={}&limit={limit}",
        chat_url_encode(&query)
    );
    if !conv_id.trim().is_empty() {
        path.push_str(&format!("&conv_id={}", chat_url_encode(&conv_id)));
    }
    authed_json(state, "GET", &path, None, None)
}

fn act_messaging_history_jump<R: tauri::Runtime>(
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
    let before = field_i64(params, "before").unwrap_or(20).clamp(0, 200) as usize;
    let after = field_i64(params, "after").unwrap_or(20).clamp(0, 200) as usize;
    // LocalStore 只有 before 方向分页：取 <= target 的窗口（before+after+1 条）。
    let fetch = before + after + 1;
    let rows = with_local(state, |s| s.page(&conv_id, (target_seq + 1) as i64, fetch))?;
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

fn act_messaging_history_retention_get<R: tauri::Runtime>(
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
            "retention_days": 180,
            "max_messages": 10000,
            "source": "default",
        })),
    }
}

fn act_messaging_history_retention_set<R: tauri::Runtime>(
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
        if !(0..=3650).contains(&d) {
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
                "retention_days": 180,
                "max_messages": 10000,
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

fn act_messaging_history_purge<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core, state, req);
    // [WIRING] 真实清理在 wxlike-message::local_history_purge（按保留期/容量 DELETE）。
    // 桥内 LocalStore 未暴露删除原语，R1 登记 wxlike-features-messaging 依赖后接通。
    Err(BridgeError::NotImpl(
        "本地历史保留期/容量清理由 wxlike-features-messaging::ChatService::history_purge 提供；\
         待 R1 登记 workspace member 与 ui 依赖后接通，当前桥不做假删除"
            .into(),
    ))
}

fn act_messaging_history_clear<R: tauri::Runtime>(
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

fn act_messaging_history_stats<R: tauri::Runtime>(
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

fn act_messaging_session_list<R: tauri::Runtime>(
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
fn chat_session_set_flag<R: tauri::Runtime>(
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

fn act_messaging_session_pin<R: tauri::Runtime>(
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

fn act_messaging_session_mute<R: tauri::Runtime>(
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

fn act_messaging_session_archive<R: tauri::Runtime>(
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

fn act_messaging_session_mark_unread<R: tauri::Runtime>(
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

fn act_messaging_session_mark_read<R: tauri::Runtime>(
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

fn act_messaging_session_delete_local<R: tauri::Runtime>(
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

fn act_messaging_session_restore<R: tauri::Runtime>(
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

fn act_messaging_session_delete_everywhere<R: tauri::Runtime>(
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
fn chat_session_op<R: tauri::Runtime>(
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

fn act_messaging_session_batch<R: tauri::Runtime>(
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

fn act_messaging_session_recover_window<R: tauri::Runtime>(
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

fn act_secret_session_agree<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core, req);
    // 无真实 E2EE 会话密钥协商通道：adapter 缺省实现即 NOT_IMPLEMENTED。
    // 绝不返回伪造 proposal_id/密钥或 active 状态。
    Err(BridgeError::NotImpl(
        "秘密聊天会话密钥协商通道尚未接入（无真实 E2EE 传输适配器）；\
         不会伪造密钥或加密成功。阅后即焚计时与策略标记当前可用。"
            .into(),
    ))
}

fn act_secret_session_enable<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core, req);
    // fail-closed：协商未接通前不允许"启用成功"。
    Err(BridgeError::NotImpl(
        "秘密聊天启用需要先接通会话密钥协商与 E2EE 传输；当前未接入，\
         不返回 enabled=true。可使用 secret.session.status 查看本机策略。"
            .into(),
    ))
}

fn secret_policy_json() -> Value {
    json!({
        "screenshot_blocked": true,
        "forward_disabled": true,
        "copy_disabled": true,
        "exit_clear": true,
        "burn_after_read": true,
        "enforcement": "ui_only_until_native_channel",
    })
}

fn act_secret_session_status<R: tauri::Runtime>(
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

fn act_secret_session_disable<R: tauri::Runtime>(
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

fn act_secret_session_exit_clear<R: tauri::Runtime>(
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

fn act_secret_message_burn<R: tauri::Runtime>(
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

fn act_secret_message_tick<R: tauri::Runtime>(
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

fn act_secret_policy_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core, req);
    Ok(secret_policy_json())
}
