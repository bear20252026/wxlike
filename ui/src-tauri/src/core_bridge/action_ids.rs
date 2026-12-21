// 由 scripts/gen-contract.py 从单一源生成，勿手改；改单一源后重跑本脚本。

/// bridge 面（桌面 core_bridge dispatch）全部 action id；cmd 面（CLI/MCP）见 wxlike_cmd::CATALOG（tools/codegen 生成的 generated.rs）。
pub const ALL_ACTION_IDS: &[&str] = &[
    "app.connection.reconnect", "app.connection.status", "app.connection.watermark.clear", "app.info",
    "app.server.config.get", "app.server.config.set", "app.update.check", "backup.create",
    "backup.import", "backup.verify", "call.accept", "call.camera",
    "call.cancel", "call.end", "call.hand", "call.invite",
    "call.join", "call.kick", "call.leave", "call.live.leave",
    "call.live.stop", "call.live.watch", "call.lock", "call.mute",
    "call.mute_all", "call.record", "call.records.list", "call.reject",
    "call.session.state", "call.signal.post", "call.signal.take", "call.start",
    "call.state", "call.track.list", "call.track.mute", "call.track.switch",
    "card.create", "card.render", "card.request_friend", "card.resolve",
    "card.revoke_all", "card.rotate", "card.save", "card.share",
    "channel.comment", "channel.comment.delete", "channel.comments", "channel.delete",
    "channel.detail", "channel.feed", "channel.follow", "channel.like",
    "channel.play", "channel.publish", "channel.report", "channel.review",
    "channel.unfollow", "channel.unlike", "commerce.balance.get", "commerce.card.bind",
    "commerce.card.list", "commerce.card.unbind", "commerce.entitlement.barcode", "commerce.entitlement.claim",
    "commerce.entitlement.get", "commerce.entitlement.issue", "commerce.entitlement.redeem", "commerce.entitlement.rule.publish",
    "commerce.entitlement.token", "commerce.order.cancel", "commerce.order.create", "commerce.order.fulfil",
    "commerce.order.get", "commerce.order.pay", "commerce.order.payment", "commerce.payment.create",
    "commerce.payment.get", "commerce.payment.pay", "commerce.payment.qr.pay", "commerce.payment.refresh",
    "commerce.reconcile.list", "commerce.reconcile.resolve", "commerce.reconcile.run", "commerce.redpacket.claim",
    "commerce.redpacket.create", "commerce.redpacket.expire", "commerce.redpacket.get", "commerce.refund.create",
    "commerce.refund.refresh", "commerce.statement.page", "commerce.topup.confirm", "commerce.topup.create",
    "commerce.topup.get", "commerce.transfer.accept", "commerce.transfer.create", "commerce.transfer.expire",
    "commerce.transfer.get", "commerce.transfer.prepare", "commerce.transfer.reject", "commerce.withdrawal.create",
    "commerce.withdrawal.get", "commerce.withdrawal.refresh", "device.list", "device.revoke",
    "device.verify", "discover.order_create", "discover.order_get", "discover.order_refund",
    "discover.orders", "discover.quote", "discover.services", "favorite.add",
    "favorite.delete", "favorite.get", "favorite.list", "favorite.message.add",
    "favorite.object.add", "favorite.one", "favorite.remove", "favorite.reorder",
    "favorite.search", "favorite.update", "file.list", "file.remove",
    "file.rename", "file.share", "identity.account.delete", "identity.account.job.cancel",
    "identity.account.jobs", "identity.device.list", "identity.device.revoke", "identity.export.request",
    "identity.export.status", "identity.login", "identity.login.challenge", "identity.login.methods",
    "identity.login.verify", "identity.logout", "identity.preferences.patch", "identity.qr_login.approve",
    "identity.qr_login.bind", "identity.qr_login.cancel", "identity.qr_login.create", "identity.qr_login.exchange",
    "identity.qr_login.poll", "identity.qr_login.refresh", "identity.qr_login.reject", "identity.qr_login.scan",
    "identity.qr_login.switch_account", "identity.refresh", "identity.session.list", "identity.session.login",
    "identity.session.logout", "identity.session.projection", "identity.session.register", "identity.session.restore",
    "identity.session.revoke", "live.danmaku", "live.join", "live.leave",
    "live.start", "live.state", "live.stop", "live.watch",
    "location.geo.block", "location.geo.nearby", "location.geo.opt_in", "location.geo.publish",
    "location.geo.report", "location.geo.revoke", "location.match.cancel", "location.match.confirm",
    "location.match.join", "location.match.start", "location.navigate", "location.poi.search",
    "location.share.join", "location.share.latest", "location.share.leave", "location.share.start",
    "location.share.stop", "location.share.update", "media.blob.get", "media.upload.begin",
    "media.upload.cancel", "media.upload.complete", "media.upload.part", "messaging.conversation.ensure",
    "messaging.conversation.mute", "messaging.conversation.pin", "messaging.conversation.read_all", "messaging.conversations.list",
    "messaging.draft.clear", "messaging.draft.get", "messaging.draft.save", "messaging.forward",
    "messaging.history.clear", "messaging.history.jump", "messaging.history.page", "messaging.history.purge",
    "messaging.history.retention.get", "messaging.history.retention.set", "messaging.history.search", "messaging.history.stats",
    "messaging.messages.page", "messaging.read", "messaging.recall", "messaging.retry",
    "messaging.send", "messaging.session.archive", "messaging.session.batch", "messaging.session.delete_everywhere",
    "messaging.session.delete_local", "messaging.session.list", "messaging.session.mark_read", "messaging.session.mark_unread",
    "messaging.session.mute", "messaging.session.pin", "messaging.session.recover_window", "messaging.session.restore",
    "mini.catalog.favorite", "mini.catalog.install", "mini.catalog.recent", "mini.catalog.recommend",
    "mini.catalog.search", "mini.catalog.uninstall", "mini.catalog.upgrade", "mini.grant",
    "mini.grants", "mini.host.launch", "mini.host.pause", "mini.host.request",
    "mini.host.resume", "mini.host.status", "mini.host.terminate", "mini.list",
    "mini.release.install", "mini.release.rollback", "mini.release.update", "mini.release.verify",
    "mini.releases", "mini.revoke", "mini.uninstall", "moment.album",
    "moment.comment", "moment.comment.delete", "moment.comment.remove", "moment.delete",
    "moment.detail", "moment.draft.delete", "moment.draft.list", "moment.draft.save",
    "moment.feed", "moment.like", "moment.media_url", "moment.publish",
    "moment.remove", "moment.report", "moment.unlike", "note.autosave",
    "note.create", "note.delete", "note.get", "note.list",
    "note.update", "note.versions", "notification.list", "notification.read",
    "ocr.speech.transcribe", "ocr.vision.consent.grant", "ocr.vision.consent.revoke", "ocr.vision.data.delete",
    "ocr.vision.identify", "ocr.vision.ocr", "official.article.create", "official.article.delete",
    "official.article.get", "official.article.react", "official.article.read", "official.article.update",
    "official.publisher.articles", "official.publisher.create", "official.publisher.follow", "official.publisher.get",
    "official.publisher.list", "official.publisher.unfollow", "official.publisher.unread", "platform.autostart.get",
    "platform.autostart.set", "platform.clipboard.write", "platform.file.close", "platform.file.open",
    "platform.file.pick", "platform.file.read_chunk", "platform.file.save", "platform.notification.permission",
    "platform.notification.request", "platform.notification.show", "platform.secrets.delete", "platform.secrets.get",
    "platform.secrets.set", "platform.shortcut.register", "platform.shortcut.unregister", "platform.tray.set_badge",
    "platform.window.close", "platform.window.fullscreen", "platform.window.minimize", "platform.window.toggle_maximize",
    "preferences.get", "preferences.set", "qr.render", "qr.scan.approve_payment",
    "qr.scan.confirm_external", "qr.scan.decode", "relations.block", "relations.common_groups",
    "relations.group.announcement.get", "relations.group.announcement.set", "relations.group.kick", "relations.group.member.add",
    "relations.group.member.remove", "relations.group.members", "relations.group.qr.get", "relations.group.remark.set",
    "relations.group.settings.get", "relations.group.settings.set", "relations.list", "relations.note.set",
    "relations.profile", "relations.request.accept", "relations.request.decline", "relations.request.send",
    "relations.requests.incoming", "relations.star.set", "relations.tag.set", "report.create",
    "rtc.device.list", "rtc.device.select", "rtc.e2ee.key.rotate", "rtc.e2ee.status",
    "rtc.recording.consent", "rtc.recording.request", "rtc.recording.stop", "rtc.turn.credentials",
    "search.content", "search.query", "search.trends", "secret.message.burn",
    "secret.message.tick", "secret.policy.get", "secret.session.agree", "secret.session.disable",
    "secret.session.enable", "secret.session.exit_clear", "secret.session.status", "secrets.lock",
    "secrets.migrate", "secrets.status", "security.device.verify", "security.keys.claim",
    "security.keys.list", "security.keys.publish", "security.keys.rotate", "security.lock",
    "security.privacy.evaluate", "security.unlock", "services.catalog.get", "services.catalog.list",
    "services.games.external_link", "services.games.launch", "services.games.list", "services.games.purchase",
    "services.games.save.delete", "services.games.save.read", "services.games.save.write", "services.order.cancel",
    "services.order.create", "services.order.fulfill", "services.order.get", "services.order.list",
    "services.order.query", "services.order.refund", "services.quote.create", "services.quote.get",
    "services.reservations.cancel", "services.reservations.confirm", "services.reservations.hold", "services.reservations.profile.delete",
    "services.reservations.profile.open", "services.reservations.profile.seal", "services.reservations.search", "services.retail.cart.add",
    "services.retail.cart.remove", "services.retail.checkout", "services.retail.search", "services.utilities.bill_lookup",
    "services.utilities.donate", "services.utilities.pay_bill", "status.background.get", "status.background.save",
    "status.clear", "status.detail", "status.list", "status.react",
    "status.set", "status.sweep", "sticker.delete", "sticker.install",
    "sticker.list", "sticker.order", "sticker.pack.create", "sticker.pack.delete",
    "sticker.pack.get", "sticker.pack.list", "sticker.packs", "sticker.send",
    "sticker.uninstall", "storage.cache.clear", "storage.location", "storage.status",
    "sync.range.get", "sync.range.set", "translate.consent.grant", "translate.consent.revoke",
    "translate.data.delete", "translate.local.cancel", "translate.local.consent.grant", "translate.local.consent.revoke",
    "translate.local.consent.status", "translate.local.mode.get", "translate.local.mode.set", "translate.local.text",
    "translate.text", "video.feed", "video.meta", "video.stats",
    "video.view", "wallet.balance.get", "wallet.ledger.page", "wallet.redpacket.claim",
    "wallet.redpacket.create", "wallet.redpacket.get", "wallet.redpacket.list", "wallet.transfer",
];

/// 每个 action 的字符串常量，供 dispatch 臂引用（语义不变，仅去手抄字面量）。
pub const ACTION_APP_CONNECTION_RECONNECT: &str = "app.connection.reconnect";
pub const ACTION_APP_CONNECTION_STATUS: &str = "app.connection.status";
pub const ACTION_APP_CONNECTION_WATERMARK_CLEAR: &str = "app.connection.watermark.clear";
pub const ACTION_APP_INFO: &str = "app.info";
pub const ACTION_APP_SERVER_CONFIG_GET: &str = "app.server.config.get";
pub const ACTION_APP_SERVER_CONFIG_SET: &str = "app.server.config.set";
pub const ACTION_APP_UPDATE_CHECK: &str = "app.update.check";
pub const ACTION_BACKUP_CREATE: &str = "backup.create";
pub const ACTION_BACKUP_IMPORT: &str = "backup.import";
pub const ACTION_BACKUP_VERIFY: &str = "backup.verify";
pub const ACTION_CALL_ACCEPT: &str = "call.accept";
pub const ACTION_CALL_CAMERA: &str = "call.camera";
pub const ACTION_CALL_CANCEL: &str = "call.cancel";
pub const ACTION_CALL_END: &str = "call.end";
pub const ACTION_CALL_HAND: &str = "call.hand";
pub const ACTION_CALL_INVITE: &str = "call.invite";
pub const ACTION_CALL_JOIN: &str = "call.join";
pub const ACTION_CALL_KICK: &str = "call.kick";
pub const ACTION_CALL_LEAVE: &str = "call.leave";
pub const ACTION_CALL_LIVE_LEAVE: &str = "call.live.leave";
pub const ACTION_CALL_LIVE_STOP: &str = "call.live.stop";
pub const ACTION_CALL_LIVE_WATCH: &str = "call.live.watch";
pub const ACTION_CALL_LOCK: &str = "call.lock";
pub const ACTION_CALL_MUTE: &str = "call.mute";
pub const ACTION_CALL_MUTE_ALL: &str = "call.mute_all";
pub const ACTION_CALL_RECORD: &str = "call.record";
pub const ACTION_CALL_RECORDS_LIST: &str = "call.records.list";
pub const ACTION_CALL_REJECT: &str = "call.reject";
pub const ACTION_CALL_SESSION_STATE: &str = "call.session.state";
pub const ACTION_CALL_SIGNAL_POST: &str = "call.signal.post";
pub const ACTION_CALL_SIGNAL_TAKE: &str = "call.signal.take";
pub const ACTION_CALL_START: &str = "call.start";
pub const ACTION_CALL_STATE: &str = "call.state";
pub const ACTION_CALL_TRACK_LIST: &str = "call.track.list";
pub const ACTION_CALL_TRACK_MUTE: &str = "call.track.mute";
pub const ACTION_CALL_TRACK_SWITCH: &str = "call.track.switch";
pub const ACTION_CARD_CREATE: &str = "card.create";
pub const ACTION_CARD_RENDER: &str = "card.render";
pub const ACTION_CARD_REQUEST_FRIEND: &str = "card.request_friend";
pub const ACTION_CARD_RESOLVE: &str = "card.resolve";
pub const ACTION_CARD_REVOKE_ALL: &str = "card.revoke_all";
pub const ACTION_CARD_ROTATE: &str = "card.rotate";
pub const ACTION_CARD_SAVE: &str = "card.save";
pub const ACTION_CARD_SHARE: &str = "card.share";
pub const ACTION_CHANNEL_COMMENT: &str = "channel.comment";
pub const ACTION_CHANNEL_COMMENT_DELETE: &str = "channel.comment.delete";
pub const ACTION_CHANNEL_COMMENTS: &str = "channel.comments";
pub const ACTION_CHANNEL_DELETE: &str = "channel.delete";
pub const ACTION_CHANNEL_DETAIL: &str = "channel.detail";
pub const ACTION_CHANNEL_FEED: &str = "channel.feed";
pub const ACTION_CHANNEL_FOLLOW: &str = "channel.follow";
pub const ACTION_CHANNEL_LIKE: &str = "channel.like";
pub const ACTION_CHANNEL_PLAY: &str = "channel.play";
pub const ACTION_CHANNEL_PUBLISH: &str = "channel.publish";
pub const ACTION_CHANNEL_REPORT: &str = "channel.report";
pub const ACTION_CHANNEL_REVIEW: &str = "channel.review";
pub const ACTION_CHANNEL_UNFOLLOW: &str = "channel.unfollow";
pub const ACTION_CHANNEL_UNLIKE: &str = "channel.unlike";
pub const ACTION_COMMERCE_BALANCE_GET: &str = "commerce.balance.get";
pub const ACTION_COMMERCE_CARD_BIND: &str = "commerce.card.bind";
pub const ACTION_COMMERCE_CARD_LIST: &str = "commerce.card.list";
pub const ACTION_COMMERCE_CARD_UNBIND: &str = "commerce.card.unbind";
pub const ACTION_COMMERCE_ENTITLEMENT_BARCODE: &str = "commerce.entitlement.barcode";
pub const ACTION_COMMERCE_ENTITLEMENT_CLAIM: &str = "commerce.entitlement.claim";
pub const ACTION_COMMERCE_ENTITLEMENT_GET: &str = "commerce.entitlement.get";
pub const ACTION_COMMERCE_ENTITLEMENT_ISSUE: &str = "commerce.entitlement.issue";
pub const ACTION_COMMERCE_ENTITLEMENT_REDEEM: &str = "commerce.entitlement.redeem";
pub const ACTION_COMMERCE_ENTITLEMENT_RULE_PUBLISH: &str = "commerce.entitlement.rule.publish";
pub const ACTION_COMMERCE_ENTITLEMENT_TOKEN: &str = "commerce.entitlement.token";
pub const ACTION_COMMERCE_ORDER_CANCEL: &str = "commerce.order.cancel";
pub const ACTION_COMMERCE_ORDER_CREATE: &str = "commerce.order.create";
pub const ACTION_COMMERCE_ORDER_FULFIL: &str = "commerce.order.fulfil";
pub const ACTION_COMMERCE_ORDER_GET: &str = "commerce.order.get";
pub const ACTION_COMMERCE_ORDER_PAY: &str = "commerce.order.pay";
pub const ACTION_COMMERCE_ORDER_PAYMENT: &str = "commerce.order.payment";
pub const ACTION_COMMERCE_PAYMENT_CREATE: &str = "commerce.payment.create";
pub const ACTION_COMMERCE_PAYMENT_GET: &str = "commerce.payment.get";
pub const ACTION_COMMERCE_PAYMENT_PAY: &str = "commerce.payment.pay";
pub const ACTION_COMMERCE_PAYMENT_QR_PAY: &str = "commerce.payment.qr.pay";
pub const ACTION_COMMERCE_PAYMENT_REFRESH: &str = "commerce.payment.refresh";
pub const ACTION_COMMERCE_RECONCILE_LIST: &str = "commerce.reconcile.list";
pub const ACTION_COMMERCE_RECONCILE_RESOLVE: &str = "commerce.reconcile.resolve";
pub const ACTION_COMMERCE_RECONCILE_RUN: &str = "commerce.reconcile.run";
pub const ACTION_COMMERCE_REDPACKET_CLAIM: &str = "commerce.redpacket.claim";
pub const ACTION_COMMERCE_REDPACKET_CREATE: &str = "commerce.redpacket.create";
pub const ACTION_COMMERCE_REDPACKET_EXPIRE: &str = "commerce.redpacket.expire";
pub const ACTION_COMMERCE_REDPACKET_GET: &str = "commerce.redpacket.get";
pub const ACTION_COMMERCE_REFUND_CREATE: &str = "commerce.refund.create";
pub const ACTION_COMMERCE_REFUND_REFRESH: &str = "commerce.refund.refresh";
pub const ACTION_COMMERCE_STATEMENT_PAGE: &str = "commerce.statement.page";
pub const ACTION_COMMERCE_TOPUP_CONFIRM: &str = "commerce.topup.confirm";
pub const ACTION_COMMERCE_TOPUP_CREATE: &str = "commerce.topup.create";
pub const ACTION_COMMERCE_TOPUP_GET: &str = "commerce.topup.get";
pub const ACTION_COMMERCE_TRANSFER_ACCEPT: &str = "commerce.transfer.accept";
pub const ACTION_COMMERCE_TRANSFER_CREATE: &str = "commerce.transfer.create";
pub const ACTION_COMMERCE_TRANSFER_EXPIRE: &str = "commerce.transfer.expire";
pub const ACTION_COMMERCE_TRANSFER_GET: &str = "commerce.transfer.get";
pub const ACTION_COMMERCE_TRANSFER_PREPARE: &str = "commerce.transfer.prepare";
pub const ACTION_COMMERCE_TRANSFER_REJECT: &str = "commerce.transfer.reject";
pub const ACTION_COMMERCE_WITHDRAWAL_CREATE: &str = "commerce.withdrawal.create";
pub const ACTION_COMMERCE_WITHDRAWAL_GET: &str = "commerce.withdrawal.get";
pub const ACTION_COMMERCE_WITHDRAWAL_REFRESH: &str = "commerce.withdrawal.refresh";
pub const ACTION_DEVICE_LIST: &str = "device.list";
pub const ACTION_DEVICE_REVOKE: &str = "device.revoke";
pub const ACTION_DEVICE_VERIFY: &str = "device.verify";
pub const ACTION_DISCOVER_ORDER_CREATE: &str = "discover.order_create";
pub const ACTION_DISCOVER_ORDER_GET: &str = "discover.order_get";
pub const ACTION_DISCOVER_ORDER_REFUND: &str = "discover.order_refund";
pub const ACTION_DISCOVER_ORDERS: &str = "discover.orders";
pub const ACTION_DISCOVER_QUOTE: &str = "discover.quote";
pub const ACTION_DISCOVER_SERVICES: &str = "discover.services";
pub const ACTION_FAVORITE_ADD: &str = "favorite.add";
pub const ACTION_FAVORITE_DELETE: &str = "favorite.delete";
pub const ACTION_FAVORITE_GET: &str = "favorite.get";
pub const ACTION_FAVORITE_LIST: &str = "favorite.list";
pub const ACTION_FAVORITE_MESSAGE_ADD: &str = "favorite.message.add";
pub const ACTION_FAVORITE_OBJECT_ADD: &str = "favorite.object.add";
pub const ACTION_FAVORITE_ONE: &str = "favorite.one";
pub const ACTION_FAVORITE_REMOVE: &str = "favorite.remove";
pub const ACTION_FAVORITE_REORDER: &str = "favorite.reorder";
pub const ACTION_FAVORITE_SEARCH: &str = "favorite.search";
pub const ACTION_FAVORITE_UPDATE: &str = "favorite.update";
pub const ACTION_FILE_LIST: &str = "file.list";
pub const ACTION_FILE_REMOVE: &str = "file.remove";
pub const ACTION_FILE_RENAME: &str = "file.rename";
pub const ACTION_FILE_SHARE: &str = "file.share";
pub const ACTION_IDENTITY_ACCOUNT_DELETE: &str = "identity.account.delete";
pub const ACTION_IDENTITY_ACCOUNT_JOB_CANCEL: &str = "identity.account.job.cancel";
pub const ACTION_IDENTITY_ACCOUNT_JOBS: &str = "identity.account.jobs";
pub const ACTION_IDENTITY_DEVICE_LIST: &str = "identity.device.list";
pub const ACTION_IDENTITY_DEVICE_REVOKE: &str = "identity.device.revoke";
pub const ACTION_IDENTITY_EXPORT_REQUEST: &str = "identity.export.request";
pub const ACTION_IDENTITY_EXPORT_STATUS: &str = "identity.export.status";
pub const ACTION_IDENTITY_LOGIN: &str = "identity.login";
pub const ACTION_IDENTITY_LOGIN_CHALLENGE: &str = "identity.login.challenge";
pub const ACTION_IDENTITY_LOGIN_METHODS: &str = "identity.login.methods";
pub const ACTION_IDENTITY_LOGIN_VERIFY: &str = "identity.login.verify";
pub const ACTION_IDENTITY_LOGOUT: &str = "identity.logout";
pub const ACTION_IDENTITY_PREFERENCES_PATCH: &str = "identity.preferences.patch";
pub const ACTION_IDENTITY_QR_LOGIN_APPROVE: &str = "identity.qr_login.approve";
pub const ACTION_IDENTITY_QR_LOGIN_BIND: &str = "identity.qr_login.bind";
pub const ACTION_IDENTITY_QR_LOGIN_CANCEL: &str = "identity.qr_login.cancel";
pub const ACTION_IDENTITY_QR_LOGIN_CREATE: &str = "identity.qr_login.create";
pub const ACTION_IDENTITY_QR_LOGIN_EXCHANGE: &str = "identity.qr_login.exchange";
pub const ACTION_IDENTITY_QR_LOGIN_POLL: &str = "identity.qr_login.poll";
pub const ACTION_IDENTITY_QR_LOGIN_REFRESH: &str = "identity.qr_login.refresh";
pub const ACTION_IDENTITY_QR_LOGIN_REJECT: &str = "identity.qr_login.reject";
pub const ACTION_IDENTITY_QR_LOGIN_SCAN: &str = "identity.qr_login.scan";
pub const ACTION_IDENTITY_QR_LOGIN_SWITCH_ACCOUNT: &str = "identity.qr_login.switch_account";
pub const ACTION_IDENTITY_REFRESH: &str = "identity.refresh";
pub const ACTION_IDENTITY_SESSION_LIST: &str = "identity.session.list";
pub const ACTION_IDENTITY_SESSION_LOGIN: &str = "identity.session.login";
pub const ACTION_IDENTITY_SESSION_LOGOUT: &str = "identity.session.logout";
pub const ACTION_IDENTITY_SESSION_PROJECTION: &str = "identity.session.projection";
pub const ACTION_IDENTITY_SESSION_REGISTER: &str = "identity.session.register";
pub const ACTION_IDENTITY_SESSION_RESTORE: &str = "identity.session.restore";
pub const ACTION_IDENTITY_SESSION_REVOKE: &str = "identity.session.revoke";
pub const ACTION_LIVE_DANMAKU: &str = "live.danmaku";
pub const ACTION_LIVE_JOIN: &str = "live.join";
pub const ACTION_LIVE_LEAVE: &str = "live.leave";
pub const ACTION_LIVE_START: &str = "live.start";
pub const ACTION_LIVE_STATE: &str = "live.state";
pub const ACTION_LIVE_STOP: &str = "live.stop";
pub const ACTION_LIVE_WATCH: &str = "live.watch";
pub const ACTION_LOCATION_GEO_BLOCK: &str = "location.geo.block";
pub const ACTION_LOCATION_GEO_NEARBY: &str = "location.geo.nearby";
pub const ACTION_LOCATION_GEO_OPT_IN: &str = "location.geo.opt_in";
pub const ACTION_LOCATION_GEO_PUBLISH: &str = "location.geo.publish";
pub const ACTION_LOCATION_GEO_REPORT: &str = "location.geo.report";
pub const ACTION_LOCATION_GEO_REVOKE: &str = "location.geo.revoke";
pub const ACTION_LOCATION_MATCH_CANCEL: &str = "location.match.cancel";
pub const ACTION_LOCATION_MATCH_CONFIRM: &str = "location.match.confirm";
pub const ACTION_LOCATION_MATCH_JOIN: &str = "location.match.join";
pub const ACTION_LOCATION_MATCH_START: &str = "location.match.start";
pub const ACTION_LOCATION_NAVIGATE: &str = "location.navigate";
pub const ACTION_LOCATION_POI_SEARCH: &str = "location.poi.search";
pub const ACTION_LOCATION_SHARE_JOIN: &str = "location.share.join";
pub const ACTION_LOCATION_SHARE_LATEST: &str = "location.share.latest";
pub const ACTION_LOCATION_SHARE_LEAVE: &str = "location.share.leave";
pub const ACTION_LOCATION_SHARE_START: &str = "location.share.start";
pub const ACTION_LOCATION_SHARE_STOP: &str = "location.share.stop";
pub const ACTION_LOCATION_SHARE_UPDATE: &str = "location.share.update";
pub const ACTION_MEDIA_BLOB_GET: &str = "media.blob.get";
pub const ACTION_MEDIA_UPLOAD_BEGIN: &str = "media.upload.begin";
pub const ACTION_MEDIA_UPLOAD_CANCEL: &str = "media.upload.cancel";
pub const ACTION_MEDIA_UPLOAD_COMPLETE: &str = "media.upload.complete";
pub const ACTION_MEDIA_UPLOAD_PART: &str = "media.upload.part";
pub const ACTION_MESSAGING_CONVERSATION_ENSURE: &str = "messaging.conversation.ensure";
pub const ACTION_MESSAGING_CONVERSATION_MUTE: &str = "messaging.conversation.mute";
pub const ACTION_MESSAGING_CONVERSATION_PIN: &str = "messaging.conversation.pin";
pub const ACTION_MESSAGING_CONVERSATION_READ_ALL: &str = "messaging.conversation.read_all";
pub const ACTION_MESSAGING_CONVERSATIONS_LIST: &str = "messaging.conversations.list";
pub const ACTION_MESSAGING_DRAFT_CLEAR: &str = "messaging.draft.clear";
pub const ACTION_MESSAGING_DRAFT_GET: &str = "messaging.draft.get";
pub const ACTION_MESSAGING_DRAFT_SAVE: &str = "messaging.draft.save";
pub const ACTION_MESSAGING_FORWARD: &str = "messaging.forward";
pub const ACTION_MESSAGING_HISTORY_CLEAR: &str = "messaging.history.clear";
pub const ACTION_MESSAGING_HISTORY_JUMP: &str = "messaging.history.jump";
pub const ACTION_MESSAGING_HISTORY_PAGE: &str = "messaging.history.page";
pub const ACTION_MESSAGING_HISTORY_PURGE: &str = "messaging.history.purge";
pub const ACTION_MESSAGING_HISTORY_RETENTION_GET: &str = "messaging.history.retention.get";
pub const ACTION_MESSAGING_HISTORY_RETENTION_SET: &str = "messaging.history.retention.set";
pub const ACTION_MESSAGING_HISTORY_SEARCH: &str = "messaging.history.search";
pub const ACTION_MESSAGING_HISTORY_STATS: &str = "messaging.history.stats";
pub const ACTION_MESSAGING_MESSAGES_PAGE: &str = "messaging.messages.page";
pub const ACTION_MESSAGING_READ: &str = "messaging.read";
pub const ACTION_MESSAGING_RECALL: &str = "messaging.recall";
pub const ACTION_MESSAGING_RETRY: &str = "messaging.retry";
pub const ACTION_MESSAGING_SEND: &str = "messaging.send";
pub const ACTION_MESSAGING_SESSION_ARCHIVE: &str = "messaging.session.archive";
pub const ACTION_MESSAGING_SESSION_BATCH: &str = "messaging.session.batch";
pub const ACTION_MESSAGING_SESSION_DELETE_EVERYWHERE: &str = "messaging.session.delete_everywhere";
pub const ACTION_MESSAGING_SESSION_DELETE_LOCAL: &str = "messaging.session.delete_local";
pub const ACTION_MESSAGING_SESSION_LIST: &str = "messaging.session.list";
pub const ACTION_MESSAGING_SESSION_MARK_READ: &str = "messaging.session.mark_read";
pub const ACTION_MESSAGING_SESSION_MARK_UNREAD: &str = "messaging.session.mark_unread";
pub const ACTION_MESSAGING_SESSION_MUTE: &str = "messaging.session.mute";
pub const ACTION_MESSAGING_SESSION_PIN: &str = "messaging.session.pin";
pub const ACTION_MESSAGING_SESSION_RECOVER_WINDOW: &str = "messaging.session.recover_window";
pub const ACTION_MESSAGING_SESSION_RESTORE: &str = "messaging.session.restore";
pub const ACTION_MINI_CATALOG_FAVORITE: &str = "mini.catalog.favorite";
pub const ACTION_MINI_CATALOG_INSTALL: &str = "mini.catalog.install";
pub const ACTION_MINI_CATALOG_RECENT: &str = "mini.catalog.recent";
pub const ACTION_MINI_CATALOG_RECOMMEND: &str = "mini.catalog.recommend";
pub const ACTION_MINI_CATALOG_SEARCH: &str = "mini.catalog.search";
pub const ACTION_MINI_CATALOG_UNINSTALL: &str = "mini.catalog.uninstall";
pub const ACTION_MINI_CATALOG_UPGRADE: &str = "mini.catalog.upgrade";
pub const ACTION_MINI_GRANT: &str = "mini.grant";
pub const ACTION_MINI_GRANTS: &str = "mini.grants";
pub const ACTION_MINI_HOST_LAUNCH: &str = "mini.host.launch";
pub const ACTION_MINI_HOST_PAUSE: &str = "mini.host.pause";
pub const ACTION_MINI_HOST_REQUEST: &str = "mini.host.request";
pub const ACTION_MINI_HOST_RESUME: &str = "mini.host.resume";
pub const ACTION_MINI_HOST_STATUS: &str = "mini.host.status";
pub const ACTION_MINI_HOST_TERMINATE: &str = "mini.host.terminate";
pub const ACTION_MINI_LIST: &str = "mini.list";
pub const ACTION_MINI_RELEASE_INSTALL: &str = "mini.release.install";
pub const ACTION_MINI_RELEASE_ROLLBACK: &str = "mini.release.rollback";
pub const ACTION_MINI_RELEASE_UPDATE: &str = "mini.release.update";
pub const ACTION_MINI_RELEASE_VERIFY: &str = "mini.release.verify";
pub const ACTION_MINI_RELEASES: &str = "mini.releases";
pub const ACTION_MINI_REVOKE: &str = "mini.revoke";
pub const ACTION_MINI_UNINSTALL: &str = "mini.uninstall";
pub const ACTION_MOMENT_ALBUM: &str = "moment.album";
pub const ACTION_MOMENT_COMMENT: &str = "moment.comment";
pub const ACTION_MOMENT_COMMENT_DELETE: &str = "moment.comment.delete";
pub const ACTION_MOMENT_COMMENT_REMOVE: &str = "moment.comment.remove";
pub const ACTION_MOMENT_DELETE: &str = "moment.delete";
pub const ACTION_MOMENT_DETAIL: &str = "moment.detail";
pub const ACTION_MOMENT_DRAFT_DELETE: &str = "moment.draft.delete";
pub const ACTION_MOMENT_DRAFT_LIST: &str = "moment.draft.list";
pub const ACTION_MOMENT_DRAFT_SAVE: &str = "moment.draft.save";
pub const ACTION_MOMENT_FEED: &str = "moment.feed";
pub const ACTION_MOMENT_LIKE: &str = "moment.like";
pub const ACTION_MOMENT_MEDIA_URL: &str = "moment.media_url";
pub const ACTION_MOMENT_PUBLISH: &str = "moment.publish";
pub const ACTION_MOMENT_REMOVE: &str = "moment.remove";
pub const ACTION_MOMENT_REPORT: &str = "moment.report";
pub const ACTION_MOMENT_UNLIKE: &str = "moment.unlike";
pub const ACTION_NOTE_AUTOSAVE: &str = "note.autosave";
pub const ACTION_NOTE_CREATE: &str = "note.create";
pub const ACTION_NOTE_DELETE: &str = "note.delete";
pub const ACTION_NOTE_GET: &str = "note.get";
pub const ACTION_NOTE_LIST: &str = "note.list";
pub const ACTION_NOTE_UPDATE: &str = "note.update";
pub const ACTION_NOTE_VERSIONS: &str = "note.versions";
pub const ACTION_NOTIFICATION_LIST: &str = "notification.list";
pub const ACTION_NOTIFICATION_READ: &str = "notification.read";
pub const ACTION_OCR_SPEECH_TRANSCRIBE: &str = "ocr.speech.transcribe";
pub const ACTION_OCR_VISION_CONSENT_GRANT: &str = "ocr.vision.consent.grant";
pub const ACTION_OCR_VISION_CONSENT_REVOKE: &str = "ocr.vision.consent.revoke";
pub const ACTION_OCR_VISION_DATA_DELETE: &str = "ocr.vision.data.delete";
pub const ACTION_OCR_VISION_IDENTIFY: &str = "ocr.vision.identify";
pub const ACTION_OCR_VISION_OCR: &str = "ocr.vision.ocr";
pub const ACTION_OFFICIAL_ARTICLE_CREATE: &str = "official.article.create";
pub const ACTION_OFFICIAL_ARTICLE_DELETE: &str = "official.article.delete";
pub const ACTION_OFFICIAL_ARTICLE_GET: &str = "official.article.get";
pub const ACTION_OFFICIAL_ARTICLE_REACT: &str = "official.article.react";
pub const ACTION_OFFICIAL_ARTICLE_READ: &str = "official.article.read";
pub const ACTION_OFFICIAL_ARTICLE_UPDATE: &str = "official.article.update";
pub const ACTION_OFFICIAL_PUBLISHER_ARTICLES: &str = "official.publisher.articles";
pub const ACTION_OFFICIAL_PUBLISHER_CREATE: &str = "official.publisher.create";
pub const ACTION_OFFICIAL_PUBLISHER_FOLLOW: &str = "official.publisher.follow";
pub const ACTION_OFFICIAL_PUBLISHER_GET: &str = "official.publisher.get";
pub const ACTION_OFFICIAL_PUBLISHER_LIST: &str = "official.publisher.list";
pub const ACTION_OFFICIAL_PUBLISHER_UNFOLLOW: &str = "official.publisher.unfollow";
pub const ACTION_OFFICIAL_PUBLISHER_UNREAD: &str = "official.publisher.unread";
pub const ACTION_PLATFORM_AUTOSTART_GET: &str = "platform.autostart.get";
pub const ACTION_PLATFORM_AUTOSTART_SET: &str = "platform.autostart.set";
pub const ACTION_PLATFORM_CLIPBOARD_WRITE: &str = "platform.clipboard.write";
pub const ACTION_PLATFORM_FILE_CLOSE: &str = "platform.file.close";
pub const ACTION_PLATFORM_FILE_OPEN: &str = "platform.file.open";
pub const ACTION_PLATFORM_FILE_PICK: &str = "platform.file.pick";
pub const ACTION_PLATFORM_FILE_READ_CHUNK: &str = "platform.file.read_chunk";
pub const ACTION_PLATFORM_FILE_SAVE: &str = "platform.file.save";
pub const ACTION_PLATFORM_NOTIFICATION_PERMISSION: &str = "platform.notification.permission";
pub const ACTION_PLATFORM_NOTIFICATION_REQUEST: &str = "platform.notification.request";
pub const ACTION_PLATFORM_NOTIFICATION_SHOW: &str = "platform.notification.show";
pub const ACTION_PLATFORM_SECRETS_DELETE: &str = "platform.secrets.delete";
pub const ACTION_PLATFORM_SECRETS_GET: &str = "platform.secrets.get";
pub const ACTION_PLATFORM_SECRETS_SET: &str = "platform.secrets.set";
pub const ACTION_PLATFORM_SHORTCUT_REGISTER: &str = "platform.shortcut.register";
pub const ACTION_PLATFORM_SHORTCUT_UNREGISTER: &str = "platform.shortcut.unregister";
pub const ACTION_PLATFORM_TRAY_SET_BADGE: &str = "platform.tray.set_badge";
pub const ACTION_PLATFORM_WINDOW_CLOSE: &str = "platform.window.close";
pub const ACTION_PLATFORM_WINDOW_FULLSCREEN: &str = "platform.window.fullscreen";
pub const ACTION_PLATFORM_WINDOW_MINIMIZE: &str = "platform.window.minimize";
pub const ACTION_PLATFORM_WINDOW_TOGGLE_MAXIMIZE: &str = "platform.window.toggle_maximize";
pub const ACTION_PREFERENCES_GET: &str = "preferences.get";
pub const ACTION_PREFERENCES_SET: &str = "preferences.set";
pub const ACTION_QR_RENDER: &str = "qr.render";
pub const ACTION_QR_SCAN_APPROVE_PAYMENT: &str = "qr.scan.approve_payment";
pub const ACTION_QR_SCAN_CONFIRM_EXTERNAL: &str = "qr.scan.confirm_external";
pub const ACTION_QR_SCAN_DECODE: &str = "qr.scan.decode";
pub const ACTION_RELATIONS_BLOCK: &str = "relations.block";
pub const ACTION_RELATIONS_COMMON_GROUPS: &str = "relations.common_groups";
pub const ACTION_RELATIONS_GROUP_ANNOUNCEMENT_GET: &str = "relations.group.announcement.get";
pub const ACTION_RELATIONS_GROUP_ANNOUNCEMENT_SET: &str = "relations.group.announcement.set";
pub const ACTION_RELATIONS_GROUP_KICK: &str = "relations.group.kick";
pub const ACTION_RELATIONS_GROUP_MEMBER_ADD: &str = "relations.group.member.add";
pub const ACTION_RELATIONS_GROUP_MEMBER_REMOVE: &str = "relations.group.member.remove";
pub const ACTION_RELATIONS_GROUP_MEMBERS: &str = "relations.group.members";
pub const ACTION_RELATIONS_GROUP_QR_GET: &str = "relations.group.qr.get";
pub const ACTION_RELATIONS_GROUP_REMARK_SET: &str = "relations.group.remark.set";
pub const ACTION_RELATIONS_GROUP_SETTINGS_GET: &str = "relations.group.settings.get";
pub const ACTION_RELATIONS_GROUP_SETTINGS_SET: &str = "relations.group.settings.set";
pub const ACTION_RELATIONS_LIST: &str = "relations.list";
pub const ACTION_RELATIONS_NOTE_SET: &str = "relations.note.set";
pub const ACTION_RELATIONS_PROFILE: &str = "relations.profile";
pub const ACTION_RELATIONS_REQUEST_ACCEPT: &str = "relations.request.accept";
pub const ACTION_RELATIONS_REQUEST_DECLINE: &str = "relations.request.decline";
pub const ACTION_RELATIONS_REQUEST_SEND: &str = "relations.request.send";
pub const ACTION_RELATIONS_REQUESTS_INCOMING: &str = "relations.requests.incoming";
pub const ACTION_RELATIONS_STAR_SET: &str = "relations.star.set";
pub const ACTION_RELATIONS_TAG_SET: &str = "relations.tag.set";
pub const ACTION_REPORT_CREATE: &str = "report.create";
pub const ACTION_RTC_DEVICE_LIST: &str = "rtc.device.list";
pub const ACTION_RTC_DEVICE_SELECT: &str = "rtc.device.select";
pub const ACTION_RTC_E2EE_KEY_ROTATE: &str = "rtc.e2ee.key.rotate";
pub const ACTION_RTC_E2EE_STATUS: &str = "rtc.e2ee.status";
pub const ACTION_RTC_RECORDING_CONSENT: &str = "rtc.recording.consent";
pub const ACTION_RTC_RECORDING_REQUEST: &str = "rtc.recording.request";
pub const ACTION_RTC_RECORDING_STOP: &str = "rtc.recording.stop";
pub const ACTION_RTC_TURN_CREDENTIALS: &str = "rtc.turn.credentials";
pub const ACTION_SEARCH_CONTENT: &str = "search.content";
pub const ACTION_SEARCH_QUERY: &str = "search.query";
pub const ACTION_SEARCH_TRENDS: &str = "search.trends";
pub const ACTION_SECRET_MESSAGE_BURN: &str = "secret.message.burn";
pub const ACTION_SECRET_MESSAGE_TICK: &str = "secret.message.tick";
pub const ACTION_SECRET_POLICY_GET: &str = "secret.policy.get";
pub const ACTION_SECRET_SESSION_AGREE: &str = "secret.session.agree";
pub const ACTION_SECRET_SESSION_DISABLE: &str = "secret.session.disable";
pub const ACTION_SECRET_SESSION_ENABLE: &str = "secret.session.enable";
pub const ACTION_SECRET_SESSION_EXIT_CLEAR: &str = "secret.session.exit_clear";
pub const ACTION_SECRET_SESSION_STATUS: &str = "secret.session.status";
pub const ACTION_SECRETS_LOCK: &str = "secrets.lock";
pub const ACTION_SECRETS_MIGRATE: &str = "secrets.migrate";
pub const ACTION_SECRETS_STATUS: &str = "secrets.status";
pub const ACTION_SECURITY_DEVICE_VERIFY: &str = "security.device.verify";
pub const ACTION_SECURITY_KEYS_CLAIM: &str = "security.keys.claim";
pub const ACTION_SECURITY_KEYS_LIST: &str = "security.keys.list";
pub const ACTION_SECURITY_KEYS_PUBLISH: &str = "security.keys.publish";
pub const ACTION_SECURITY_KEYS_ROTATE: &str = "security.keys.rotate";
pub const ACTION_SECURITY_LOCK: &str = "security.lock";
pub const ACTION_SECURITY_PRIVACY_EVALUATE: &str = "security.privacy.evaluate";
pub const ACTION_SECURITY_UNLOCK: &str = "security.unlock";
pub const ACTION_SERVICES_CATALOG_GET: &str = "services.catalog.get";
pub const ACTION_SERVICES_CATALOG_LIST: &str = "services.catalog.list";
pub const ACTION_SERVICES_GAMES_EXTERNAL_LINK: &str = "services.games.external_link";
pub const ACTION_SERVICES_GAMES_LAUNCH: &str = "services.games.launch";
pub const ACTION_SERVICES_GAMES_LIST: &str = "services.games.list";
pub const ACTION_SERVICES_GAMES_PURCHASE: &str = "services.games.purchase";
pub const ACTION_SERVICES_GAMES_SAVE_DELETE: &str = "services.games.save.delete";
pub const ACTION_SERVICES_GAMES_SAVE_READ: &str = "services.games.save.read";
pub const ACTION_SERVICES_GAMES_SAVE_WRITE: &str = "services.games.save.write";
pub const ACTION_SERVICES_ORDER_CANCEL: &str = "services.order.cancel";
pub const ACTION_SERVICES_ORDER_CREATE: &str = "services.order.create";
pub const ACTION_SERVICES_ORDER_FULFILL: &str = "services.order.fulfill";
pub const ACTION_SERVICES_ORDER_GET: &str = "services.order.get";
pub const ACTION_SERVICES_ORDER_LIST: &str = "services.order.list";
pub const ACTION_SERVICES_ORDER_QUERY: &str = "services.order.query";
pub const ACTION_SERVICES_ORDER_REFUND: &str = "services.order.refund";
pub const ACTION_SERVICES_QUOTE_CREATE: &str = "services.quote.create";
pub const ACTION_SERVICES_QUOTE_GET: &str = "services.quote.get";
pub const ACTION_SERVICES_RESERVATIONS_CANCEL: &str = "services.reservations.cancel";
pub const ACTION_SERVICES_RESERVATIONS_CONFIRM: &str = "services.reservations.confirm";
pub const ACTION_SERVICES_RESERVATIONS_HOLD: &str = "services.reservations.hold";
pub const ACTION_SERVICES_RESERVATIONS_PROFILE_DELETE: &str = "services.reservations.profile.delete";
pub const ACTION_SERVICES_RESERVATIONS_PROFILE_OPEN: &str = "services.reservations.profile.open";
pub const ACTION_SERVICES_RESERVATIONS_PROFILE_SEAL: &str = "services.reservations.profile.seal";
pub const ACTION_SERVICES_RESERVATIONS_SEARCH: &str = "services.reservations.search";
pub const ACTION_SERVICES_RETAIL_CART_ADD: &str = "services.retail.cart.add";
pub const ACTION_SERVICES_RETAIL_CART_REMOVE: &str = "services.retail.cart.remove";
pub const ACTION_SERVICES_RETAIL_CHECKOUT: &str = "services.retail.checkout";
pub const ACTION_SERVICES_RETAIL_SEARCH: &str = "services.retail.search";
pub const ACTION_SERVICES_UTILITIES_BILL_LOOKUP: &str = "services.utilities.bill_lookup";
pub const ACTION_SERVICES_UTILITIES_DONATE: &str = "services.utilities.donate";
pub const ACTION_SERVICES_UTILITIES_PAY_BILL: &str = "services.utilities.pay_bill";
pub const ACTION_STATUS_BACKGROUND_GET: &str = "status.background.get";
pub const ACTION_STATUS_BACKGROUND_SAVE: &str = "status.background.save";
pub const ACTION_STATUS_CLEAR: &str = "status.clear";
pub const ACTION_STATUS_DETAIL: &str = "status.detail";
pub const ACTION_STATUS_LIST: &str = "status.list";
pub const ACTION_STATUS_REACT: &str = "status.react";
pub const ACTION_STATUS_SET: &str = "status.set";
pub const ACTION_STATUS_SWEEP: &str = "status.sweep";
pub const ACTION_STICKER_DELETE: &str = "sticker.delete";
pub const ACTION_STICKER_INSTALL: &str = "sticker.install";
pub const ACTION_STICKER_LIST: &str = "sticker.list";
pub const ACTION_STICKER_ORDER: &str = "sticker.order";
pub const ACTION_STICKER_PACK_CREATE: &str = "sticker.pack.create";
pub const ACTION_STICKER_PACK_DELETE: &str = "sticker.pack.delete";
pub const ACTION_STICKER_PACK_GET: &str = "sticker.pack.get";
pub const ACTION_STICKER_PACK_LIST: &str = "sticker.pack.list";
pub const ACTION_STICKER_PACKS: &str = "sticker.packs";
pub const ACTION_STICKER_SEND: &str = "sticker.send";
pub const ACTION_STICKER_UNINSTALL: &str = "sticker.uninstall";
pub const ACTION_STORAGE_CACHE_CLEAR: &str = "storage.cache.clear";
pub const ACTION_STORAGE_LOCATION: &str = "storage.location";
pub const ACTION_STORAGE_STATUS: &str = "storage.status";
pub const ACTION_SYNC_RANGE_GET: &str = "sync.range.get";
pub const ACTION_SYNC_RANGE_SET: &str = "sync.range.set";
pub const ACTION_TRANSLATE_CONSENT_GRANT: &str = "translate.consent.grant";
pub const ACTION_TRANSLATE_CONSENT_REVOKE: &str = "translate.consent.revoke";
pub const ACTION_TRANSLATE_DATA_DELETE: &str = "translate.data.delete";
pub const ACTION_TRANSLATE_LOCAL_CANCEL: &str = "translate.local.cancel";
pub const ACTION_TRANSLATE_LOCAL_CONSENT_GRANT: &str = "translate.local.consent.grant";
pub const ACTION_TRANSLATE_LOCAL_CONSENT_REVOKE: &str = "translate.local.consent.revoke";
pub const ACTION_TRANSLATE_LOCAL_CONSENT_STATUS: &str = "translate.local.consent.status";
pub const ACTION_TRANSLATE_LOCAL_MODE_GET: &str = "translate.local.mode.get";
pub const ACTION_TRANSLATE_LOCAL_MODE_SET: &str = "translate.local.mode.set";
pub const ACTION_TRANSLATE_LOCAL_TEXT: &str = "translate.local.text";
pub const ACTION_TRANSLATE_TEXT: &str = "translate.text";
pub const ACTION_VIDEO_FEED: &str = "video.feed";
pub const ACTION_VIDEO_META: &str = "video.meta";
pub const ACTION_VIDEO_STATS: &str = "video.stats";
pub const ACTION_VIDEO_VIEW: &str = "video.view";
pub const ACTION_WALLET_BALANCE_GET: &str = "wallet.balance.get";
pub const ACTION_WALLET_LEDGER_PAGE: &str = "wallet.ledger.page";
pub const ACTION_WALLET_REDPACKET_CLAIM: &str = "wallet.redpacket.claim";
pub const ACTION_WALLET_REDPACKET_CREATE: &str = "wallet.redpacket.create";
pub const ACTION_WALLET_REDPACKET_GET: &str = "wallet.redpacket.get";
pub const ACTION_WALLET_REDPACKET_LIST: &str = "wallet.redpacket.list";
pub const ACTION_WALLET_TRANSFER: &str = "wallet.transfer";
