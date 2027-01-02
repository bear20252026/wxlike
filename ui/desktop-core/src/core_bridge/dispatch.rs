use super::*;

// 生成的 action 常量/映射（scripts/gen-contract.py 从 contracts/actions/registry.yaml 生成）。
// 仅 include 常量；本文件既有 match 臂语义不变（臂字面量后续可逐步替换为 ACTION_* 常量）。
include!("action_ids.rs");

pub fn dispatch<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: CoreRequest,
) -> CoreReply {
    CoreReply::from_result(dispatch_inner(app, state, core, &req), &req.request_id)
}

/// 全部已登记 action 的总路由：按**域前缀**选子路由，这里不列举 action。
///
/// action 名单的唯一来源是各 `*_router` 的 match 臂。在总入口再抄一份正是 #296
/// 的漂移来源（`relations.group.kick` 同时挂在两处，能力目录里却没有它），
/// 所以 `tests/catalog_drift.rs` 把"总入口列举 action"直接判红。
pub(crate) fn dispatch_inner<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    if core.is_locked() {
        match lock_policy(&req.action_id) {
            // 锁定时仍放行：基础操作（窗口/托盘/通知权限/自启/快捷键/服务器状态）。
            LockPolicy::Allow => {}
            // 显式拒绝：必须回 FORBIDDEN + 明确原因，不许静默 UNAUTHENTICATED。
            LockPolicy::Deny(reason) => {
                return Err(BridgeError::Forbidden(reason.to_string()));
            }
            // 其余业务 action：维持原行为，锁定 → UNAUTHENTICATED。
            LockPolicy::Locked => {
                return Err(BridgeError::Unauth("应用已锁定，请先解锁".into()));
            }
        }
    }
    let Some(route) = route_for::<R>(&req.action_id) else {
        return Err(unrouted(req));
    };
    route(app, state, core, req)
}

/// 应用锁定时的三态策略（总入口统一执行，避免每个子路由各写一遍再漏一条）。
pub(crate) enum LockPolicy {
    /// 锁定时仍可用：解锁/会话恢复/应用信息，以及不含敏感数据的基础操作。
    Allow,
    /// 锁定时拒绝，但回 `FORBIDDEN` + 明确原因（不静默 `UNAUTHENTICATED`）。
    Deny(&'static str),
    /// 其余：维持原行为，锁定 → `UNAUTHENTICATED`（消息/媒体/钱包/联系人等受保护）。
    Locked,
}

/// 锁策略单一来源：仓库级 `contracts/lock-policy.json`。
///
/// 第六轮起改为**编译期 codegen**：`build.rs` 读 JSON、校验形状（非法直接 panic 让
/// 编译失败），生成 `$OUT_DIR/lock_policy_generated.rs`（四个 `pub const`）。这里只
/// `include!` 生成物，不再有 include_str!/serde/OnceLock 运行时解析，也没有"解析失败
/// 全 Locked"的运行时兜底——形状错误在编译期就挂。
pub(crate) mod lock_policy_generated {
    include!(concat!(env!("OUT_DIR"), "/lock_policy_generated.rs"));
}
use lock_policy_generated::{LOCK_ALLOW, LOCK_DENY, LOCK_DENY_PREFIXES, LOCK_POLICY_VERSION};

/// 锁定态三态策略（总入口统一执行，避免每个子路由各写一遍再漏一条）。
///
/// 判定顺序固定：allow → deny → deny_prefixes → 其余 Locked；reason 直接取生成常量。
/// - Allow：锁定时仍可用（解锁/会话恢复/应用信息/基础操作）；
/// - Deny(reason)：锁定时显式拒绝并带用户可见原因（FORBIDDEN，复用 BridgeError::Forbidden）；
/// - Locked：其余业务 action 锁定 → UNAUTHENTICATED。
pub(crate) fn lock_policy(action_id: &str) -> LockPolicy {
    use LockPolicy::{Allow, Deny, Locked};
    if LOCK_ALLOW.contains(&action_id) {
        return Allow;
    }
    for (action, reason) in LOCK_DENY {
        if *action == action_id {
            return Deny(*reason);
        }
    }
    for (prefix, reason) in LOCK_DENY_PREFIXES {
        if action_id.starts_with(*prefix) {
            return Deny(*reason);
        }
    }
    Locked
}

/// 域前缀表：action 的第一段（identity 取到第二段）→ 子路由。
///
/// 表里只有前缀，没有完整 action_id。`tests/catalog_drift.rs` 按这份表逐条验证
/// "子路由的每条臂都能从这里走到、且走到的是它自己"，所以挂错域/漏一个域都会红。
pub(crate) fn route_for<R: tauri::Runtime>(action_id: &str) -> Option<Route<R>> {
    let mut segments = action_id.split('.');
    let head = segments.next().unwrap_or_default();
    let family = segments.next().unwrap_or_default();
    Some(match (head, family) {
        ("identity", "qr_login") => qr_router::<R>,
        ("identity", _) => session_router::<R>,
        ("security", _) => session_router::<R>,
        ("sync", _) => session_router::<R>,
        ("messaging", _) => messaging_router::<R>,
        ("media", _) => media_router::<R>,
        ("relations", _) => relations_router::<R>,
        // #684 3B-1c：旧 wallet.* 子路由已删除，资金动作统一走下方 commerce_router。
        ("call", _) => call_router::<R>,
        ("rtc", _) => g09_calls_router::<R>,
        ("video", _) => video_router::<R>,
        ("live", _) => video_router::<R>,
        ("moment", _) => content_router::<R>,
        ("favorite", _) => content_router::<R>,
        ("report", _) => content_router::<R>,
        ("sticker", _) => content_router::<R>,
        ("file", _) => files_router::<R>,
        ("discover", _) => discover_router::<R>,
        ("mini", _) => mini_router::<R>,
        // 第九轮：G05 统一搜索的新 family（content/trends）直连碎片；search.query 仍走旧 search_router。
        ("search", "content") => g05_search_router::<R>,
        ("search", "trends") => g05_search_router::<R>,
        ("search", _) => search_router::<R>,
        ("preferences", _) => settings_router::<R>,
        ("secrets", _) => settings_router::<R>,
        ("storage", _) => settings_router::<R>,
        ("backup", _) => settings_router::<R>,
        ("app", _) => info_router::<R>,
        ("platform", _) => platform_router::<R>,
        // ---- 第八轮集成：G09/G06/G07/G02 新域前缀（碎片自带 router，纯 JSON 转发）----
        ("commerce", _) => commerce_router::<R>,
        ("qr" | "ocr" | "translate" | "location" | "services" | "card", _) => {
            g07_discover_domain_router::<R>
        }
        ("device", _) => g02_identity_router::<R>,
        // ---- 第九轮集成：G05 内容/收藏、G03 秘密聊天新前缀（碎片自带 router）----
        ("official", _) => g05_content_router::<R>,
        ("channel", _) => g05_content_router::<R>,
        ("status", _) => g05_content_router::<R>,
        ("notification", _) => g05_content_router::<R>,
        ("note", _) => g05_favorites_router::<R>,
        // 第四轮：G03 secret 头直连 chat_router。
        ("secret", _) => chat_router::<R>,
        _ => return None,
    })
}

/// 两条"走不到处理器"的路共用同一句实话：总入口认不出这个域，
/// 或域里没有这条臂。错误文案只有一份，不会两边各写一套再各自漂移。
pub(crate) fn unrouted(req: &CoreRequest) -> BridgeError {
    BridgeError::NotImpl(format!(
        "core 桥未实现 {}（action 需先在 cmd catalog 登记）",
        req.action_id
    ))
}

pub(crate) fn session_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "identity.session.projection" => act_identity_session_projection(app, state, core, req),
        "identity.session.login" => act_identity_session_login(app, state, core, req),
        "identity.session.register" => act_identity_session_register(app, state, core, req),
        "identity.session.logout" => act_identity_session_logout(app, state, core, req),
        "identity.session.restore" => act_identity_session_restore(app, state, core, req),
        "security.lock" => act_security_lock(app, state, core, req),
        "security.unlock" => act_security_unlock(app, state, core, req),
        "sync.range.get" => act_sync_range_get(app, state, core, req),
        "sync.range.set" => act_sync_range_set(app, state, core, req),
        // 第八轮：identity/security 下未被旧臂接住的新 id 委托 G02 碎片；sync 等其余头仍诚实 unrouted。
        _ => delegate_g02_identity_or_unrouted(app, state, core, req),
    }
}

/// session_router 只服务 identity（非 qr_login）/security/sync 三个头。
/// identity/security 的新 action（G02 碎片）兜底交给 g02_identity_router；
/// 其余头（如 sync）保持旧的 unrouted 诚实报错，不把无关 action 误投给 G02。
pub(crate) fn delegate_g02_identity_or_unrouted<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let head = req.action_id.split('.').next().unwrap_or("");
    if head == "identity" || head == "security" {
        g02_identity_router(app, state, core, req)
    } else {
        Err(unrouted(req))
    }
}

pub(crate) fn qr_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "identity.qr_login.create" => act_identity_qr_login_create(app, state, core, req),
        "identity.qr_login.cancel" => act_identity_qr_login_cancel(app, state, core, req),
        "identity.qr_login.switch_account" => {
            act_identity_qr_login_switch_account(app, state, core, req)
        }
        // 第八轮：identity.qr_login.* 的新 id（scan/approve/reject/bind/poll/exchange/refresh）
        // 委托 G02 碎片；旧 create/cancel/switch_account 已在上方优先命中。
        _ => g02_identity_router(app, state, core, req),
    }
}

pub(crate) fn messaging_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "messaging.conversations.list" => act_messaging_conversations_list(app, state, core, req),
        "messaging.messages.page" => act_messaging_messages_page(app, state, core, req),
        "messaging.send" => act_messaging_send(app, state, core, req),
        "messaging.retry" => act_messaging_retry(app, state, core, req),
        "messaging.recall" => act_messaging_recall(app, state, core, req),
        "messaging.forward" => act_messaging_forward(app, state, core, req),
        "messaging.read" => act_messaging_read(app, state, core, req),
        "messaging.conversation.pin" => act_messaging_conversation_pin(app, state, core, req),
        "messaging.conversation.mute" => act_messaging_conversation_pin(app, state, core, req),
        "messaging.conversation.read_all" => {
            act_messaging_conversation_read_all(app, state, core, req)
        }
        "messaging.conversation.ensure" => act_messaging_conversation_ensure(app, state, core, req),
        "messaging.draft.get" => act_messaging_draft_get(app, state, core, req),
        "messaging.draft.save" => act_messaging_draft_save(app, state, core, req),
        "messaging.draft.clear" => act_messaging_draft_clear(app, state, core, req),
        // 第四轮：messaging.history.*/messaging.session.* 委托 G03 chat 碎片；conversation/draft 旧臂已命中。
        _ => delegate_chat_or_unrouted(app, state, core, req),
    }
}

/// messaging_router 只服务 messaging 头；history/session 两个 family 交给 G03 chat_router，
/// 其余 family（conversation/draft 等）保持旧的 unrouted 诚实报错。
pub(crate) fn delegate_chat_or_unrouted<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let family = req.action_id.split('.').nth(1).unwrap_or("");
    if family == "history" || family == "session" {
        chat_router(app, state, core, req)
    } else {
        Err(unrouted(req))
    }
}

pub(crate) fn media_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "media.upload.begin" => act_media_upload_begin(app, state, core, req),
        "media.upload.part" => act_media_upload_part(app, state, core, req),
        "media.upload.complete" => act_media_upload_complete(app, state, core, req),
        "media.upload.cancel" => act_media_upload_cancel(app, state, core, req),
        "media.blob.get" => act_media_blob_get(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

pub(crate) fn relations_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "relations.list" => act_relations_list(app, state, core, req),
        "relations.requests.incoming" => act_relations_requests_incoming(app, state, core, req),
        "relations.request.send" => act_relations_request_send(app, state, core, req),
        "relations.request.accept" => act_relations_request_accept(app, state, core, req),
        "relations.request.decline" => act_relations_request_accept(app, state, core, req),
        "relations.block" => act_relations_block(app, state, core, req),
        "relations.note.set" => act_relations_note_set(app, state, core, req),
        "relations.tag.set" => act_relations_tag_set(app, state, core, req),
        "relations.star.set" => act_relations_tag_set(app, state, core, req),
        "relations.profile" => act_relations_profile(app, state, core, req),
        "relations.common_groups" => act_relations_common_groups(app, state, core, req),
        "relations.group.members" => act_relations_group_members(app, state, core, req),
        "relations.group.kick" => act_relations_group_kick(app, state, core, req),
        "relations.group.settings.set" => act_relations_group_settings_set(app, state, core, req),
        "relations.group.settings.get" => act_relations_group_settings_get(app, state, core, req),
        "relations.group.member.add" => act_relations_group_member_add(app, state, core, req),
        "relations.group.member.remove" => act_relations_group_member_remove(app, state, core, req),
        "relations.group.announcement.get" => {
            act_relations_group_announcement_get(app, state, core, req)
        }
        "relations.group.announcement.set" => {
            act_relations_group_announcement_set(app, state, core, req)
        }
        "relations.group.remark.set" => act_relations_group_remark_set(app, state, core, req),
        "relations.group.qr.get" => act_relations_group_qr_get(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

/// 通话域（D6 逐域退役）：信令与房间控制都从这里过，UI 侧不再自己发 HTTP。
///
/// 每条臂都走 [`authed_json`]（见 `call.inc`）。控制类端点服务端回 204，
/// 桥读成 `{}` 如实上报成功；mute-all/signal 回各自的 JSON 形状，原样透传。
pub(crate) fn call_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "call.state" => act_call_state(app, state, core, req),
        "call.start" => act_call_start(app, state, core, req),
        "call.livekit_token" => act_call_livekit_token(app, state, core, req),
        "call.join" => act_call_join(app, state, core, req),
        "call.leave" => act_call_leave(app, state, core, req),
        "call.mute" => act_call_mute(app, state, core, req),
        "call.mute_all" => act_call_mute_all(app, state, core, req),
        "call.lock" => act_call_lock(app, state, core, req),
        "call.record" => act_call_record(app, state, core, req),
        "call.hand" => act_call_hand(app, state, core, req),
        "call.kick" => act_call_kick(app, state, core, req),
        "call.signal.post" => act_call_signal_post(app, state, core, req),
        "call.signal.take" => act_call_signal_take(app, state, core, req),
        // 第九轮：旧 call.* 臂未命中的新 id（invite/accept/track/call.live.* 等）兜底委托 G09 碎片。
        _ => g09_calls_router(app, state, core, req),
    }
}

/// 视频/直播域（D6 逐域退役）：只退役控制面（读旧会话的那部分）。
///
/// 播放面（meta/清单/分片/mp4/缩略图）服务端按设计匿名（issue #7），不经过桥；
/// 上传（multipart 二进制）在消费侧显式阻塞，无流式提供者。见 `video.inc`。
pub(crate) fn video_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "video.meta" => act_video_meta(app, state, core, req),
        "video.stats" => act_video_stats(app, state, core, req),
        "video.view" => act_video_view(app, state, core, req),
        "video.feed" => act_video_feed(app, state, core, req),
        "live.state" => act_live_state(app, state, core, req),
        "live.start" => act_live_start(app, state, core, req),
        "live.stop" => act_live_stop(app, state, core, req),
        "live.join" => act_live_join(app, state, core, req),
        "live.leave" => act_live_leave(app, state, core, req),
        "live.danmaku" => act_live_danmaku(app, state, core, req),
        // 第九轮：live.* 新 id（如 live.watch）兜底委托 G09；video.* 旧播放面仍诚实 unrouted。
        _ => delegate_g09_live_or_unrouted(app, state, core, req),
    }
}

/// 已归档的通话/RTC 控制面（#673 服务端 `/api/calls*`、`/api/recordings` 已退场）。
///
/// 保留路由臂只为让 capabilities 的 STUBBED_ACTIONS 与实际路由一致；所有动作都
/// 如实返回 NOT_IMPLEMENTED，不再向已删除的端点发请求。
pub(crate) fn g09_calls_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "call.invite"
        | "call.accept"
        | "call.reject"
        | "call.cancel"
        | "call.end"
        | "call.session.state"
        | "call.records.list"
        | "call.track.mute"
        | "call.track.switch"
        | "call.camera"
        | "call.track.list"
        | "rtc.device.list"
        | "rtc.e2ee.status"
        | "rtc.device.select"
        | "rtc.turn.credentials"
        | "rtc.e2ee.key.rotate"
        | "rtc.recording.request"
        | "rtc.recording.consent"
        | "rtc.recording.stop"
        | "call.live.watch"
        | "live.watch"
        | "call.live.leave"
        | "call.live.stop" => act_g09_archived(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

/// 统一拒绝已归档的 G09 控制面动作。
pub(crate) fn act_g09_archived<R: tauri::Runtime>(
    _app: &tauri::AppHandle<R>,
    _state: &AppState,
    _core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    Err(BridgeError::NotImpl(format!(
        "{} 已随服务端 calls-v1 归档退场（#673）",
        req.action_id
    )))
}

/// video_router 同时服务 video/live 两个头；仅 live 头的未命中 id 交给 G09，
/// video 头（播放面按设计匿名/阻塞）保持旧的 unrouted。
pub(crate) fn delegate_g09_live_or_unrouted<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let head = req.action_id.split('.').next().unwrap_or("");
    if head == "live" {
        g09_calls_router(app, state, core, req)
    } else {
        Err(unrouted(req))
    }
}

/// 内容域（D6 逐域退役）：moments/favorites/report/stickers 控制面。
/// G05 契约面里服务端未对齐的部分（articles/publishers）在消费侧显式阻塞。
pub(crate) fn content_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "moment.publish" => act_moment_publish(app, state, core, req),
        "moment.feed" => act_moment_feed(app, state, core, req),
        "moment.detail" => act_moment_detail(app, state, core, req),
        "moment.remove" => act_moment_remove(app, state, core, req),
        "moment.like" => act_moment_like(app, state, core, req),
        "moment.unlike" => act_moment_unlike(app, state, core, req),
        "moment.comment" => act_moment_comment(app, state, core, req),
        "moment.comment.remove" => act_moment_comment_remove(app, state, core, req),
        "report.create" => act_report(app, state, core, req),
        "favorite.list" => act_favorite_list(app, state, core, req),
        "favorite.one" => act_favorite_one(app, state, core, req),
        "favorite.remove" => act_favorite_remove(app, state, core, req),
        "favorite.add" => act_favorite_add(app, state, core, req),
        "favorite.update" => act_favorite_update(app, state, core, req),
        "sticker.packs" => act_sticker_packs(app, state, core, req),
        "moment.media_url" => act_media_signed_url(app, state, core, req),
        // 第九轮：moment/favorite/sticker 的新增 id 兜底委托 G05 碎片；report.* 无 G05 碎片，保持 unrouted。
        _ => delegate_g05_content_or_unrouted(app, state, core, req),
    }
}

/// content_router 服务 moment/favorite/report/sticker 头；moment→G05 内容路由，
/// favorite/sticker→G05 收藏路由；report 等无碎片的头保持旧 unrouted。
pub(crate) fn delegate_g05_content_or_unrouted<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let head = req.action_id.split('.').next().unwrap_or("");
    match head {
        "moment" => g05_content_router(app, state, core, req),
        "favorite" | "sticker" => g05_favorites_router(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

/// 文件域（D6 逐域退役）：文件中心控制面（列表/改名/分享/删除）经认证桥打到
/// G04 的 `/api/v1/files*`。二进制上传/下载与备份清理计划无 JSON 流式提供者，
/// 在消费侧显式阻塞（同视频域上传口径），不在本桥伪造。
pub(crate) fn files_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    match req.action_id.as_str() {
        "file.list" => act_file_list(app, state, core, req),
        "file.rename" => act_file_rename(app, state, core, req),
        "file.share" => act_file_share(app, state, core, req),
        "file.remove" => act_file_remove(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

/// 发现域（D6 逐域退役）：服务目录控制面（目录/报价/下单/查单/列举/退款）经
/// 认证桥打到 G07 服务目录服务端。识图/翻译（multipart + 外部 AI）无核心提供者，
/// 在消费侧显式阻塞，不在本桥伪造。无供应商凭据时服务端诚实回 501。
pub(crate) fn discover_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    match req.action_id.as_str() {
        "discover.services" => act_discover_services(app, state, core, req),
        "discover.quote" => act_discover_quote(app, state, core, req),
        "discover.order_create" => act_discover_order_create(app, state, core, req),
        "discover.order_get" => act_discover_order_get(app, state, core, req),
        "discover.orders" => act_discover_orders(app, state, core, req),
        "discover.order_refund" => act_discover_order_refund(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

/// 小程序域（D6 逐域退役）：目录/授权/卸载控制面经认证桥打到 G08 服务端。
/// install 与包体下载（二进制 + sha256 校验）无 JSON 流式提供者，在消费侧
/// 显式阻塞，不在本桥伪造。
pub(crate) fn mini_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    match req.action_id.as_str() {
        "mini.list" => act_mini_list(app, state, core, req),
        "mini.releases" => act_mini_releases(app, state, core, req),
        "mini.grants" => act_mini_grants(app, state, core, req),
        "mini.grant" => act_mini_grant(app, state, core, req),
        "mini.revoke" => act_mini_revoke(app, state, core, req),
        "mini.uninstall" => act_mini_uninstall(app, state, core, req),
        // 第八轮：mini.catalog.*/mini.host.*/mini.release.* 委托 G08 碎片；旧 6 条 mini.* 已在上方优先命中。
        _ => g08_mini_router(app, state, core, req),
    }
}
pub(crate) fn search_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "search.query" => act_search_query(app, state, core, req),
        // 第九轮：search.content/trends 等新 id 兜底委托 G05 统一搜索碎片（route_for 已对 content/trends 直连，此处兜底其余 family）。
        _ => g05_search_router(app, state, core, req),
    }
}

pub(crate) fn settings_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "preferences.get" => act_preferences_get(app, state, core, req),
        "preferences.set" => act_preferences_set(app, state, core, req),
        "secrets.status" => act_secrets_status(app, state, core, req),
        "secrets.lock" => act_secrets_lock(app, state, core, req),
        "secrets.migrate" => act_secrets_migrate(app, state, core, req),
        "storage.status" => act_storage_status(app, state, core, req),
        "storage.location" => act_storage_location(app, state, core, req),
        "storage.cache.clear" => act_storage_cache_clear(app, state, core, req),
        "backup.create" => act_backup_create(app, state, core, req),
        "backup.verify" => act_backup_verify(app, state, core, req),
        "backup.import" => act_backup_import(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

pub(crate) fn info_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "app.info" => act_app_info(app, state, core, req),
        "app.update.check" => act_app_update_check(app, state, core, req),
        "app.server.config.get" => act_app_server_config_get(app, state, core, req),
        "app.server.config.set" => act_app_server_config_set(app, state, core, req),
        "app.connection.status" => act_app_connection_status(app, state, core, req),
        "app.connection.reconnect" => act_app_connection_reconnect(app, state, core, req),
        "app.connection.watermark.clear" => {
            act_app_connection_watermark_clear(app, state, core, req)
        }
        _ => Err(unrouted(req)),
    }
}

/// capabilities：如实上报。动作清单 = 真实实现的那组（见 IMPLEMENTED_ACTIONS）。
///
/// `platform` 段与顶层 `secrets_os_backed` **全部来自 CoreState 里的运行时探测缓存**
/// （首次 core_capabilities 时 `ensure_platform_caps` 懒探测写入，keyring 后台回填），
/// 不硬编码 true：探测失败/降级时对应 flag 为 false，前端据此显示"不支持"，
/// 而对应 action 仍会如实回 NOT_IMPLEMENTED。
/// `window_controls` 是 tauri core API（无插件），报 true 表示有实现；运行时无主窗口时
/// 由 `platform.window.*` action 回 NOT_IMPLEMENTED。`screenshot` 契约无对应 action，报 false。
pub fn capabilities(core: &CoreState) -> Value {
    let caps = core.platform_caps();
    let secrets_ok = caps.secrets_os_backed;

    let mut notes: Vec<String> = vec![
        "G01-02：新 UI 经 core_dispatch 走与旧 UI 同一 Rust 后端（HTTP 控制面 + QUIC hub + 本地 SQLite）".to_string(),
        "未列出的 action 一律返回 NOT_IMPLEMENTED，不伪造成功".to_string(),
        "platform.secrets.* 优先系统钥匙串（keyring），不可用时降级应用数据目录 AEAD 加密文件（密文 secrets-file.json，主密钥在独立 keys/ 目录），data.storage 如实报 os_keychain/file/unknown/none".to_string(),
        "锁定态策略：窗口控制/托盘角标/通知权限/开机自启/全局快捷键/服务器配置读取与连接状态等基础操作锁定时仍可用；通知弹窗、凭据读写、本地文件、剪贴板写入、切换服务器在锁定时回 FORBIDDEN 并附原因；其余业务 action（消息/媒体/钱包/联系人等）锁定时回 UNAUTHENTICATED。".to_string(),
        format!("锁策略单一来源：contracts/lock-policy.json（allow/deny/deny_prefixes），build.rs 编译期 codegen 为常量 v{LOCK_POLICY_VERSION}，形状非法编译失败；前端由生成器消费同一份。"),
    ];
    if !secrets_ok {
        notes.push(
            "当前平台无 Secret Service/系统钥匙串，secrets.* 以 AEAD 加密落在应用数据目录（密文 secrets-file.json，主密钥在独立 keys/ 目录 0600），secrets_os_backed=false；首次成功读写前 data.storage 报 unknown".to_string(),
        );
    }
    if let Some(acl) = core.secrets_acl_status() {
        if !acl.ok {
            notes.push(format!(
                "Windows 密钥文件 ACL 收紧失败（icacls）：{}；密钥文件仍经 write_private 写 0600，但 DACL 未按预期收紧，不得假设 ACL 已生效。",
                acl.error
            ));
        }
    }
    if !caps.tray {
        notes.push("托盘运行时探测不可用（platform.tray=false）；platform.tray.set_badge 将如实返回 NOT_IMPLEMENTED。".to_string());
    }
    if !caps.notifications {
        notes.push("通知运行时探测不可用（platform.notifications=false）；platform.notification.show 将如实返回 NOT_IMPLEMENTED。".to_string());
    }
    if !caps.autostart {
        notes.push("开机自启运行时探测不可用（platform.autostart=false）；platform.autostart.set 将如实返回 NOT_IMPLEMENTED。".to_string());
    }
    if !caps.global_shortcuts {
        notes.push("全局快捷键插件未就绪（platform.global_shortcuts=false）；platform.shortcut.register 将如实返回 NOT_IMPLEMENTED。".to_string());
    }

    json!({
        "contract_version": "1",
        "transport": "tauri",
        "actions": IMPLEMENTED_ACTIONS,
        "qr_login": true,
        // 顶层与 platform 段的 secrets_os_backed 必须同源（运行时探测），不再自相矛盾。
        "secrets_os_backed": secrets_ok,
        "sync_range": true,
        "platform": {
            "window_controls": true,
            "tray": caps.tray,
            "notifications": caps.notifications,
            "autostart": caps.autostart,
            "global_shortcuts": caps.global_shortcuts,
            "secrets_os_backed": secrets_ok,
            "file_picker": caps.file_picker,
            "clipboard": caps.clipboard,
            "screenshot": false,
        },
        "notes": notes,
    })
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------
