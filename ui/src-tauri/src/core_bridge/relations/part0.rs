use super::super::*;

pub(crate) fn act_relations_list<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    relations_list(state, params)
}

pub(crate) fn act_relations_requests_incoming<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let reply = state.friend_requests_incoming()?;
    let mut rows = Vec::new();
    for item in reply.as_array().cloned().unwrap_or_default() {
        // 服务端字段是 `from_uid`（crates/platform/src/friends.rs 的
        // `RequestRow`，旧 UI 的 `ui_commands.rs:135` 也读这个）。旧代码读
        // `from_user_id` → 恒缺省，于是每条申请的 `from.user_id`/`from.name`
        // 都是空串，新 UI 的"新好友"页看不出是谁在申请（#296 附带发现）。
        let from_id = item["from_uid"]
            .as_str()
            .or_else(|| item["from_user_id"].as_str())
            .unwrap_or_default()
            .to_string();
        // 显示名与直聊标题同一套：kv 缓存 + profile 兜底，取不到就用 id。
        let from_name = if from_id.is_empty() {
            String::new()
        } else {
            cached_or_fetch(state, &format!("peer_name:{from_id}"), || {
                state
                    .http()
                    .expect_json("GET", &format!("/api/profile/{from_id}"), None)
                    .ok()
                    .and_then(|p| p["name"].as_str().map(str::to_string))
                    .unwrap_or_else(|| from_id.clone())
            })
        };
        rows.push(json!({
            "request_id": item["id"].clone(),
            "from": { "user_id": from_id, "name": from_name },
            "message": item["message"].as_str().unwrap_or_default().to_string(),
            "status": "PENDING",
            "created_at_ms": iso_ms(item["created_at"].as_i64().unwrap_or_default()),
        }));
    }
    Ok(Value::Array(rows))
}

pub(crate) fn act_relations_request_send<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let target = param_str_or_empty(params, "user_id");
    let message = param_str_or_empty(params, "message");
    if target.is_empty() {
        return Err(BridgeError::Validation("请选择联系人".into()));
    }
    state.friend_request(&target, &message)?;
    Ok(json!({ "request_id": format!("out-{}", req.request_id), "status": "PENDING" }))
}

pub(crate) fn act_relations_request_accept<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let request_id = param_str_or_empty(params, "request_id");
    let accept = req.action_id.ends_with("accept");
    if accept {
        state.friend_accept(&request_id)?;
    } else {
        state.friend_decline(&request_id)?;
    }
    Ok(json!({ "status": if accept { "ACCEPTED" } else { "DECLINED" } }))
}

pub(crate) fn act_relations_block<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let user_id = param_str_or_empty(params, "user_id");
    let blocked = params
        .get("blocked")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if blocked {
        authed_json(
            state,
            "POST",
            "/api/blocks",
            Some(&json!({ "user_id": user_id })),
            None,
        )?;
    } else {
        authed_json(
            state,
            "DELETE",
            &format!("/api/blocks/{user_id}"),
            None,
            None,
        )?;
    }
    Ok(json!({ "user_id": user_id, "blocked": blocked }))
}

pub(crate) fn act_relations_note_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let user_id = param_str_or_empty(params, "user_id");
    let note = param_str_or_empty(params, "note");
    authed_json(
        state,
        "PUT",
        &format!("/api/friends/{user_id}/remark"),
        Some(&json!({ "remark": note })),
        None,
    )?;
    Ok(json!({ "user_id": user_id, "note": note }))
}

pub(crate) fn act_relations_tag_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let user_id = param_str_or_empty(params, "user_id");
    let key = format!("contact_meta:{user_id}");
    let mut meta = with_local(state, |s| {
        Ok(s.kv_get(&key)
            .and_then(|v| serde_json::from_str::<Value>(&v).ok())
            .unwrap_or(json!({})))
    })?;
    if req.action_id.ends_with("tag.set") {
        meta["tags"] = params.get("tags").cloned().unwrap_or(json!([]));
    } else {
        meta["star"] = params.get("star").cloned().unwrap_or(json!(false));
    }
    with_local(state, |s| s.kv_put(&key, &meta.to_string()))?;
    // 投影只有一处真相：base_contact 读的就是刚写进去的同一个 kv 键，
    // 且对 tags/star 都做了类型兜底。旧代码在此又用
    // `contact["tags"] = meta["tags"].clone()` 覆写一遍，于是
    // `relations.star.set` 会把没设过标签的联系人的 tags 写成 **null**
    // （契约是 string[]，contacts-page.tsx 直接 contact.tags.length → 崩）。
    // #296 删掉这层覆写：分支只改自己的字段，投影交给 base_contact。
    let contact = base_contact(state, &user_id)?;
    emit_core(app, "contact.updated", &user_id, contact.clone());
    Ok(contact)
}

pub(crate) fn act_relations_profile<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let user_id = param_str_or_empty(params, "user_id");
    let profile = authed_json(state, "GET", &format!("/api/profile/{user_id}"), None, None)?;
    let mut value = json!({
        "user_id": profile["user_id"].clone(),
        "name": profile["name"].clone(),
        "avatar": profile["avatar"].clone(),
        "signature": profile["signature"].clone(),
        "is_friend": true,
        "blocked": false,
        "common_groups": [],
    });
    if let Some(remark) = remark_of(state, &user_id) {
        value["note"] = json!(remark);
    }
    Ok(value)
}

pub(crate) fn act_relations_common_groups<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let user_id = param_str_or_empty(params, "user_id");
    let groups = state.groups_mine()?;
    let mut out = Vec::new();
    for g in groups.as_array().cloned().unwrap_or_default() {
        let gid = g["group_id"].as_str().unwrap_or_default().to_string();
        let in_group = state
            .group_info(&gid)
            .ok()
            .and_then(|info| info["members"].as_array().cloned())
            .map(|members| {
                members
                    .iter()
                    .any(|x| x["user_id"] == json!(user_id) || x["member_id"] == json!(user_id))
            });
        if in_group == Some(true) {
            out.push(json!({ "group_id": gid, "name": g["name"].clone() }));
        }
    }
    Ok(Value::Array(out))
}

pub(crate) fn act_relations_group_members<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let params = &req.params;
    let group_id = param_str_or_empty(params, "group_id");
    let info = state.group_info(&group_id)?;
    let me = current_user_id(state)?;
    let mut members = Vec::new();
    for m in info["members"].as_array().cloned().unwrap_or_default() {
        members.push(json!({
                    "user_id": m["user_id"].as_str().filter(|s| !s.is_empty()).or_else(|| m["member_id"].as_str()).unwrap_or_default().to_string(),
                    "name": m["name"].as_str().filter(|s| !s.is_empty()).or_else(|| m["member_id"].as_str()).unwrap_or_default().to_string(),
                    "role": m["role"].as_str().map(|r| json!(r)).unwrap_or_else(|| json!("member")),
                    // 我在本群的备注（服务端 MemberRow.my_remark，groups.rs list_members）。
                    "my_remark": m["my_remark"].as_str().unwrap_or_default().to_string(),
                    "joined_at_ms": iso_ms(m["joined_at"].as_i64().unwrap_or_default()),
                }));
    }
    let my_role = info["members"]
        .as_array()
        .and_then(|a| {
            a.iter()
                .find(|m| m["user_id"] == json!(me) || m["member_id"] == json!(me))
        })
        .map(|m| {
            m["role"]
                .as_str()
                .map(|r| json!(r))
                .unwrap_or_else(|| json!("member"))
        })
        .unwrap_or_else(|| json!("member"));
    Ok(json!({
        "group_id": group_id,
        "name": info["name"].clone(),
        "owner_uid": info["owner_uid"].clone(),
        "visibility": info["visibility"].clone(),
        "my_role": my_role,
        "members": members,
    }))
}

pub(crate) fn act_relations_group_kick<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let params = &req.params;
    let group_id = param_str_or_empty(params, "group_id");
    let user_id = param_str_or_empty(params, "user_id");
    // 空 id 会拼出 `/api/groups//members/` 这种畸形路径，先拦掉。
    if group_id.is_empty() || user_id.is_empty() {
        return Err(BridgeError::Validation(
            "group_id 与 user_id 都不能为空".into(),
        ));
    }
    // 真路由：crates/platform/src/groups.rs 的
    // `.route("/api/groups/{group_id}/members/{user_id}", delete(remove_member))`
    // ——owner-only、拒绝移除群主，与 CLI `group.kick`
    // （crates/client/src/execute/handlers.rs:208）走同一条，不另起一套业务逻辑。
    // 该端点成功时 204 空体：authed_json 走 reply_json，空体归为 {}，不会解码报错。
    authed_json(
        state,
        "DELETE",
        &format!("/api/groups/{group_id}/members/{user_id}"),
        None,
        None,
    )?;
    // UI 的 kick() 自己会 group.reload()；这条事件是给"没点踢人但开着群页"的
    // 其它投影用的（store.tsx 认 group.members.updated → 增量刷新）。
    emit_core(
        app,
        "group.members.updated",
        &group_id,
        json!({ "group_id": group_id, "removed": user_id }),
    );
    Ok(json!({ "group_id": group_id, "removed": user_id }))
}

/// 一条已规划好的群设置写：字段名 + 实际打到服务端的方法/路径/请求体。
/// 规划与执行分开，便于在 tests.inc 里对"哪些字段真支持"做纯函数单测。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PlannedGroupWrite {
    pub(crate) field: &'static str,
    pub(crate) method: &'static str,
    pub(crate) path: String,
    pub(crate) body: Value,
}

/// 把 `relations.group.settings.set` 的入参规划成服务端真实路由的写序列。
///
/// 服务端 `crates/platform/src/groups.rs` 只挂了 `GET /api/groups/{id}`（读群信息），
/// **没有** `PUT /api/groups/{id}` 改名路由；真支持的写入口在 `groups_admin.rs`：
/// - 入群审批 `PUT /api/groups/{id}/approval` `{on}`
/// - 全员禁言 `PUT /api/groups/{id}/mute-all` `{on}`
/// - 群可见性 `PUT /api/groups/{id}/visibility` `{visibility}`（仅 public/private）
/// 群名、公告、我的备注各有独立 action（announcement.set / remark.set）。
/// 出现 `name` 时整体拒绝（不做部分写入），明确返回 NOT_IMPLEMENTED 而不是打到 405。
pub(crate) fn plan_group_settings_writes(
    group_id: &str,
    params: &Value,
) -> Result<Vec<PlannedGroupWrite>, BridgeError> {
    if params.get("name").is_some() {
        return Err(BridgeError::NotImpl(
            "群名称修改未接入：服务端未提供群改名接口（PUT /api/groups/{group_id} 未挂载），当前版本不能修改群名".into(),
        ));
    }
    let mut writes = Vec::new();
    if let Some(v) = params.get("join_approval") {
        let on = v
            .as_bool()
            .ok_or_else(|| BridgeError::Validation("join_approval 必须是布尔值".into()))?;
        writes.push(PlannedGroupWrite {
            field: "join_approval",
            method: "PUT",
            path: format!("/api/groups/{group_id}/approval"),
            body: json!({ "on": on }),
        });
    }
    if let Some(v) = params.get("all_muted") {
        let on = v
            .as_bool()
            .ok_or_else(|| BridgeError::Validation("all_muted 必须是布尔值".into()))?;
        writes.push(PlannedGroupWrite {
            field: "all_muted",
            method: "PUT",
            path: format!("/api/groups/{group_id}/mute-all"),
            body: json!({ "on": on }),
        });
    }
    if let Some(v) = params.get("visibility") {
        let vis = v
            .as_str()
            .ok_or_else(|| BridgeError::Validation("visibility 必须是字符串".into()))?;
        if !matches!(vis, "public" | "private") {
            return Err(BridgeError::Validation(
                "visibility 只支持 public / private（服务端 set_group_visibility 口径）".into(),
            ));
        }
        writes.push(PlannedGroupWrite {
            field: "visibility",
            method: "PUT",
            path: format!("/api/groups/{group_id}/visibility"),
            body: json!({ "visibility": vis }),
        });
    }
    if writes.is_empty() {
        return Err(BridgeError::Validation(
            "没有可写的群设置字段：支持 join_approval / all_muted / visibility；群名服务端未开放修改，公告与我的备注请走独立 action".into(),
        ));
    }
    Ok(writes)
}

pub(crate) fn act_relations_group_settings_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let group_id = param_path_id(&req.params, "group_id")?;
    let writes = plan_group_settings_writes(&group_id, &req.params)?;
    let mut updated = Vec::new();
    for w in &writes {
        authed_json(state, w.method, &w.path, Some(&w.body), None)?;
        updated.push(w.field);
    }
    emit_core(
        app,
        "group.updated",
        &group_id,
        json!({ "group_id": group_id, "updated": updated }),
    );
    Ok(json!({ "group_id": group_id, "updated": updated }))
}

/// 拉人入群：`POST /api/groups/{id}/members` `{user_ids: string[]}`（groups.rs add_members）。
pub(crate) fn act_relations_group_member_add<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let group_id = param_path_id(&req.params, "group_id")?;
    let user_ids = string_array_param(&req.params, "user_ids")?;
    if user_ids.is_empty() {
        return Err(BridgeError::Validation(
            "user_ids 至少需要一个用户 id".into(),
        ));
    }
    let reply = authed_json(
        state,
        "POST",
        &format!("/api/groups/{group_id}/members"),
        Some(&group_member_add_body(&user_ids)),
        None,
    )?;
    let added = reply["added"].as_i64().unwrap_or(0);
    emit_core(
        app,
        "group.members.updated",
        &group_id,
        json!({ "group_id": group_id, "added": added }),
    );
    Ok(json!({ "group_id": group_id, "added": added }))
}

pub(crate) fn group_member_add_body(user_ids: &[String]) -> Value {
    json!({ "user_ids": user_ids })
}

/// 移除群成员：`DELETE /api/groups/{id}/members/{user_id}`（groups.rs remove_member）。
/// 与 `relations.group.kick` 是同一条服务端路由的两个 action 名；处理器各自独立
/// （catalog_drift 的共享处理器白名单只登记一个 fn 服务多条臂的情况）。
pub(crate) fn act_relations_group_member_remove<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let group_id = param_path_id(&req.params, "group_id")?;
    let user_id = param_path_id(&req.params, "user_id")?;
    authed_json(
        state,
        "DELETE",
        &format!("/api/groups/{group_id}/members/{user_id}"),
        None,
        None,
    )?;
    emit_core(
        app,
        "group.members.updated",
        &group_id,
        json!({ "group_id": group_id, "removed": user_id }),
    );
    Ok(json!({ "group_id": group_id, "removed": user_id }))
}

/// 读群公告：`GET /api/groups/{id}/announcement`；服务端无公告时回 404，
/// 这里投影成 `exists:false` 的空公告而不是报错（UI 据此显示空编辑框）。
pub(crate) fn act_relations_group_announcement_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let group_id = param_path_id(&req.params, "group_id")?;
    let (status, value) = call_platform(
        state,
        "GET",
        &format!("/api/groups/{group_id}/announcement"),
        None,
        None,
    )?;
    if status.as_u16() == 404 {
        return Ok(group_announcement_payload(&group_id, None));
    }
    if status.as_u16() >= 400 {
        return Err(status_error(
            status,
            value,
            &format!("/api/groups/{group_id}/announcement"),
        ));
    }
    Ok(group_announcement_payload(&group_id, Some(&value)))
}

pub(crate) fn group_announcement_payload(group_id: &str, value: Option<&Value>) -> Value {
    match value {
        None => json!({
            "group_id": group_id,
            "exists": false,
            "text": null,
            "media_id": null,
            "updated_at_ms": null,
        }),
        Some(v) => json!({
            "group_id": group_id,
            "exists": true,
            "text": v["text"].as_str().unwrap_or_default(),
            "media_id": v["media_id"].as_str().unwrap_or_default(),
            "updated_at_ms": iso_ms(v["updated_at"].as_i64().unwrap_or_default()),
        }),
    }
}

/// 写群公告：`PUT /api/groups/{id}/announcement` `{text, media_id}`（管理员权限，服务端鉴权）。
pub(crate) fn act_relations_group_announcement_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = core;
    let group_id = param_path_id(&req.params, "group_id")?;
    let text = param_str(&req.params, "text")?;
    let media_id = opt_str(&req.params, "media_id")?;
    authed_json(
        state,
        "PUT",
        &format!("/api/groups/{group_id}/announcement"),
        Some(&json!({ "text": text, "media_id": media_id })),
        None,
    )?;
    emit_core(
        app,
        "group.updated",
        &group_id,
        json!({ "group_id": group_id, "announcement": true }),
    );
    Ok(json!({ "group_id": group_id, "text": text, "updated": true }))
}
