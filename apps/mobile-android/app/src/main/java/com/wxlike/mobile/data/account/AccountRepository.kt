package com.wxlike.mobile.data.account

import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.data.ServerConfig
import com.wxlike.mobile.data.me.toMeDomainProfile
import com.wxlike.mobile.data.mapper.toMeProfile
import com.wxlike.mobile.data.model.MeProfileUiModel
import com.wxlike.mobile.data.outbox.toOutboxFlushReport
import com.wxlike.mobile.data.outbox.toOutboxSummary
import com.wxlike.mobile.data.session.SessionExecutor
import com.wxlike.mobile.ui.v2.domain.me.MeProfile
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxFlushReport
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxSummary as OutboxDomainSummary
import uniffi.wxlike_ffi.FfiProfile
import uniffi.wxlike_ffi.FfiQrExchangeResult
import uniffi.wxlike_ffi.FfiQrPoll
import uniffi.wxlike_ffi.FfiQrTicket
import uniffi.wxlike_ffi.FfiSmsChallenge
import uniffi.wxlike_ffi.FlushReport
import uniffi.wxlike_ffi.LiveInfo
import uniffi.wxlike_ffi.OutboxSummary
import uniffi.wxlike_ffi.SessionInfo
import java.util.UUID

/**
 * 账户 / 认证 / 我的资料 / outbox 域仓库（issue #528 Batch C2）。
 *
 * 覆盖：连接态、登录 / 注册 / 登出 / 推送 token、短信验证码、扫码登录、我的资料与编辑、
 * Rust 持久 outbox 的状态 / 补发 / 重试 / 丢弃及其 domain 投影。
 * 幂等读（liveInfo/session/me/outboxStatus）走构造注入的 [SessionExecutor] 401 重试；
 * 登录 / 注册 / 登出 / 扫码 / 短信 / 写 outbox 不重试，避免重复副作用。
 */
class AccountRepository(
    private val wxlike: WxlikeCore,
    private val config: ServerConfig,
    private val sessionExecutor: SessionExecutor,
) {
    // ---------------------------------------------------------------- 连接

    suspend fun connect(): LiveInfo = wxlike.connect()

    suspend fun disconnect() = wxlike.disconnect()

    suspend fun liveInfo(): LiveInfo =
        sessionExecutor.withSessionRetry { wxlike.liveInfo() }

    // ---------------------------------------------------------------- 凭据 / 登录

    suspend fun session(): SessionInfo =
        sessionExecutor.withSessionRetry { wxlike.session() }

    /** 登录首跳 refresh_token（Rust meta）；短信/密码登录成功后读取，供壳侧加密落盘。 */
    suspend fun sessionRefreshToken(): String? = wxlike.sessionRefreshToken()

    /** 登录首跳 access 过期时间（Rust meta `expires_at`，毫秒时间戳）；服务端未回传返回 null。 */
    suspend fun sessionExpiresAt(): Long? = wxlike.sessionExpiresAt()

    suspend fun login(name: String, password: String): SessionInfo = wxlike.login(name, password)

    suspend fun register(name: String, password: String): SessionInfo = wxlike.register(name, password)

    suspend fun logout() = wxlike.logout()

    suspend fun registerPushToken(platform: String, token: String) =
        wxlike.registerPushToken(platform, token)

    // 短信验证码（真实 identity action；服务端未挂载时返回真实 404/405/网络错误，不造假 challenge）。
    suspend fun loginSmsChallenge(phone: String, purpose: String = "login"): FfiSmsChallenge =
        wxlike.identityLoginChallenge(phone, purpose, config.deviceId, defaultCc = "+86")

    suspend fun loginSmsVerify(challengeId: String, code: String): SessionInfo =
        wxlike.identityLoginVerify(
            challengeId = challengeId,
            code = code,
            consentsJson = "[]",
            idempotencyKey = UUID.randomUUID().toString(),
        )

    suspend fun loginSmsResend(challengeId: String, phone: String, purpose: String = "login"): FfiSmsChallenge =
        wxlike.identityLoginResend(challengeId, phone, purpose, config.deviceId, defaultCc = "+86")

    // 扫码登录（发起端：建票 → 轮询 → 兑换；扫码/绑定/批准为另一台已登录设备的动作，也已封装）。
    suspend fun qrCreate(): FfiQrTicket =
        wxlike.qrLoginCreate(config.deviceId, platform = "android", label = "WxLike Android")

    suspend fun qrPoll(qrId: String, verifier: String): FfiQrPoll =
        wxlike.qrLoginPoll(qrId, verifier)

    suspend fun qrExchange(qrId: String, verifier: String): FfiQrExchangeResult =
        wxlike.qrLoginExchange(qrId, verifier, config.deviceId, "android", userAgent = "WxLikeAndroid/0.1")

    suspend fun qrScan(secret: String) = wxlike.qrLoginScan(secret)

    suspend fun qrBind(qrId: String, secret: String, verifier: String) =
        wxlike.qrLoginBind(qrId, secret, verifier, config.deviceId, "android", "WxLike Android")

    suspend fun qrApprove(qrId: String) = wxlike.qrLoginApprove(qrId)

    suspend fun qrReject(qrId: String) = wxlike.qrLoginReject(qrId)

    // ---------------------------------------------------------------- 我的资料

    suspend fun me(): FfiProfile =
        sessionExecutor.withSessionRetry { wxlike.me() }

    suspend fun updateProfile(
        name: String? = null,
        avatar: String? = null,
        signature: String? = null,
    ): FfiProfile = wxlike.updateProfile(name, avatar, signature)

    /**
     * 「我」页头部投影（D6：UI 不直接碰 FFI）：me() → [MeProfileUiModel]。
     * FfiProfile 无 wxId，投影 wxId 恒空，UI 不伪造微信号；失败原样抛出由页面落 Failed 态。
     */
    suspend fun meProfile(): MeProfileUiModel = me().toMeProfile()

    /** 「我」页/资料编辑：当前登录资料 domain 投影（me() → MeProfile）。 */
    suspend fun meDomainProfile(): MeProfile = me().toMeDomainProfile()

    /**
     * 资料编辑保存 domain 投影（仅 name/signature；头像上传未接，avatar 显式传 null 不提交）。
     * 复用 [updateProfile] 的 FFI 编排，仅把回执 FfiProfile 投影为 [MeProfile]。
     */
    suspend fun meUpdateProfile(name: String? = null, signature: String? = null): MeProfile =
        updateProfile(name = name, avatar = null, signature = signature).toMeDomainProfile()

    // ---------------------------------------------------------------- outbox（Rust 持久队列）

    suspend fun outboxStatus(): OutboxSummary =
        sessionExecutor.withSessionRetry { wxlike.outboxStatus() }

    suspend fun flushOutbox(): FlushReport = wxlike.flushOutbox()

    suspend fun retryOutbox(taskId: String): OutboxSummary = wxlike.retryOutbox(taskId)

    suspend fun dropOutbox(taskId: String): Boolean = wxlike.dropOutbox(taskId)

    /** 发件箱状态 domain 投影（outboxStatus() → domain OutboxSummary）。 */
    suspend fun outboxDomainStatus(): OutboxDomainSummary = outboxStatus().toOutboxSummary()

    /** 立即补发 domain 投影（flushOutbox() → OutboxFlushReport）。 */
    suspend fun outboxDomainFlush(): OutboxFlushReport = flushOutbox().toOutboxFlushReport()

    /** 重试单条持久 outbox 任务，返回最新汇总 domain 投影（复用同一 task_id=幂等键）。 */
    suspend fun outboxDomainRetry(taskId: String): OutboxDomainSummary =
        retryOutbox(taskId).toOutboxSummary()

    /** 丢弃单条持久 outbox 任务（FFI 回执 Boolean 原样返回）。 */
    suspend fun outboxDomainDrop(taskId: String): Boolean = dropOutbox(taskId)
}
