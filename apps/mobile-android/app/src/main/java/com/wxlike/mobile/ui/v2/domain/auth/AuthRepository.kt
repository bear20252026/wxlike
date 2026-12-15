package com.wxlike.mobile.ui.v2.domain.auth

/**
 * 登录域仓库接口（B-2，照抄 A-2 OutboxRepository / MeRepository 三层范式）。
 *
 * UI（ui/v2/pages/auth/LoginPageScreen）只依赖本接口与 [AuthSmsChallenge] / [AuthQrTicket] /
 * [AuthQrPoll] 值类型，不 import 任何 `uniffi` 类型。实现位于
 * `ui/v2/data/auth/AuthRepositoryAdapter`（FFI-free 适配层），它委托
 * `com.wxlike.mobile.data.CoreRepository` 的登录/扫码方法，FFI ↔ domain 映射在
 * `com.wxlike.mobile.data.auth.AuthMappers`（data 层允许 import FFI）完成。
 *
 * 约定：
 * - 所有方法均为 suspend（底层 FFI 为阻塞 IO，由 data 层切到 Dispatchers.IO）；
 * - 失败原样抛出（CoreFailure 或异常），UI 落真实错误态，绝不伪造「验证码已发送」/「已登录」；
 * - 登录成功后的导航（nav.reset(CHATS)）由 UI 层在 onSuccess 后执行，本接口不持有导航。
 */
interface AuthRepository {

    /** 首次发起短信验证码挑战（phone 为 11 位手机号）。 */
    suspend fun sendSmsChallenge(phone: String): AuthSmsChallenge

    /** 重发短信验证码（复用既有 challengeId）。 */
    suspend fun resendSmsChallenge(challengeId: String, phone: String): AuthSmsChallenge

    /** 校验短信验证码；成功返回 [AuthLoginResult]（携带 refresh_token 供加密落盘）。 */
    suspend fun verifySms(challengeId: String, code: String): AuthLoginResult

    /** 账号密码登录；成功返回 [AuthLoginResult]（携带 refresh_token 供加密落盘）。 */
    suspend fun login(account: String, password: String): AuthLoginResult

    /** 创建扫码登录票。 */
    suspend fun createQrTicket(): AuthQrTicket

    /** 轮询扫码状态（每 2s 一次由 UI 协程驱动）。 */
    suspend fun pollQr(qrId: String, verifier: String): AuthQrPoll

    /** APPROVED 后一次性兑换会话；成功返回 [AuthLoginResult]（QR 回执自带 refresh_token）。 */
    suspend fun exchangeQr(qrId: String, verifier: String): AuthLoginResult
}
