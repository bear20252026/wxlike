use super::*;

/// HTTP 501 Not Implemented（服务端未接入该能力时的状态码）。
const HTTP_STATUS_NOT_IMPLEMENTED: u16 = 501;

// ---------------------------------------------------------------------------
// 内容域（D6 逐域退役）：moments/favorites/report/stickers 控制面经认证桥。
//
// 服务端形状原样透传（信封/扁平 detail/只回 id 的写操作），投影回 api.ts 形状
// 由消费侧路由层负责（同钱包口径）。G05 契约面里服务端尚未对齐的部分
// （articles 列表/publisher 订阅/article watching）在消费侧显式阻塞，不伪造。
//
// 凭据口径与钱包/通话/视频域相同：authed_json 是唯一认证出口，Bearer 不出 Rust。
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
    authed_json(
        state,
        "POST",
        "/api/moments",
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 朋友圈 feed：since/limit 可选 → {moments, next_cursor, has_more}。
pub(crate) fn act_moment_feed<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let params = &req.params;
    let mut path = String::from("/api/moments/feed");
    let mut sep = '?';
    if let Some(since) = params.get("since").and_then(Value::as_i64) {
        path.push_str(&format!("{sep}since={since}"));
        sep = '&';
    }
    if let Some(limit) = params.get("limit").and_then(Value::as_i64) {
        path.push_str(&format!("{sep}limit={limit}"));
    }
    authed_json(state, "GET", &path, None, None)
}

pub(crate) fn act_moment_detail<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "moment_id")?;
    authed_json(state, "GET", &format!("/api/moments/{id}"), None, None)
}

pub(crate) fn act_moment_remove<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "moment_id")?;
    authed_json(
        state,
        "DELETE",
        &format!("/api/moments/{id}"),
        None,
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
    authed_json(
        state,
        "POST",
        &format!("/api/moments/{id}/likes"),
        None,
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
    authed_json(
        state,
        "DELETE",
        &format!("/api/moments/{id}/likes"),
        None,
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
        "text": text,
        "reply_to_comment_id": params.get("reply_to_comment_id").cloned().unwrap_or(Value::Null),
    });
    authed_json(
        state,
        "POST",
        &format!("/api/moments/{id}/comments"),
        Some(&body),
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
    authed_json(
        state,
        "DELETE",
        &format!("/api/moments/{id}/comments/{cid}"),
        None,
        req.idempotency_key.as_deref(),
    )
}

/// 举报：{target_kind, target_id, reason, detail} → {ticket_id, state}。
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

/// 收藏列表：→ {favorites, next_cursor, has_more}。
pub(crate) fn act_favorite_list<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    authed_json(state, "GET", "/api/favorites", None, None)
}

pub(crate) fn act_favorite_one<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "id")?;
    authed_json(state, "GET", &format!("/api/favorites/{id}"), None, None)
}

pub(crate) fn act_favorite_remove<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "id")?;
    authed_json(
        state,
        "DELETE",
        &format!("/api/favorites/{id}"),
        None,
        req.idempotency_key.as_deref(),
    )
}

/// 收藏（服务端快照）：body 原样透传 → Favorite。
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
    authed_json(
        state,
        "POST",
        "/api/favorites",
        Some(body),
        req.idempotency_key.as_deref(),
    )
}

/// 收藏备注编辑：服务端 inline PUT（snapshot_label）→ Favorite。
pub(crate) fn act_favorite_update<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "id")?;
    let label = param_str(&req.params, "snapshot_label")?;
    let body = json!({ "snapshot_label": label });
    authed_json(
        state,
        "PUT",
        &format!("/api/favorites/{id}"),
        Some(&body),
        req.idempotency_key.as_deref(),
    )
}

/// 表情包列表：→ {packs}。
pub(crate) fn act_sticker_packs<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    _req: &CoreRequest,
) -> Result<Value, BridgeError> {
    authed_json(state, "GET", "/api/stickers/packs", None, None)
}

/// 媒体签名 URL（朋友圈图片 `<img src>` 依赖）：→ {url, expires_at}。
/// 只迁这一条媒体**读**面（认证签链接）；files 域的上传/下载二进制仍无提供者。
pub(crate) fn act_media_signed_url<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let id = content_id(req, "media_id")?;
    authed_json(state, "GET", &format!("/api/media/{id}/url"), None, None)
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
//      server/src/favorites_mount.rs  → wxlike_favorites::http::dispatch
//      server/src/search_mount.rs     → wxlike_search 统一检索/热搜源
//    并把 crates/features/content、crates/favorites 加入根 Cargo.toml members
//    （当前两 crate 为独立 manifest 以便独立 cargo check，入册时转回 workspace 继承）。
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

/// 通用动作面调用 + G05 专属 NOT_IMPLEMENTED 翻译。
pub(crate) fn g05_action_call(
    state: &AppState,
    surface: &str,
    full_action: &str,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    require_session(state)?;
    let path = format!("/api/v1/{surface}/actions/{full_action}");
    let body = g05_params(req);
    let (status, value) = call_platform(
        state,
        "POST",
        &path,
        Some(&body),
        req.idempotency_key.as_deref(),
    )?;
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
