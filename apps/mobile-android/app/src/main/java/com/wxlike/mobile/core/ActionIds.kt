package com.wxlike.mobile.core

/**
 * 本壳实际会通过 `CoreHandle.dispatch` 发送的 action id 常量。
 *
 * 事实来源（HEAD 59babb4，只读核对，**勿凭记忆增删**）：
 *  - `crates/cmd/src/catalog` 下的 `*.rs`：CATALOG 51 条，id 形如 `domain.verb`；
 *  - `crates/client-core/src/runtime/router.rs`：ROUTES（单端点）/ COMPOSITE（核心内拼装）。
 *
 * 路由链路：`CoreHandle.dispatch` → `NativeCore.dispatch` → `Session.dispatch`
 * → 先 `catalog_spec(action_id)`，**只接受 cmd CATALOG 登记的 id**，否则回
 * `未登记的命令` 错误帧。因此 identity / qr / outbox / live / media.blob 等
 * 不在 CATALOG 的能力无法走 dispatch，统一在 [CoreCapabilities] 标为缺口。
 */
object CoreActions {
    // 会话
    const val CONV_LIST = "conv.list"          // COMPOSITE：/api/me + groups + friends + 未读
    const val CONV_HISTORY = "conv.history"     // ROUTE GET /api/history/{conv}
    const val CONV_UNREAD = "conv.unread"      // ROUTE
    const val CONV_ACK = "conv.ack"             // COMPOSITE：POST /api/conv/{conv}/read

    // 消息
    const val MSG_SEND = "msg.send"            // ROUTE POST /api/conv/{conv}/send（写，需幂等键）

    // 自查
    const val ME_INFO = "me.info"               // ROUTE GET /api/me

    // 媒体分片上传（cmd catalog 有声明；但 client-core router 现状见 CoreCapabilities）
    const val MEDIA_UPLOAD_START = "media.upload.start"       // ROUTE POST /api/v1/uploads
    const val MEDIA_UPLOAD_PART = "media.upload.part"         // 仅 cmd 声明，client-core 未路由
    const val MEDIA_UPLOAD_COMPLETE = "media.upload.complete" // ROUTE POST .../complete
    const val MEDIA_UPLOAD_GET = "media.upload.get"           // ROUTE GET /api/v1/uploads/{id}
}

/**
 * **CoreHandle 通用 dispatch 通道**的能力缺口清单（注意分层，勿与 WxlikeClient 混淆）。
 *
 * 下列能力在 `CoreHandle.dispatch`（走 cmd CATALOG + client-core router）这条通道上
 * 不可达；但 MVP 界面**已经通过 [WxlikeCore] → `WxlikeClient` 的类型化方法覆盖**
 * （短信/QR、outbox、媒体字节、分片上传、liveInfo 等），因此 UI 并不走
 * `CoreFailure.NotImplemented`。这里保留清单的目的是：
 *  1. 记录"若未来要让这些能力也走 CoreHandle 通用 JSON 通道"需要在 `crates/ffi`
 *     （或 client-core Session 路由）补什么；本轮约束不改 `crates`，只在此点名。
 *  2. 明确 CoreHandle 与 WxlikeClient 是两个独立对象、两套存储；CoreHandle 经
 *     set_token/clear_token 接收壳侧恢复的 token（0.6.0 Task 5 已接通），但登录/凭据
 *     生命周期仍以 WxlikeClient 类型化层为准。
 *
 * 真正在 WxlikeClient 层也缺失的能力，会在 README「未验证/缺口」单独列出，不在这里冒充已覆盖。
 */
object CoreCapabilities {
    /** 短信验证码登录：CoreHandle 无 identity.login.challenge/verify/resend 导出。 */
    const val MISSING_SMS_LOGIN =
        "CoreHandle.identityLoginChallenge/Verify/Resend（或在 client-core Session 路由登记 identity.login.*）"

    /** 扫码登录：CoreHandle 无 qr.login.create/bind/poll/exchange 等导出。 */
    const val MISSING_QR_LOGIN =
        "CoreHandle.qrLoginCreate/Bind/Scan/Approve/Reject/Poll/Exchange（或路由 qr.login.*）"

    /**
     * 登录态/token 注入（0.6.0 Task 5 已接通，0.6.1 补齐静默续期与 gateway 就绪防线，非缺失项）：
     * CoreHandle.set_token/clear_token 已在 crates/ffi/src/core_handle.rs 导出（#[uniffi::export] impl CoreHandle）。
     * 真实注入点 = [com.wxlike.mobile.core.CoreGateway.setToken]（core/CoreGateway.kt），
     * 由 com.wxlike.mobile.core.session.SessionRestoreCoordinator 在冷启动从 AndroidKeyStore
     * 解密会话后调用；退出登录走 CoreGateway.clearToken。注意 open_with_secrets 仍只读
     * base_url/data_dir 与 cache-key，**不读登录 token**，token 必须在 open 成功后单独注入。
     *
     * 0.6.1 两项闭环：
     *  1. 静默续期：access 过期（401/EXPIRED）由
     *     com.wxlike.mobile.core.session.SessionRefreshCoordinator 用加密存储里的 refresh_token
     *     调 POST /api/auth/refresh（单飞，并发 401 只刷一次），新 access 回灌内存与
     *     CoreGateway.setToken，新 refresh 整体覆盖加密密文；刷新失败才清密文降级未登录，
     *     **绝不把 401 直接当登出**。refresh_token 不写日志。
     *  2. 双通道就绪防线（issue #514 P0-1）：生产注入器以 WxlikeCore（业务请求真实通道）
     *     就绪为准，CoreGateway 为可选辅助通道；WxlikeCore 为 null 时注入是空操作，
     *     SessionRestoreCoordinator 经 SessionTokenInjector.isReady() 判定后**不得报 Restored**，
     *     落到 Rejected("WxlikeCore 未就绪…") 并由 UI 如实展示；AppContainer 启动时先有限重试打开 gateway。
     *  3. 登录首跳 refresh 采集（0.6.1 follow-up；issue #514 P0-2 起仅内存不落盘）：短信
     *     identity_login_verify 与密码 login/register（credentials）把服务端回包 refresh_token
     *     存进 WxlikeClient 进程内存字段，经 WxlikeClient.session_refresh_token() 只读访问器暴露；
     *     QR 用 FfiQrExchangeResult.refreshToken；壳侧三链路统一经 AuthLoginResult →
     *     AppContainer.persistSessionAfterLogin 加密落 AndroidKeyStore（Rust SQLite 不存凭证）。
     */
    const val MISSING_TOKEN_INJECTION =
        "RESOLVED 0.6.0 Task 5：CoreHandle.set_token/clear_token 已导出；注入点 CoreGateway.setToken ← SessionRestoreCoordinator（AndroidKeyStore AES-GCM 加密会话恢复）；0.6.1 增 SessionRefreshCoordinator 单飞静默续期（/api/auth/refresh 轮换覆盖落盘）与 gateway=null 拒绝 Restored 防线；0.6.1 follow-up 接通短信/密码登录 refresh 捕获与 session_refresh_token 访问器、三链路登录落盘"

    /** 持久 outbox 查询/重试/删除：CoreHandle 仅有 pending():UInt（FFI 工作队列长度）。 */
    const val MISSING_OUTBOX_QUERY =
        "CoreHandle.outboxStatus/retryOutbox/dropOutbox/flushOutbox（client-native Session 的持久 outbox 未导出）"

    /** 连接状态事件：EventSink 只推 result/error/fatal/overflow，没有 live_state 帧。 */
    const val MISSING_LIVE_EVENTS =
        "CoreHandle 连接状态事件（在线/重连中/离线的权威推送；当前只能从 action 结果/错误帧派生）"

    /** 图片字节回读：media.blob.get 只存在于旧 WxlikeClient 类型化导出，CoreHandle.dispatch 不可达。 */
    const val MISSING_MEDIA_BLOB =
        "CoreHandle.mediaBlobGet（media.blob.get 未进 cmd CATALOG，也无 CoreHandle 导出）"

    /** 分片字节通道：media.upload.part 在 client-core router 既不在 ROUTES 也不在 COMPOSITE。 */
    const val MISSING_UPLOAD_PART_ROUTE =
        "client-core router 未登记 media.upload.part（二进制分片 PUT chunks 通道）"

    /** 图片消息字段：client-core router 的 msg.send body 白名单仅 text/quote_of/idempotency_key。 */
    const val MISSING_MSG_MEDIA_ID =
        "client-core router msg.send body 白名单缺少 media_id/kind，图片消息体当前会被丢弃"
}
