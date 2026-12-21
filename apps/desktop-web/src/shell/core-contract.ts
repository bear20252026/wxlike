/**
 * Consumer-side view of the Rust core contract (ADR-04).
 *
 * G01 owns the generated bindings. Until G01-02/G01-03 land this file is the
 * frozen shape G10 codes against: ActionRequest in, ActionResponse/EventEnvelope
 * out, no HTTP/QUIC/bincode in the webview. Field names and the action catalog
 * must be ratified by G00-03 before integration acceptance.
 */

// @@gen:action-id BEGIN
// 由 scripts/gen-contract.py 从单一源生成，勿手改；改单一源后重跑本脚本。
export type ActionId =
  "app.connection.reconnect" | "app.connection.status" | "app.connection.watermark.clear" | "app.info" | "app.server.config.get" |
  "app.server.config.set" | "app.update.check" | "backup.create" | "backup.import" | "backup.verify" |
  "call.accept" | "call.camera" | "call.cancel" | "call.end" | "call.hand" |
  "call.invite" | "call.join" | "call.kick" | "call.leave" | "call.live.leave" |
  "call.live.stop" | "call.live.watch" | "call.lock" | "call.mute" | "call.mute_all" |
  "call.record" | "call.records.list" | "call.reject" | "call.session.state" | "call.signal.post" |
  "call.signal.take" | "call.start" | "call.state" | "call.track.list" | "call.track.mute" |
  "call.track.switch" | "card.create" | "card.render" | "card.request_friend" | "card.resolve" |
  "card.revoke_all" | "card.rotate" | "card.save" | "card.share" | "channel.comment" |
  "channel.comment.delete" | "channel.comments" | "channel.delete" | "channel.detail" | "channel.feed" |
  "channel.follow" | "channel.like" | "channel.play" | "channel.publish" | "channel.report" |
  "channel.review" | "channel.unfollow" | "channel.unlike" | "commerce.balance.get" | "commerce.card.bind" |
  "commerce.card.list" | "commerce.card.unbind" | "commerce.entitlement.barcode" | "commerce.entitlement.claim" | "commerce.entitlement.get" |
  "commerce.entitlement.issue" | "commerce.entitlement.redeem" | "commerce.entitlement.rule.publish" | "commerce.entitlement.token" | "commerce.order.cancel" |
  "commerce.order.create" | "commerce.order.fulfil" | "commerce.order.get" | "commerce.order.pay" | "commerce.order.payment" |
  "commerce.payment.create" | "commerce.payment.get" | "commerce.payment.pay" | "commerce.payment.qr.pay" | "commerce.payment.refresh" |
  "commerce.reconcile.list" | "commerce.reconcile.resolve" | "commerce.reconcile.run" | "commerce.redpacket.claim" | "commerce.redpacket.create" |
  "commerce.redpacket.expire" | "commerce.redpacket.get" | "commerce.refund.create" | "commerce.refund.refresh" | "commerce.statement.page" |
  "commerce.topup.confirm" | "commerce.topup.create" | "commerce.topup.get" | "commerce.transfer.accept" | "commerce.transfer.create" |
  "commerce.transfer.expire" | "commerce.transfer.get" | "commerce.transfer.prepare" | "commerce.transfer.reject" | "commerce.withdrawal.create" |
  "commerce.withdrawal.get" | "commerce.withdrawal.refresh" | "device.list" | "device.revoke" | "device.verify" |
  "discover.order_create" | "discover.order_get" | "discover.order_refund" | "discover.orders" | "discover.quote" |
  "discover.services" | "favorite.add" | "favorite.delete" | "favorite.get" | "favorite.list" |
  "favorite.message.add" | "favorite.object.add" | "favorite.one" | "favorite.remove" | "favorite.reorder" |
  "favorite.search" | "favorite.update" | "file.list" | "file.remove" | "file.rename" |
  "file.share" | "identity.account.delete" | "identity.account.job.cancel" | "identity.account.jobs" | "identity.device.list" |
  "identity.device.revoke" | "identity.export.request" | "identity.export.status" | "identity.login" | "identity.login.challenge" |
  "identity.login.methods" | "identity.login.verify" | "identity.logout" | "identity.preferences.patch" | "identity.qr_login.approve" |
  "identity.qr_login.bind" | "identity.qr_login.cancel" | "identity.qr_login.create" | "identity.qr_login.exchange" | "identity.qr_login.poll" |
  "identity.qr_login.refresh" | "identity.qr_login.reject" | "identity.qr_login.scan" | "identity.qr_login.switch_account" | "identity.refresh" |
  "identity.session.list" | "identity.session.login" | "identity.session.logout" | "identity.session.projection" | "identity.session.register" |
  "identity.session.restore" | "identity.session.revoke" | "live.danmaku" | "live.join" | "live.leave" |
  "live.start" | "live.state" | "live.stop" | "live.watch" | "location.geo.block" |
  "location.geo.nearby" | "location.geo.opt_in" | "location.geo.publish" | "location.geo.report" | "location.geo.revoke" |
  "location.match.cancel" | "location.match.confirm" | "location.match.join" | "location.match.start" | "location.navigate" |
  "location.poi.search" | "location.share.join" | "location.share.latest" | "location.share.leave" | "location.share.start" |
  "location.share.stop" | "location.share.update" | "media.blob.get" | "media.upload.begin" | "media.upload.cancel" |
  "media.upload.complete" | "media.upload.part" | "messaging.conversation.ensure" | "messaging.conversation.mute" | "messaging.conversation.pin" |
  "messaging.conversation.read_all" | "messaging.conversations.list" | "messaging.draft.clear" | "messaging.draft.get" | "messaging.draft.save" |
  "messaging.forward" | "messaging.history.clear" | "messaging.history.jump" | "messaging.history.page" | "messaging.history.purge" |
  "messaging.history.retention.get" | "messaging.history.retention.set" | "messaging.history.search" | "messaging.history.stats" | "messaging.messages.page" |
  "messaging.read" | "messaging.recall" | "messaging.retry" | "messaging.send" | "messaging.session.archive" |
  "messaging.session.batch" | "messaging.session.delete_everywhere" | "messaging.session.delete_local" | "messaging.session.list" | "messaging.session.mark_read" |
  "messaging.session.mark_unread" | "messaging.session.mute" | "messaging.session.pin" | "messaging.session.recover_window" | "messaging.session.restore" |
  "mini.catalog.favorite" | "mini.catalog.install" | "mini.catalog.recent" | "mini.catalog.recommend" | "mini.catalog.search" |
  "mini.catalog.uninstall" | "mini.catalog.upgrade" | "mini.grant" | "mini.grants" | "mini.host.launch" |
  "mini.host.pause" | "mini.host.request" | "mini.host.resume" | "mini.host.status" | "mini.host.terminate" |
  "mini.list" | "mini.release.install" | "mini.release.rollback" | "mini.release.update" | "mini.release.verify" |
  "mini.releases" | "mini.revoke" | "mini.uninstall" | "moment.album" | "moment.comment" |
  "moment.comment.delete" | "moment.comment.remove" | "moment.delete" | "moment.detail" | "moment.draft.delete" |
  "moment.draft.list" | "moment.draft.save" | "moment.feed" | "moment.like" | "moment.media_url" |
  "moment.publish" | "moment.remove" | "moment.report" | "moment.unlike" | "note.autosave" |
  "note.create" | "note.delete" | "note.get" | "note.list" | "note.update" |
  "note.versions" | "notification.list" | "notification.read" | "ocr.speech.transcribe" | "ocr.vision.consent.grant" |
  "ocr.vision.consent.revoke" | "ocr.vision.data.delete" | "ocr.vision.identify" | "ocr.vision.ocr" | "official.article.create" |
  "official.article.delete" | "official.article.get" | "official.article.react" | "official.article.read" | "official.article.update" |
  "official.publisher.articles" | "official.publisher.create" | "official.publisher.follow" | "official.publisher.get" | "official.publisher.list" |
  "official.publisher.unfollow" | "official.publisher.unread" | "platform.autostart.get" | "platform.autostart.set" | "platform.clipboard.write" |
  "platform.file.close" | "platform.file.open" | "platform.file.pick" | "platform.file.read_chunk" | "platform.file.save" |
  "platform.notification.permission" | "platform.notification.request" | "platform.notification.show" | "platform.secrets.delete" | "platform.secrets.get" |
  "platform.secrets.set" | "platform.shortcut.register" | "platform.shortcut.unregister" | "platform.tray.set_badge" | "platform.window.close" |
  "platform.window.fullscreen" | "platform.window.minimize" | "platform.window.toggle_maximize" | "preferences.get" | "preferences.set" |
  "qr.render" | "qr.scan.approve_payment" | "qr.scan.confirm_external" | "qr.scan.decode" | "relations.block" |
  "relations.common_groups" | "relations.group.announcement.get" | "relations.group.announcement.set" | "relations.group.kick" | "relations.group.member.add" |
  "relations.group.member.remove" | "relations.group.members" | "relations.group.qr.get" | "relations.group.remark.set" | "relations.group.settings.get" |
  "relations.group.settings.set" | "relations.list" | "relations.note.set" | "relations.profile" | "relations.request.accept" |
  "relations.request.decline" | "relations.request.send" | "relations.requests.incoming" | "relations.star.set" | "relations.tag.set" |
  "report.create" | "rtc.device.list" | "rtc.device.select" | "rtc.e2ee.key.rotate" | "rtc.e2ee.status" |
  "rtc.recording.consent" | "rtc.recording.request" | "rtc.recording.stop" | "rtc.turn.credentials" | "search.content" |
  "search.query" | "search.trends" | "secret.message.burn" | "secret.message.tick" | "secret.policy.get" |
  "secret.session.agree" | "secret.session.disable" | "secret.session.enable" | "secret.session.exit_clear" | "secret.session.status" |
  "secrets.lock" | "secrets.migrate" | "secrets.status" | "security.device.verify" | "security.keys.claim" |
  "security.keys.list" | "security.keys.publish" | "security.keys.rotate" | "security.lock" | "security.privacy.evaluate" |
  "security.unlock" | "services.catalog.get" | "services.catalog.list" | "services.games.external_link" | "services.games.launch" |
  "services.games.list" | "services.games.purchase" | "services.games.save.delete" | "services.games.save.read" | "services.games.save.write" |
  "services.order.cancel" | "services.order.create" | "services.order.fulfill" | "services.order.get" | "services.order.list" |
  "services.order.query" | "services.order.refund" | "services.quote.create" | "services.quote.get" | "services.reservations.cancel" |
  "services.reservations.confirm" | "services.reservations.hold" | "services.reservations.profile.delete" | "services.reservations.profile.open" | "services.reservations.profile.seal" |
  "services.reservations.search" | "services.retail.cart.add" | "services.retail.cart.remove" | "services.retail.checkout" | "services.retail.search" |
  "services.utilities.bill_lookup" | "services.utilities.donate" | "services.utilities.pay_bill" | "status.background.get" | "status.background.save" |
  "status.clear" | "status.detail" | "status.list" | "status.react" | "status.set" |
  "status.sweep" | "sticker.delete" | "sticker.install" | "sticker.list" | "sticker.order" |
  "sticker.pack.create" | "sticker.pack.delete" | "sticker.pack.get" | "sticker.pack.list" | "sticker.packs" |
  "sticker.send" | "sticker.uninstall" | "storage.cache.clear" | "storage.location" | "storage.status" |
  "sync.range.get" | "sync.range.set" | "translate.consent.grant" | "translate.consent.revoke" | "translate.data.delete" |
  "translate.local.cancel" | "translate.local.consent.grant" | "translate.local.consent.revoke" | "translate.local.consent.status" | "translate.local.mode.get" |
  "translate.local.mode.set" | "translate.local.text" | "translate.text" | "video.feed" | "video.meta" |
  "video.stats" | "video.view" | "wallet.balance.get" | "wallet.ledger.page" | "wallet.redpacket.claim" |
  "wallet.redpacket.create" | "wallet.redpacket.get" | "wallet.redpacket.list" | "wallet.transfer";
// @@gen:action-id END

export interface ActionRequest<P = unknown> {
  action_id: ActionId;
  request_id: string;
  schema_version: 1;
  idempotency_key?: string;
  params: P;
}

// @@gen:error-code BEGIN
// 由 scripts/gen-contract.py 从单一源生成，勿手改；改单一源后重跑本脚本。
export const ERROR_CODES = [
  "UNAUTHENTICATED", "FORBIDDEN", "VALIDATION", "CONFLICT", "REQUIRES_CONFIRMATION", "RATE_LIMITED",
  "DEPENDENCY_UNAVAILABLE", "NOT_IMPLEMENTED", "OFFLINE", "NOT_FOUND", "IO_ERROR", "CANCELLED",
  "NOT_READY", "INTERNAL", "TRANSLATION_CONSENT_REQUIRED", "TRANSLATION_RATE_LIMITED", "TRANSLATION_INVALID_ARGUMENT", "TRANSLATION_TIMEOUT",
  "TRANSLATION_CANCELLED", "TRANSLATION_NO_NETWORK", "TRANSLATION_UPSTREAM_RATE_LIMITED", "TRANSLATION_UPSTREAM_UNAVAILABLE", "TRANSLATION_UNAUTHORIZED", "TRANSLATION_BAD_RESPONSE",
  "TRANSLATION_DISABLED", "TRANSLATION_SERVER_PROXY_UNCONFIGURED", "TRANSLATION_INTERNAL",
] as const;

export type ErrorCode = (typeof ERROR_CODES)[number];
// @@gen:error-code END

export interface DomainError {
  code: ErrorCode;
  message: string;
  field_errors?: Record<string, string>;
  retryable: boolean;
  retry_after_ms?: number;
  request_id: string;
}

export type ActionResponse<T> =
  | { ok: true; data: T }
  | { ok: false; error: DomainError };

export interface EventEnvelope<T = unknown> {
  event_id: string;
  aggregate_id: string;
  aggregate_version: string;
  event_type: string;
  server_time_ms: string;
  payload: T;
  /**
   * 桥 emit_core 每条事件携带的续传游标（Rust 发的是对象 `{stream_id, cursor}`，
   * 不是字符串）。订阅方据此记 lastCursor，断线重连/重订阅时回传 core_subscribe。
   */
  cursor?: EventCursor;
}

export interface EventCursor {
  stream_id: string;
  cursor: string;
}

export type Unsubscribe = () => void;

/**
 * core_subscribe 回执（Rust support_subscribe.inc 实际返回，字段名照桥，不自造）。
 * 桥按 EventCursor 补发；补不出时 gap=true 并给 reason + refetch 重拉清单。
 */
export interface ResumeAck {
  subscribed: boolean;
  stream_id: string;
  /** 桥确认的最新位点（对象 {stream_id,cursor}）；无论 gap 与否都应作为下一次订阅的 lastCursor。 */
  cursor: EventCursor;
  /** 桥侧事件日志头序号（Rust u64，JSON number）；不是游标对象，禁止当 EventCursor 读 .cursor。 */
  head: number;
  replayed: number;
  /** 本次补发的起始序号（Rust u64，JSON number）。 */
  replayed_from: number;
  /** 本次补发的结束序号（Rust u64，JSON number）。 */
  replayed_to: number;
  gap: boolean;
  /** stream_reset / journal_truncated / journal_lost / retention_expired / invalid_cursor / cursor_ahead；无缺口为 null。 */
  reason: string | null;
  /** 缺口时桥要求重拉的 action_id 清单。 */
  refetch: string[];
  /** 桥侧游标水位是否已落本地持久层（第四轮新增可选字段）；缺省视为未知，不臆造 true。 */
  persisted?: boolean;
}

/**
 * 续订"未知"信号：老桥回 NOT_IMPLEMENTED、invoke 失败或回执无法解析时使用。
 * 绝不伪造 gap:false——上层据此走一次全量刷新并给用户可见提示。
 */
export interface ResumeUnavailable {
  unavailable: true;
  code: string;
  message?: string;
}

export type ResumeResult = ResumeAck | ResumeUnavailable;

export interface SubscribeOptions {
  /** core_subscribe 回执（含缺口/补发信息）或"续订不可用"未知信号。 */
  onResume?: (result: ResumeResult) => void;
}

/**
 * app.connection.watermark.clear 回执（第七轮 A2 扩为三值 scope，Rust 持久层 server+账号级）。
 * scope 键 = `server_base_url + "\n" + account_user_id`（账号未知时账号段为 "-"）。
 * - "current"：当前 server × 当前账号，server=当前基址、account=当前账号（未知 null）、scopes=1；
 * - "account"：该账号在所有 server 上的 scope，server=null、account=<id>、scopes=真实 distinct 数；
 * - "all"：跨账号全清，server/account=null，scopes=实际清掉的不同 scope 数（前端换服务器不用）。
 * 桥未实现该 action 时回 NOT_IMPLEMENTED（绝不回 cleared:false），前端按“水位未显式清理，已按冷订阅处理”降级。
 */
export interface ConnectionWatermarkClearData {
  cleared: boolean;
  scope: "current" | "all" | "account";
  /** 被清掉的游标水位行数。 */
  watermarks: number;
  /** 被清掉的持久事件行数。 */
  events: number;
  /** 清理时桥认定的当前服务器基址；"account"/"all" 时为 null。 */
  server: string | null;
  /** 清理时桥认定的账号 user_id；"account" 为目标账号，"current" 为当前账号，"all" 为 null。 */
  account: string | null;
  /** 实际清掉的不同 scope（server+账号）数；"current" 恒为 1，"account"/"all" 为真实 scope 数。 */
  scopes: number;
}

/** app.connection.watermark.clear 请求参数（第七轮 A2：scope 三值 + 可选 account）。 */
export interface ConnectionWatermarkClearParams {
  scope: "current" | "all" | "account";
  /** scope:"account" 时指定目标账号；缺省由桥用当前账号，账号未知 → VALIDATION。 */
  account?: string;
}

/** 平台能力开关：由桥的 core_capabilities 如实上报，前端不得硬编码 "true"。 */
export interface PlatformFeatureFlags {
  window_controls: boolean;
  tray: boolean;
  notifications: boolean;
  autostart: boolean;
  global_shortcuts: boolean;
  secrets_os_backed: boolean;
  file_picker: boolean;
  clipboard: boolean;
  screenshot: boolean;
}

export interface CoreCapabilities {
  contract_version: string | null;
  transport: "tauri" | "wasm" | "fixture";
  actions: ActionId[];
  qr_login: boolean;
  secrets_os_backed: boolean;
  sync_range: boolean;
  notes?: string[];
  /** 桌面平台能力；缺失就是未知，界面按不可用处理。 */
  platform?: Partial<PlatformFeatureFlags>;
}

export interface CoreHandle {
  dispatch<T = unknown>(request: ActionRequest): Promise<ActionResponse<T>>;
  /**
   * 订阅核心事件。cursor 为上次收到的位点（null=从头/最新由桥决定）；
   * options.onResume 接收 core_subscribe 回执（补发/gap）或"续订不可用"信号。
   */
  subscribe(
    cursor: EventCursor | null,
    handler: (event: EventEnvelope) => void,
    options?: SubscribeOptions,
  ): Unsubscribe;
  capabilities(): Promise<CoreCapabilities>;
  /**
   * 清空本账号 IndexedDB（kv/events/outbox）。可选：测试替身可以不实现，
   * 但真实 WASM 宿主必须实现，否则会话边界只能清 localStorage，清不掉 outbox 与缓存。
   */
  clearLocalState?(): Promise<void>;
}

/**
 * Stable action ids used by G10 screens. Domain owners ratify in G00-03.
 *
 * 第八轮 W1：各领域 `features/<域>/actions.ts` 的新 id 常量（calls/commerce/mini/
 * discover/content/search/chat）统一汇总在 `./actions-registry.ts`（`REGISTERED_ACTIONS`
 * 先展开本表再按 `<domain>.<key>` 命名空间合并）。本表旧 camelCase key 保持不变，
 * 不要把几百条域常量手抄进来造成漂移；新增域只改 actions-registry.ts。
 */
export const ACTIONS = {
  sessionProjection: "identity.session.projection",
  login: "identity.session.login",
  register: "identity.session.register",
  logout: "identity.session.logout",
  lock: "security.lock",
  unlock: "security.unlock",
  restore: "identity.session.restore",
  qrCreate: "identity.qr_login.create",
  qrCancel: "identity.qr_login.cancel",
  qrSwitchAccount: "identity.qr_login.switch_account",
  syncRangeGet: "sync.range.get",
  syncRangeSet: "sync.range.set",

  conversationsList: "messaging.conversations.list",
  messagesPage: "messaging.messages.page",
  messageSend: "messaging.send",
  messageRetry: "messaging.retry",
  messageRecall: "messaging.recall",
  messageForward: "messaging.forward",
  messageRead: "messaging.read",
  conversationPin: "messaging.conversation.pin",
  conversationMute: "messaging.conversation.mute",
  conversationReadAll: "messaging.conversation.read_all",
  conversationEnsure: "messaging.conversation.ensure",
  draftGet: "messaging.draft.get",
  draftSave: "messaging.draft.save",
  draftClear: "messaging.draft.clear",

  mediaUploadBegin: "media.upload.begin",
  mediaUploadPart: "media.upload.part",
  mediaUploadComplete: "media.upload.complete",
  mediaUploadCancel: "media.upload.cancel",

  relationsList: "relations.list",
  requestsIncoming: "relations.requests.incoming",
  requestSend: "relations.request.send",
  requestAccept: "relations.request.accept",
  requestDecline: "relations.request.decline",
  relationBlock: "relations.block",
  relationNote: "relations.note.set",
  relationTag: "relations.tag.set",
  relationStar: "relations.star.set",
  relationProfile: "relations.profile",
  commonGroups: "relations.common_groups",
  groupMembers: "relations.group.members",
  groupKick: "relations.group.kick",
  groupSettings: "relations.group.settings.set",
  // r42/a1 群能力补全：成员增删 / 公告读写 / 我的备注 / 设置聚合读。
  // groupQrGet 服务端无二维码来源，桥结构化返回 NOT_IMPLEMENTED（见 support_state STUBBED）。
  groupSettingsGet: "relations.group.settings.get",
  groupMemberAdd: "relations.group.member.add",
  groupMemberRemove: "relations.group.member.remove",
  groupAnnouncementGet: "relations.group.announcement.get",
  groupAnnouncementSet: "relations.group.announcement.set",
  groupRemarkSet: "relations.group.remark.set",
  groupQrGet: "relations.group.qr.get",

  // 钱包域（#293 提供者 / #294 消费）。名单与 `core_bridge.rs` 的 `wallet_router`
  // 逐条对齐；`scripts/check-core-transport.mjs` 会把这里与 `lib/domain-registry.ts`
  // 对一遍，两边写歪任一处都红。`redpacketList` 服务端没有路由，桥如实回
  // NOT_IMPLEMENTED —— 登记它不是为了假装能用，而是为了让这个路径不许回落到旧 HTTP。
  walletBalanceGet: "wallet.balance.get",
  walletLedgerPage: "wallet.ledger.page",
  walletTransfer: "wallet.transfer",
  walletRedpacketCreate: "wallet.redpacket.create",
  walletRedpacketGet: "wallet.redpacket.get",
  walletRedpacketClaim: "wallet.redpacket.claim",
  walletRedpacketList: "wallet.redpacket.list",

  // 通话域（D6 逐域退役）。名单与 `core_bridge` 的 `call_router` 逐条对齐；
  // `scripts/check-core-transport.mjs` 会把这里与 `lib/core-transport.ts` 的
  // CALL_ROUTES 对一遍，两边写歪任一处都红。控制类端点服务端回 204，桥读成 {}。
  callState: "call.state",
  callStart: "call.start",
  callJoin: "call.join",
  callLeave: "call.leave",
  callMute: "call.mute",
  callMuteAll: "call.mute_all",
  callLock: "call.lock",
  callRecord: "call.record",
  callHand: "call.hand",
  callKick: "call.kick",
  callSignalPost: "call.signal.post",
  callSignalTake: "call.signal.take",

  // 视频/直播域（D6 逐域退役）：只退役控制面。播放面（清单/分片/mp4/缩略图）
  // 服务端按设计匿名（issue #7），不经过桥；上传在消费侧显式阻塞。名单与
  // `core_bridge` 的 `video_router` 逐条对齐。
  videoMeta: "video.meta",
  videoStats: "video.stats",
  videoView: "video.view",
  videoFeed: "video.feed",
  liveState: "live.state",
  liveStart: "live.start",
  liveStop: "live.stop",
  liveJoin: "live.join",
  liveLeave: "live.leave",
  liveDanmaku: "live.danmaku",

  // 内容域（D6 逐域退役）：moments/favorites/report/stickers 控制面经桥；
  // G05 契约面里服务端未对齐的部分（articles/publishers）在消费侧显式阻塞。
  // 名单与 `core_bridge` 的 `content_router` 逐条对齐。
  momentPublish: "moment.publish",
  momentFeed: "moment.feed",
  momentDetail: "moment.detail",
  momentRemove: "moment.remove",
  momentLike: "moment.like",
  momentUnlike: "moment.unlike",
  momentComment: "moment.comment",
  momentCommentRemove: "moment.comment.remove",
  reportCreate: "report.create",
  favoriteList: "favorite.list",
  favoriteOne: "favorite.one",
  favoriteRemove: "favorite.remove",
  favoriteAdd: "favorite.add",
  favoriteUpdate: "favorite.update",
  stickerPacks: "sticker.packs",
  momentMediaUrl: "moment.media_url",

  // 文件域（D6 逐域退役）：文件中心控制面（列表/改名/分享/删除）经桥打到 G04
  // `/api/v1/files*`。二进制上传/下载与备份清理计划无 JSON 流式提供者，在消费侧
  // 显式阻塞。名单与 `core_bridge` 的 `files_router` 逐条对齐。
  fileList: "file.list",
  fileRename: "file.rename",
  fileShare: "file.share",
  fileRemove: "file.remove",

  // 发现域（D6 逐域退役）：服务目录控制面（目录/报价/下单/查单/列举/退款）经桥
  // 打到 G07 服务目录服务端。识图/翻译（multipart + 外部 AI）无核心提供者，在
  // 消费侧显式阻塞。名单与 `core_bridge` 的 `discover_router` 逐条对齐。
  discoverServices: "discover.services",
  discoverQuote: "discover.quote",
  discoverOrderCreate: "discover.order_create",
  discoverOrderGet: "discover.order_get",
  discoverOrders: "discover.orders",
  discoverOrderRefund: "discover.order_refund",

  // 小程序域（D6 逐域退役）：目录/授权/卸载控制面经桥打到 G08 服务端。
  // install 与包体下载（二进制 + sha256 校验）无核心提供者，在消费侧显式阻塞。
  // 名单与 `core_bridge` 的 `mini_router` 逐条对齐。
  miniList: "mini.list",
  miniReleases: "mini.releases",
  miniGrants: "mini.grants",
  miniGrant: "mini.grant",
  miniRevoke: "mini.revoke",
  miniUninstall: "mini.uninstall",

  // 平台能力域（桌面端）。全部走 core_dispatch 的 action 面，不新增 raw IPC 命令；
  // 拿不到的项由桥如实回 NOT_IMPLEMENTED/UNSUPPORTED，界面据此显示不可用，
  // 不允许把失败渲染成成功。字段形状见 docs/plan/desktop-bridge-contract.md。
  platformWindowMinimize: "platform.window.minimize",
  platformWindowToggleMaximize: "platform.window.toggle_maximize",
  platformWindowClose: "platform.window.close",
  platformWindowFullscreen: "platform.window.fullscreen",
  platformNotificationPermission: "platform.notification.permission",
  platformNotificationRequest: "platform.notification.request",
  platformNotificationShow: "platform.notification.show",
  platformAutostartGet: "platform.autostart.get",
  platformAutostartSet: "platform.autostart.set",
  platformShortcutRegister: "platform.shortcut.register",
  platformShortcutUnregister: "platform.shortcut.unregister",
  platformTrayBadge: "platform.tray.set_badge",
  platformSecretGet: "platform.secrets.get",
  platformSecretSet: "platform.secrets.set",
  platformSecretDelete: "platform.secrets.delete",
  platformFilePick: "platform.file.pick",
  /**
   * P0 安全修复（breaking）：文件读改为句柄令牌。
   * open {path} → {handle,path,size}；read_chunk 只接受 {handle,offset,length}，
   * 仍传 path 会被桥以 VALIDATION 拒绝；close {handle} 释放。
   * 前端统一走 `win/service/file-chunk.ts` 的 readFileChunked(path)，不要直接拼 path。
   */
  platformFileOpen: "platform.file.open",
  platformFileReadChunk: "platform.file.read_chunk",
  platformFileClose: "platform.file.close",
  platformFileSave: "platform.file.save",
  platformClipboardWrite: "platform.clipboard.write",

  // 媒体读取：图片消息下载字节。上传仍走 mediaUpload*，发图不新增 action。
  mediaBlobGet: "media.blob.get",

  // 服务器地址与连接状态：地址持久化在 Rust 侧本地 SQLite kv，不落 localStorage。
  serverConfigGet: "app.server.config.get",
  serverConfigSet: "app.server.config.set",
  connectionStatus: "app.connection.status",
  connectionReconnect: "app.connection.reconnect",
  /** 显式清持久事件水位（换服务器后、bootstrap 前调用）；params {scope?: "current"|"all"}。 */
  connectionWatermarkClear: "app.connection.watermark.clear",

  searchQuery: "search.query",
  preferencesGet: "preferences.get",
  preferencesSet: "preferences.set",
  secretsStatus: "secrets.status",
  secretsLock: "secrets.lock",
  secretsMigrate: "secrets.migrate",
  storageStatus: "storage.status",
  storageLocation: "storage.location",
  cacheClear: "storage.cache.clear",
  backupCreate: "backup.create",
  backupVerify: "backup.verify",
  backupImport: "backup.import",
  appInfo: "app.info",
  // r42/a1：app.update.check 无 updater 插件/发布源时桥回 NOT_IMPLEMENTED。
  appUpdateCheck: "app.update.check",

  // 桌面本地直连翻译（进程内混元）：7 个原 raw IPC command 收进 core_dispatch，
  // 由 Rust translate_local.inc 承接，复用托管的 DirectTranslationClient；
  // 与发现域的服务端代理翻译臂是两条数据面。错误码走 TRANSLATION_* 域码原样透传。
  translateLocalText: "translate.local.text",
  translateLocalConsentStatus: "translate.local.consent.status",
  translateLocalConsentGrant: "translate.local.consent.grant",
  translateLocalConsentRevoke: "translate.local.consent.revoke",
  translateLocalModeGet: "translate.local.mode.get",
  translateLocalModeSet: "translate.local.mode.set",
  translateLocalCancel: "translate.local.cancel",
} as const;

export function isErrorCode(value: string): value is ErrorCode {
  // 码表由 contracts/error-codes.json 生成（见文件顶部 @@gen:error-code），勿在此手抄。
  return (ERROR_CODES as readonly string[]).includes(value);
}

export function domainError(
  code: ErrorCode,
  message: string,
  requestId = "local",
  extra: Partial<DomainError> = {},
): DomainError {
  return { code, message, retryable: false, request_id: requestId, ...extra };
}

export function ok<T>(data: T): ActionResponse<T> {
  return { ok: true, data };
}

export function fail<T = never>(error: DomainError): ActionResponse<T> {
  return { ok: false, error };
}

let requestSeq = 0;

export function newRequest(actionId: ActionId, params: unknown, idempotencyKey?: string): ActionRequest {
  requestSeq += 1;
  const request: ActionRequest = {
    action_id: actionId,
    request_id: `ui-${Date.now().toString(36)}-${requestSeq}`,
    schema_version: 1,
    params,
  };
  if (idempotencyKey) request.idempotency_key = idempotencyKey;
  return request;
}

export function newIdempotencyKey(scope: string): string {
  const random = globalThis.crypto?.randomUUID?.() ?? Math.random().toString(36).slice(2);
  return `${scope}:${random}`;
}

/** User-facing message for an error; never echoes server internals. */
export function describeError(error: DomainError): string {
  switch (error.code) {
    case "UNAUTHENTICATED":
      return "登录已失效，请重新登录";
    case "FORBIDDEN":
      return "没有权限执行该操作";
    case "VALIDATION":
      return "输入有误，请检查后重试";
    case "CONFLICT":
      return "数据已变化，请刷新后重试";
    case "RATE_LIMITED":
      return "操作过于频繁，请稍后再试";
    case "REQUIRES_CONFIRMATION":
      return "需要再次确认";
    case "DEPENDENCY_UNAVAILABLE":
      return "依赖服务暂不可用";
    case "NOT_IMPLEMENTED":
      return "该能力尚未接入";
    case "OFFLINE":
      return "网络已断开";
    case "CANCELLED":
      return "操作已取消";
    case "NOT_FOUND":
      return "文件不存在或句柄已失效，请重新打开";
    case "IO_ERROR":
      return "文件读写失败，请重试";
    case "INTERNAL":
      return "内部错误，请稍后重试";
    default:
      // 业务域码（如 TRANSLATION_*）的静态中文文案由桥 error.message 提供；
      // 未知码兜底也不回显内部细节。
      return error.message || "操作失败，请稍后重试";
  }
}
