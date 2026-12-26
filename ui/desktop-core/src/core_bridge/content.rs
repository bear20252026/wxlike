use super::*;

/// HTTP 501 Not Implemented（服务端未接入该能力时的状态码）。
const HTTP_STATUS_NOT_IMPLEMENTED: u16 = 501;

// ---------------------------------------------------------------------------
// 内容域（D6 逐域退役）：moments/favorites/report/stickers 控制面经认证桥。
//
// 迁移到服务端动作面 POST /api/v1/{content,favorites}/actions/<action>（见各 act_*）。
// 服务端形状基本原样透传；仅对列表动作补旧键别名（favorite.list 的 items→favorites、
// sticker.pack.list 的 items→packs），以保持桥对外响应形状与既有 UI/桥 E2E 一致。
// G05 契约面里服务端尚未对齐的部分（articles 列表/publisher 订阅/article watching）
// 在消费侧显式阻塞，不伪造。report 走留存的 G14 /api/reports（content moment.report
// 服务端显式 NotImplemented），媒体签名读面走 #683 统一的 POST /api/v1/objects/{id}/access。
//
// 凭据口径与钱包/通话/视频域相同：动作面经 g05_action_call_body（require_session +
// call_platform），Bearer 不出 Rust。
// ---------------------------------------------------------------------------

pub(crate) fn content_id(req: &CoreRequest, field: &str) -> Result<String, BridgeError> {
    param_path_id(&req.params, field)
}

/// 朋友圈发布：{text, media_ids, visibility} → {moment_id}。
pub(crate) fn act_moment_publish<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let params = &req.params;
    let body = json!({
        "text": params.get("text").and_then(Value::as_str).unwrap_or(""),
        "media_ids": params.get("media_ids").cloned().unwrap_or(json!([])),
        "visibility": params.get("visibility").and_then(Value::as_str).unwrap_or("public"),
    });
    // 新动作面：POST /api/v1/content/actions/moment.publish（content_mount 会话鉴权）。
    g05_action_call_body(
        state,
        "content",
        "moment.publish",
        body,
        req.idempotency_key.as_deref(),
    )
}

/// 朋友圈 feed：since/limit 可选（POST body）→ {moments, items, next_cursor, has_more}。
pub(crate) fn act_moment_feed<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let params = &req.params;
    let mut body = json!({});
    if let Some(since) = params.get("since").and_then(Value::as_i64) {
        body["since"] = json!(since);
    }
    if let Some(limit) = params.get("limit").and_then(Value::as_i64) {
        body["limit"] = json!(limit);
    }
    // 新动作面：POST /api/v1/content/actions/moment.feed（读动作也统一 POST）。
    g05_action_call_body(state, "content", "moment.feed", body, None)
}

pub(crate) fn act_moment_detail<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "moment_id")?;
    g05_action_call_body(
        state,
        "content",
        "moment.detail",
        json!({ "moment_id": id }),
        None,
    )
}

pub(crate) fn act_moment_remove<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "moment_id")?;
    // 桥 action 仍叫 moment.remove；服务端规范动作是 moment.delete。
    g05_action_call_body(
        state,
        "content",
        "moment.delete",
        json!({ "moment_id": id }),
        req.idempotency_key.as_deref(),
    )
}

pub(crate) fn act_moment_like<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "moment_id")?;
    g05_action_call_body(
        state,
        "content",
        "moment.like",
        json!({ "moment_id": id }),
        req.idempotency_key.as_deref(),
    )
}

pub(crate) fn act_moment_unlike<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "moment_id")?;
    g05_action_call_body(
        state,
        "content",
        "moment.unlike",
        json!({ "moment_id": id }),
        req.idempotency_key.as_deref(),
    )
}

pub(crate) fn act_moment_comment<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "moment_id")?;
    let params = &req.params;
    let text = param_str(params, "text")?;
    let body = json!({
        "moment_id": id,
        "text": text,
        "reply_to_comment_id": params.get("reply_to_comment_id").cloned().unwrap_or(Value::Null),
    });
    g05_action_call_body(
        state,
        "content",
        "moment.comment",
        body,
        req.idempotency_key.as_deref(),
    )
}

pub(crate) fn act_moment_comment_remove<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "moment_id")?;
    let cid = content_id(req, "comment_id")?;
    // 桥 action 仍叫 moment.comment.remove；服务端规范动作是 moment.comment.delete。
    g05_action_call_body(
        state,
        "content",
        "moment.comment.delete",
        json!({ "moment_id": id, "comment_id": cid }),
        req.idempotency_key.as_deref(),
    )
}

/// 举报：{target_kind, target_id, reason, detail} → {ticket_id, state}。
///
/// 留存旧 REST 出口 `/api/reports`（G14 工单域）：content 动作面的
/// `moment.report` 服务端显式 NotImplemented（文案指向 `/api/reports`），
/// 故这里不伪造 content action，继续走认证旧出口，待 G14 注册 target_kind=moment。
pub(crate) fn act_report<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let params = &req.params;
    let body = json!({
        "target_kind": params.get("target_kind").and_then(Value::as_str).unwrap_or("moment"),
        "target_id": param_str(params, "target_id")?,
        "reason": param_str(params, "reason")?,
        "detail": params.get("detail").and_then(Value::as_str).unwrap_or(""),
    });
    authed_json(
        state,
        "POST",
        "/api/reports",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 收藏列表：动作面回 `{items}`；桥补 `favorites` 旧键别名（UI 与桥 E2E 按 favorites 读）。
pub(crate) fn act_favorite_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let value = g05_action_call_body(state, "favorites", "favorite.list", json!({}), None)?;
    Ok(alias_list_key(value, "favorites"))
}

pub(crate) fn act_favorite_one<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "id")?;
    // 桥 action 仍叫 favorite.one；服务端规范动作是 favorite.get。
    g05_action_call_body(
        state,
        "favorites",
        "favorite.get",
        json!({ "id": id }),
        None,
    )
}

pub(crate) fn act_favorite_remove<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "id")?;
    // 桥 action 仍叫 favorite.remove；服务端规范动作是 favorite.delete。
    g05_action_call_body(
        state,
        "favorites",
        "favorite.delete",
        json!({ "id": id }),
        req.idempotency_key.as_deref(),
    )
}

/// 收藏新增（旧桥 action `favorite.add`，`body` 为收藏快照对象）。
///
/// 新收藏动作面按来源分三类；这里只做**入口选择/参数适配**，不复制服务端权威校验：
/// * 带 source_conv/source_msg_id 的消息快照 → `favorite.message.add`（服务端权威回查）；
/// * 带 kind/id 的对象引用 → `favorite.object.add`（引用已存在对象，权威端口 fail-closed）；
/// * 其余独立笔记（title/content）→ `note.create`（favorites 面下的真实笔记动作）。
pub(crate) fn act_favorite_add<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let body = req
        .params
        .get("body")
        .filter(|v| v.is_object())
        .ok_or_else(|| missing_param("body"))?;
    let (action, mapped) = favorite_add_action(body)?;
    g05_action_call_body(
        state,
        "favorites",
        action,
        mapped,
        req.idempotency_key.as_deref(),
    )
}

/// 按旧 `favorite.add` 快照形状选择服务端 favorites 动作并映射入参（薄适配）。
///
/// fail-closed：未知/残缺/歧义形态一律返回 [`BridgeError::Validation`]（400），
/// 绝不静默落到 `note.create` 持久化空笔记：
/// * 消息快照：`source_conv`/`source_msg_id` 必须成对（服务端权威回查）；
/// * 对象引用：`kind`/`id` 必须成对；仅 `kind` 无 `id` 且无笔记正文视为残缺；
/// * 独立笔记：title/body 至少一个非空（兼容 `kind:"note"` 的笔记形态）。
fn favorite_add_action(body: &Value) -> Result<(&'static str, Value), BridgeError> {
    let non_empty_str = |key: &str| {
        body.get(key)
            .and_then(Value::as_str)
            .map_or(false, |s| !s.trim().is_empty())
    };
    let has_conv = non_empty_str("source_conv");
    let has_msg = non_empty_str("source_msg_id");
    let has_kind = non_empty_str("kind");
    let has_id = non_empty_str("id");

    // 1) 消息快照：两个来源字段必须成对，缺一即半残（服务端 MessageFavoriteInput 均必填）。
    if has_conv || has_msg {
        if !(has_conv && has_msg) {
            return Err(BridgeError::Validation(
                "消息收藏必须同时提供 source_conv 与 source_msg_id".to_string(),
            ));
        }
        // 字段原样透传（MessageFavoriteInput 其余字段 #[serde(default)]）。
        return Ok(("favorite.message.add", body.clone()));
    }

    // 2) 独立笔记字段映射：title/snapshot_label → title；content/text → body。
    let title = body
        .get("title")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| body.get("snapshot_label").and_then(Value::as_str))
        .unwrap_or("");
    let note_body = body
        .get("content")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| body.get("text").and_then(Value::as_str))
        .unwrap_or("");
    let has_note_content = !title.is_empty() || !note_body.is_empty();

    // 3) 对象引用：kind/id 必须成对；残缺且没有笔记正文时 fail-closed，不猜成笔记。
    if has_id || has_kind {
        if has_id && has_kind {
            return Ok(("favorite.object.add", body.clone()));
        }
        if !has_note_content {
            return Err(BridgeError::Validation(
                "对象收藏必须同时提供 kind 与 id；或提供 title/content 作为笔记".to_string(),
            ));
        }
        // 带正文的 `kind:"note"` 形态落到下面的 note.create（兼容 favorites-api）。
    }

    // 4) 独立笔记：title/body 全空则拒绝，避免持久化空笔记。
    if !has_note_content {
        return Err(BridgeError::Validation(
            "收藏笔记缺少 title/content，拒绝创建空笔记".to_string(),
        ));
    }
    Ok(("note.create", json!({ "title": title, "body": note_body })))
}

#[cfg(test)]
mod favorite_add_action_tests {
    use super::*;

    fn action_of(body: Value) -> Result<&'static str, BridgeError> {
        favorite_add_action(&body).map(|(action, _)| action)
    }

    #[test]
    fn valid_message_object_and_note_shapes_route_to_real_actions() {
        // 消息快照（bridge_content_auth / win_shell_e2e / ui_commands E2E 形态）。
        assert_eq!(
            action_of(json!({
                "source_conv": "c1",
                "source_msg_id": "m1",
                "kind": "text",
                "text": "hi"
            }))
            .unwrap(),
            "favorite.message.add"
        );
        // 对象引用。
        assert_eq!(
            action_of(json!({ "kind": "article", "id": "a1" })).unwrap(),
            "favorite.object.add"
        );
        // favorites-api.ts addFavoriteNote 的真实形态（kind:"note" + title/content）。
        assert_eq!(
            action_of(json!({
                "title": "标题",
                "snapshot_label": "标题",
                "content": "正文",
                "kind": "note"
            }))
            .unwrap(),
            "note.create"
        );
        // 仅 content 也可成笔记。
        assert_eq!(
            action_of(json!({ "content": "正文" })).unwrap(),
            "note.create"
        );
    }

    #[test]
    fn malformed_or_unknown_shapes_fail_closed_with_validation() {
        // 含 kind 但 id 为空、且无笔记正文 → 400，不静默落 note.create。
        assert!(matches!(
            action_of(json!({ "kind": "article" })),
            Err(BridgeError::Validation(_))
        ));
        // 有 id 无 kind → 400。
        assert!(matches!(
            action_of(json!({ "id": "a1" })),
            Err(BridgeError::Validation(_))
        ));
        // 消息分支半残（只有 source_conv）→ 400。
        assert!(matches!(
            action_of(json!({ "source_conv": "c1" })),
            Err(BridgeError::Validation(_))
        ));
        // 未知形态 / 空对象 / 空笔记 → 400，不伪造空笔记。
        assert!(matches!(
            action_of(json!({ "foo": "bar" })),
            Err(BridgeError::Validation(_))
        ));
        assert!(matches!(
            action_of(json!({})),
            Err(BridgeError::Validation(_))
        ));
        assert!(matches!(
            action_of(json!({ "title": "", "content": "" })),
            Err(BridgeError::Validation(_))
        ));
    }
}

/// 收藏备注编辑：favorite.update 动作（POST body 带 id/snapshot_label）→ Favorite。
pub(crate) fn act_favorite_update<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "id")?;
    let label = param_str(&req.params, "snapshot_label")?;
    // 服务端 favorite.update 要求 body 同时带 id 与 snapshot_label。
    g05_action_call_body(
        state,
        "favorites",
        "favorite.update",
        json!({ "id": id, "snapshot_label": label }),
        req.idempotency_key.as_deref(),
    )
}

/// 表情包列表：动作面回 `{items}`；桥补 `packs` 旧键别名。
pub(crate) fn act_sticker_packs<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let value = g05_action_call_body(state, "favorites", "sticker.pack.list", json!({}), None)?;
    Ok(alias_list_key(value, "packs"))
}

/// 媒体签名 URL（朋友圈图片 `<img src>` 依赖）：→ {url, expires_at}。
///
/// #683：旧 `GET /api/media/{id}/url` 已删除，统一走 v1 能力面
/// `POST /api/v1/objects/{id}/access`（属主/公开引用/会话成员由 media 域判定），
/// 响应含 `{object_id, url, expires_at, epoch}`，桥原样透传 `url`/`expires_at`。
pub(crate) fn act_media_signed_url<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "media_id")?;
    authed_json(
        state,
        "POST",
        &format!("/api/v1/objects/{id}/access"),
        None,
        None,
    )
}

// ===== 合并自 domains/content.inc（B1 双套域碎片收口，符号不重叠）=====

// ---------------------------------------------------------------------------
// G05 内容域桥碎片（moment.*/official.*/favorite.*/channel.*/search.*/status.*
// + note.*/sticker.*/notification.*）—— 由 G05 代理独占新建，R1 串行注册。
//
// 本文件是 **include 碎片**，当前不被 core_bridge.rs include（注册协议见
// desktop-bridge-contract.md「七、全量交付的文件所有权与注册协议」）。
// R1 注册时需要以下步骤（本代理无权改 dispatch.inc / support_state.inc /
// core_bridge.rs / support_http.inc）：
//
// 1. core_bridge.rs 在 dispatch.inc 之后加：
//      include!("core_bridge/domains/content.inc");
// 2. dispatch.inc::route_for 增加/替换前缀臂（head 为前缀，family 任意）：
//      ("moment",       _) => g05_content_router::<R>,
//      ("official",     _) => g05_content_router::<R>,
//      ("channel",      _) => g05_content_router::<R>,
//      ("status",       _) => g05_content_router::<R>,
//      ("notification", _) => g05_content_router::<R>,
//      ("favorite",     _) => g05_favorites_router::<R>,
//      ("note",         _) => g05_favorites_router::<R>,
//      ("sticker",      _) => g05_favorites_router::<R>,
//      ("search",       _) => g05_search_router::<R>,
//    说明：moment/favorite/sticker/search 旧臂分别指向根 content.inc / search.inc
//    的 content_router/search_router；本碎片的 g05_*_router 覆盖 G05 契约全部动作
//    （含旧 moment.*/favorite.*/sticker.*/search.query 兼容 id），R1 可直接切换。
//    若选择保留旧路由，则仅把 official/channel/status/notification/note 五个新前缀
//    接到本碎片；moment/favorite/sticker/search 的**新增动作**需在旧 router 内补臂
//    （旧文件非本代理所有权，由 R1 决定）。
// 3. support_state.inc::IMPLEMENTED_ACTIONS 追加本文件末尾
//    G05_CONTENT_ACTIONS / G05_FAVORITES_ACTIONS / G05_SEARCH_ACTIONS 清单。
// 4. 服务端挂载（父代理另行注册，本代理禁止改 server/src/*_mount.rs 与 lib.rs）：
//      server/src/content_mount.rs    → wxlike_content::http::dispatch
//      server/src/favorites_mount.rs  → wxlike_content::favorites::http::dispatch
//      server/src/search_mount.rs     → wxlike_search 统一检索/热搜源
//    并把 crates/features/content 加入根 Cargo.toml members
//    （#682 PR2.2 起 favorites 已并入 wxlike-content::favorites，不再是独立 crate）。
//
// 数据通路（与服务端动作面 对齐）：
//   前端 core_dispatch("<family>.<action>", params)
//     → 本碎片 POST /api/v1/<surface>/actions/<full_action>（body = params 原样）
//     → 服务端动作面（会话鉴权 + 受众闸门）→ 对应 crate http::dispatch。
//
// 诚实口径（不伪造成功）：
// * 全部走认证出口 require_session/call_platform，Bearer 不出 Rust；
// * 服务端 501 或 body.error=="not_implemented" 统一翻译成
//   BridgeError::NotImpl（如 channel.play 播放器缺失、official.push 无推送通道、
//   search.trends 无真实热度源、moment.report 走 G14 工单）；
// * 其余状态码走 status_error 统一分类（401/403/404/409/429/5xx）；
// * 读动作也统一 POST 动作面（与 commerce 一致），幂等键同时放信封头与 body。
//
// 与既有根 content.inc / search.inc / video.inc 的关系：本碎片**不重复定义**
// content_router/search_router/act_* 等旧符号，全部 g05_ 前缀，避免 include 后重名。
// ---------------------------------------------------------------------------

/// 组装动作面请求体：params 原样；幂等键补进 body（与 commerce 一致）。
pub(crate) fn g05_params(req: &CoreRequest) -> Value {
    action_surface_params(req)
}

/// 通用动作面调用 + G05 专属 NOT_IMPLEMENTED 翻译（body 由 `req.params` 原样组装）。
pub(crate) fn g05_action_call(
    state: &AppState,
    surface: &str,
    full_action: &str,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    g05_action_call_body(
        state,
        surface,
        full_action,
        g05_params(req),
        req.idempotency_key.as_deref(),
    )
}

/// 动作面 POST（自定义 body）：与 [`g05_action_call`] 同一条出口与错误翻译，
/// 供旧桥 action 适配层把历史参数形状映射成服务端 action 入参（仅传输适配，
/// 不复制服务端业务规则）。
pub(crate) fn g05_action_call_body(
    state: &AppState,
    surface: &str,
    full_action: &str,
    body: Value,
    idem: Option<&str>,
) -> Result<Value, BridgeError> {
    require_session(state)?;
    let path = format!("/api/v1/{surface}/actions/{full_action}");
    let (status, value) = call_platform(state, "POST", &path, Some(&body), idem)?;
    if status.is_success() {
        return Ok(value);
    }
    let label = value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if status.as_u16() == HTTP_STATUS_NOT_IMPLEMENTED || label == "not_implemented" {
        let message = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("该 G05 能力尚未接入（服务端返回 not_implemented）");
        return Err(BridgeError::NotImpl(message.to_string()));
    }
    Err(status_error(status, value, &path))
}

/// 新动作面列表统一回 `{items}`；桥对外保留旧键别名（如 favorites/packs），
/// 既有 UI 与桥 E2E 测试按旧键读取。这里只做响应键映射，不改服务端形状。
fn alias_list_key(value: Value, legacy_key: &str) -> Value {
    let Some(items) = value.get("items").and_then(Value::as_array).cloned() else {
        return value;
    };
    let mut out = value;
    if let Some(obj) = out.as_object_mut() {
        if !obj.contains_key(legacy_key) {
            obj.insert(legacy_key.to_string(), Value::Array(items));
        }
    }
    out
}

/// 校验 action 前缀属于允许集合，返回完整 action id。
pub(crate) fn g05_ensure_prefix<'a>(
    action: &'a str,
    prefixes: &[&str],
) -> Result<&'a str, BridgeError> {
    let head = action.split('.').next().unwrap_or("");
    if prefixes.contains(&head) {
        Ok(action)
    } else {
        Err(BridgeError::Validation(format!(
            "未知 G05 动作前缀: {action}"
        )))
    }
}

/// 内容域路由：moment.* / official.* / channel.* / status.* / notification.*
pub(crate) fn g05_content_router<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let action = g05_ensure_prefix(
        &req.action_id,
        &["moment", "official", "channel", "status", "notification"],
    )?;
    g05_action_call(state, "content", action, req)
}

/// 收藏域路由：favorite.* / note.* / sticker.*
pub(crate) fn g05_favorites_router<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let action = g05_ensure_prefix(&req.action_id, &["favorite", "note", "sticker"])?;
    g05_action_call(state, "favorites", action, req)
}

/// 统一搜索路由：search.*（query/content/trends）。
pub(crate) fn g05_search_router<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let action = g05_ensure_prefix(&req.action_id, &["search"])?;
    g05_action_call(state, "search", action, req)
}

// ---------------------------------------------------------------------------
// R1 注册到 support_state.inc::IMPLEMENTED_ACTIONS 的完整清单（仅登记参考；
// support_state.inc 由 R1 独占修改，本文件不直接改它）。
// ---------------------------------------------------------------------------

#[allow(dead_code)]
pub const G05_CONTENT_ACTIONS: &[&str] = &[
    // G05-01 朋友圈 / 相册 / 可见性
    "moment.publish",
    "moment.draft.save",
    "moment.draft.list",
    "moment.draft.delete",
    "moment.feed",
    "moment.detail",
    "moment.delete",
    "moment.like",
    "moment.unlike",
    "moment.comment",
    "moment.comment.delete",
    "moment.album",
    "moment.report",
    // G05-02 公众号 / 文章
    "official.publisher.create",
    "official.publisher.list",
    "official.publisher.get",
    "official.publisher.follow",
    "official.publisher.unfollow",
    "official.publisher.articles",
    "official.publisher.unread",
    "official.article.create",
    "official.article.update",
    "official.article.get",
    "official.article.read",
    "official.article.react",
    "official.article.delete",
    // G05-04 视频号
    "channel.publish",
    "channel.feed",
    "channel.detail",
    "channel.play",
    "channel.like",
    "channel.unlike",
    "channel.comment",
    "channel.follow",
    "channel.unfollow",
    "channel.delete",
    "channel.comments",
    "channel.comment.delete",
    "channel.report",
    "channel.review",
    // G05-06 我的状态 / 好友状态 / 背景
    "status.set",
    "status.list",
    "status.detail",
    "status.clear",
    "status.background.save",
    "status.background.get",
    "status.react",
    "status.sweep",
    // G05-05 通知收件箱
    "notification.list",
    "notification.read",
];

#[allow(dead_code)]
pub const G05_FAVORITES_ACTIONS: &[&str] = &[
    // G05-03 收藏
    "favorite.message.add",
    "favorite.object.add",
    "favorite.list",
    "favorite.get",
    "favorite.update",
    "favorite.delete",
    "favorite.search",
    "favorite.reorder",
    // 笔记
    "note.create",
    "note.list",
    "note.get",
    "note.update",
    "note.autosave",
    "note.versions",
    "note.delete",
    // 表情包
    "sticker.pack.create",
    "sticker.pack.list",
    "sticker.pack.get",
    "sticker.pack.delete",
    "sticker.install",
    "sticker.uninstall",
    "sticker.list",
    "sticker.order",
    "sticker.delete",
    "sticker.send",
];

#[allow(dead_code)]
pub const G05_SEARCH_ACTIONS: &[&str] = &[
    // G05-05 统一授权搜索 / 热搜
    "search.query",
    "search.content",
    "search.trends",
];
