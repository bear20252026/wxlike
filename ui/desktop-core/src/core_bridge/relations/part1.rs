use super::super::*;

/// 我在本群的备注：`PUT /api/groups/{id}/remark-mine` `{remark}`（groups.rs remark_mine）。
/// 允许空串（清空备注），故用 opt_str 而非 param_str。
pub(crate) fn act_relations_group_remark_set<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let group_id = param_path_id(&req.params, "group_id")?;
    let remark = opt_str(&req.params, "remark")?;
    authed_json(
        state,
        "PUT",
        &format!("/api/groups/{group_id}/remark-mine"),
        Some(&json!({ "remark": remark })),
        None,
    )?;
    Ok(json!({ "group_id": group_id, "remark": remark }))
}

/// 群二维码：服务端没有二维码/二维码载荷接口（只有管理员可用的邀请 token 接口
/// `POST /api/groups/{id}/invites`，返回 token/过期时间，不含图片），如实 NOT_IMPLEMENTED。
pub(crate) fn act_relations_group_qr_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, state, core, req);
    Err(group_qr_not_implemented())
}

pub(crate) fn group_qr_not_implemented() -> BridgeError {
    BridgeError::NotImpl(
        "群二维码暂不可用：服务端没有群二维码/二维码载荷接口（仅有管理员可用的 POST /api/groups/{group_id}/invites 邀请 token 接口，且不返回二维码图片）；需要服务端补二维码内容接口，或由前端基于邀请 token 生成二维码后再接入".into(),
    )
}

/// 群设置聚合读：群信息（GET /api/groups/{id}）+ 公告（404 容忍）+ 全员禁言（GET mute-all）。
/// 入群审批服务端只有 PUT 没有 GET，`join_approval` 如实给 null，不臆造当前值。
pub(crate) fn act_relations_group_settings_get<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    let group_id = param_path_id(&req.params, "group_id")?;
    let info = authed_json(state, "GET", &format!("/api/groups/{group_id}"), None, None)?;
    let announcement = match call_platform(
        state,
        "GET",
        &format!("/api/groups/{group_id}/announcement"),
        None,
        None,
    ) {
        Ok((status, v)) if status.as_u16() == 200 => {
            Some(group_announcement_payload(&group_id, Some(&v)))
        }
        Ok((status, _)) if status.as_u16() == 404 => None,
        // 其余状态（401/403/429/5xx/意外 2xx/3xx）走统一状态码分类，不臆造空公告。
        Ok((status, v)) => {
            return Err(status_error(
                status,
                v,
                &format!("/api/groups/{group_id}/announcement"),
            ))
        }
        Err(e) => return Err(e),
    };
    let all_muted = match call_platform(
        state,
        "GET",
        &format!("/api/groups/{group_id}/mute-all"),
        None,
        None,
    ) {
        Ok((status, v)) if status.as_u16() == 200 => {
            Some(v["all_muted"].as_bool().unwrap_or(false))
        }
        Ok((status, _)) if status.as_u16() == 404 => None,
        Ok((status, v)) => {
            return Err(status_error(
                status,
                v,
                &format!("/api/groups/{group_id}/mute-all"),
            ))
        }
        Err(e) => return Err(e),
    };
    Ok(group_settings_get_payload(
        &group_id,
        &info,
        announcement,
        all_muted,
    ))
}

pub(crate) fn group_settings_get_payload(
    group_id: &str,
    info: &Value,
    announcement: Option<Value>,
    all_muted: Option<bool>,
) -> Value {
    json!({
        "group_id": group_id,
        "name": info["name"].as_str().unwrap_or_default(),
        "owner_uid": info["owner_uid"].as_str().unwrap_or_default(),
        "my_role": info["my_role"].as_str().unwrap_or("member"),
        "visibility": info["visibility"].as_str().unwrap_or(""),
        "dissolved": info["dissolved"].as_bool().unwrap_or(false),
        "announcement": announcement,
        "all_muted": all_muted,
        // 服务端无 GET approval 读接口（只有 PUT），null + readable=false 明示不可读。
        "join_approval": Value::Null,
        "join_approval_readable": false,
        "writable": {
            "announcement": true,
            "join_approval": true,
            "all_muted": true,
            "visibility": true,
            "remark": true,
            "name": false,
        },
    })
}

pub(crate) fn remark_of(state: &AppState, user_id: &str) -> Option<String> {
    state
        .friends()
        .ok()?
        .as_array()?
        .iter()
        .find(|f| f["friend_id"] == json!(user_id))
        .and_then(|f| f["remark"].as_str().map(str::to_string))
        .filter(|r| !r.is_empty())
}

pub(crate) fn base_contact(state: &AppState, user_id: &str) -> Result<Value, BridgeError> {
    let friends = state.friends()?;
    let row = friends
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .find(|f| f["friend_id"] == json!(user_id));
    let meta = with_local(state, |s| {
        Ok(s.kv_get(&format!("contact_meta:{user_id}"))
            .and_then(|v| serde_json::from_str::<Value>(&v).ok())
            .unwrap_or(json!({})))
    })
    .unwrap_or(json!({}));
    let name = row
        .as_ref()
        .and_then(|r| {
            r["remark"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| user_id.to_string());
    Ok(json!({
        "user_id": user_id,
        "name": name,
        "tags": if meta["tags"].is_array() { meta["tags"].clone() } else { json!([]) },
        "star": meta["star"].as_bool().unwrap_or(false),
        "online": false,
        "blocked": false,
    }))
}

pub(crate) fn relations_list(state: &AppState, params: &Value) -> Result<Value, BridgeError> {
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    let star_only = params.get("star").and_then(Value::as_bool).unwrap_or(false);
    let tag_filter = params
        .get("tag")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let friends = state.friends()?;
    let mut items = Vec::new();
    let mut all_tags = Vec::new();
    for f in friends.as_array().cloned().unwrap_or_default() {
        let user_id = f["friend_id"].as_str().unwrap_or_default().to_string();
        if user_id.is_empty() {
            continue;
        }
        let contact = base_contact(state, &user_id)?;
        for t in contact["tags"].as_array().cloned().unwrap_or_default() {
            if let Some(s) = t.as_str() {
                all_tags.push(s.to_string());
            }
        }
        items.push(contact);
    }
    if !query.is_empty() {
        items.retain(|c| {
            c["name"]
                .as_str()
                .unwrap_or_default()
                .to_lowercase()
                .contains(&query)
                || c["user_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&query)
        });
    }
    if !tag_filter.is_empty() {
        items.retain(|c| {
            c["tags"]
                .as_array()
                .map(|a| a.iter().any(|t| t.as_str() == Some(tag_filter)))
                .unwrap_or(false)
        });
    }
    if star_only {
        items.retain(|c| c["star"].as_bool().unwrap_or(false));
    }
    all_tags.sort();
    all_tags.dedup();
    Ok(json!({ "items": items, "tags": all_tags }))
}
