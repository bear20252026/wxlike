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
fn dispatch_inner<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    if core.is_locked() && !lock_exempt(&req.action_id) {
        return Err(BridgeError::Unauth("应用已锁定，请先解锁".into()));
    }
    let Some(route) = route_for::<R>(&req.action_id) else {
        return Err(unrouted(req));
    };
    route(app, state, core, req)
}

/// 锁定态仍必须能走的路：查看锁定投影、解锁、退出登录、会话恢复（解锁需要
/// 账号投影）、以及不含用户数据的应用信息。其余一律在总入口挡掉，避免每个
/// 子路由各写一遍再漏一条。
fn lock_exempt(action_id: &str) -> bool {
    matches!(
        action_id,
        "security.unlock"
            | "security.lock"
            | "identity.session.projection"
            | "identity.session.restore"
            | "identity.session.logout"
            | "secrets.status"
            | "app.info"
            | "app.capabilities"
    )
}

/// 域前缀表：action 的第一段（identity 取到第二段）→ 子路由。
///
/// 表里只有前缀，没有完整 action_id。`tests/catalog_drift.rs` 按这份表逐条验证
/// "子路由的每条臂都能从这里走到、且走到的是它自己"，所以挂错域/漏一个域都会红。
fn route_for<R: tauri::Runtime>(action_id: &str) -> Option<Route<R>> {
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
        ("wallet", _) => wallet_router::<R>,
        ("call", _) => call_router::<R>,
        ("video", _) => video_router::<R>,
        ("live", _) => video_router::<R>,
        ("moment", _) => content_router::<R>,
        ("favorite", _) => content_router::<R>,
        ("report", _) => content_router::<R>,
        ("sticker", _) => content_router::<R>,
        ("file", _) => files_router::<R>,
        ("discover", _) => discover_router::<R>,
        ("mini", _) => mini_router::<R>,
        ("search", _) => search_router::<R>,
        ("preferences", _) => settings_router::<R>,
        ("secrets", _) => settings_router::<R>,
        ("storage", _) => settings_router::<R>,
        ("backup", _) => settings_router::<R>,
        ("app", _) => info_router::<R>,
        _ => return None,
    })
}

/// 两条"走不到处理器"的路共用同一句实话：总入口认不出这个域，
/// 或域里没有这条臂。错误文案只有一份，不会两边各写一套再各自漂移。
fn unrouted(req: &CoreRequest) -> BridgeError {
    BridgeError::NotImpl(format!(
        "core 桥未实现 {}（action 需先在 cmd catalog 登记）",
        req.action_id
    ))
}

fn session_router<R: tauri::Runtime>(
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
        _ => Err(unrouted(req)),
    }
}

fn qr_router<R: tauri::Runtime>(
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
        _ => Err(unrouted(req)),
    }
}

fn messaging_router<R: tauri::Runtime>(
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
        _ => Err(unrouted(req)),
    }
}

fn media_router<R: tauri::Runtime>(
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
        _ => Err(unrouted(req)),
    }
}

fn relations_router<R: tauri::Runtime>(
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
        _ => Err(unrouted(req)),
    }
}

/// 钱包域（#293）：钱的所有读写都从这里过，UI 侧不再自己发 HTTP。
///
/// 每条臂都走 [`authed_json`]——它是桥里唯一允许直连平台的出口，Bearer 由
/// `wxlike-client` 的 `Http` 统一挂（凭据只在 Rust 侧，没有任何 action 会把
/// token 回给 webview，见 `tests/bridge_wallet_auth.rs`）。
fn wallet_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    let _ = (app, core);
    match req.action_id.as_str() {
        "wallet.balance.get" => act_wallet_balance(app, state, core, req),
        "wallet.ledger.page" => act_wallet_ledger_page(app, state, core, req),
        "wallet.transfer" => act_wallet_transfer(app, state, core, req),
        "wallet.redpacket.create" => act_wallet_redpacket_create(app, state, core, req),
        "wallet.redpacket.get" => act_wallet_redpacket_get(app, state, core, req),
        "wallet.redpacket.claim" => act_wallet_redpacket_claim(app, state, core, req),
        "wallet.redpacket.list" => act_wallet_redpacket_list(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

/// 通话域（D6 逐域退役）：信令与房间控制都从这里过，UI 侧不再自己发 HTTP。
///
/// 每条臂都走 [`authed_json`]（见 `call.inc`）。控制类端点服务端回 204，
/// 桥读成 `{}` 如实上报成功；mute-all/signal 回各自的 JSON 形状，原样透传。
fn call_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "call.state" => act_call_state(app, state, core, req),
        "call.start" => act_call_start(app, state, core, req),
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
        _ => Err(unrouted(req)),
    }
}

/// 视频/直播域（D6 逐域退役）：只退役控制面（读旧会话的那部分）。
///
/// 播放面（meta/清单/分片/mp4/缩略图）服务端按设计匿名（issue #7），不经过桥；
/// 上传（multipart 二进制）在消费侧显式阻塞，无流式提供者。见 `video.inc`。
fn video_router<R: tauri::Runtime>(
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
        _ => Err(unrouted(req)),
    }
}

/// 内容域（D6 逐域退役）：moments/favorites/report/stickers 控制面。
/// G05 契约面里服务端未对齐的部分（articles/publishers）在消费侧显式阻塞。
fn content_router<R: tauri::Runtime>(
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
        _ => Err(unrouted(req)),
    }
}

/// 文件域（D6 逐域退役）：文件中心控制面（列表/改名/分享/删除）经认证桥打到
/// G04 的 `/api/v1/files*`。二进制上传/下载与备份清理计划无 JSON 流式提供者，
/// 在消费侧显式阻塞（同视频域上传口径），不在本桥伪造。
fn files_router<R: tauri::Runtime>(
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
fn discover_router<R: tauri::Runtime>(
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
fn mini_router<R: tauri::Runtime>(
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
        _ => Err(unrouted(req)),
    }
}
fn search_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "search.query" => act_search_query(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

fn settings_router<R: tauri::Runtime>(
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
        "storage.cache.clear" => act_storage_cache_clear(app, state, core, req),
        "backup.create" => act_backup_create(app, state, core, req),
        "backup.verify" => act_backup_verify(app, state, core, req),
        "backup.import" => act_backup_import(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

fn info_router<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    state: &AppState,
    core: &CoreState,
    req: &CoreRequest,
) -> Result<Value, BridgeError> {
    match req.action_id.as_str() {
        "app.info" => act_app_info(app, state, core, req),
        _ => Err(unrouted(req)),
    }
}

/// capabilities：如实上报。动作清单 = 真实实现的那组（见 IMPLEMENTED_ACTIONS）。
pub fn capabilities() -> Value {
    json!({
        "contract_version": "1",
        "transport": "tauri",
        "actions": IMPLEMENTED_ACTIONS,
        "qr_login": true,
        "secrets_os_backed": false,
        "sync_range": true,
        "notes": [
            "G01-02：新 UI 经 core_dispatch 走与旧 UI 同一 Rust 后端（HTTP 控制面 + QUIC hub + 本地 SQLite）",
            "未列出的 action 一律返回 NOT_IMPLEMENTED，不伪造成功",
        ],
    })
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------
