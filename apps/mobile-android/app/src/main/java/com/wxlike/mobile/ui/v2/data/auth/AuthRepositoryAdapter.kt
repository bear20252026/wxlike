package com.wxlike.mobile.ui.v2.data.auth

import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.auth.toAuthQrPoll
import com.wxlike.mobile.data.auth.toAuthQrTicket
import com.wxlike.mobile.data.auth.toAuthSmsChallenge
import com.wxlike.mobile.ui.v2.domain.auth.AuthLoginResult
import com.wxlike.mobile.ui.v2.domain.auth.AuthQrPoll
import com.wxlike.mobile.ui.v2.domain.auth.AuthQrTicket
import com.wxlike.mobile.ui.v2.domain.auth.AuthRepository
import com.wxlike.mobile.ui.v2.domain.auth.AuthSmsChallenge

/**
 * 登录域仓库的 UI 层适配入口（B-2，照抄 A-2 OutboxRepositoryAdapter / MeRepositoryAdapter）。
 *
 * 本类位于 `ui/v2/data/auth`，**不 import uniffi**：它把 domain 接口调用委托给
 * [CoreRepository] 的登录/扫码方法，FFI ↔ domain 映射全部在 data 层
 * `com.wxlike.mobile.data.auth.AuthMappers` 完成。UI（ui/v2/pages/auth/LoginPageScreen）只依赖
 * [AuthRepository] 接口与 `ui.v2.domain.auth.*` 模型。
 *
 * 构造方式：UI 已持有 `CoreRepository`（LocalWxRepository），用
 * `remember(repo) { repo?.let { AuthRepositoryAdapter(it) } }` 派生即可，无需改导航/DI。
 */
class AuthRepositoryAdapter(
    private val core: CoreRepository,
) : AuthRepository {

    override suspend fun sendSmsChallenge(phone: String): AuthSmsChallenge =
        core.loginSmsChallenge(phone).toAuthSmsChallenge()

    override suspend fun resendSmsChallenge(challengeId: String, phone: String): AuthSmsChallenge =
        core.loginSmsResend(challengeId, phone).toAuthSmsChallenge()

    override suspend fun verifySms(challengeId: String, code: String): AuthLoginResult {
        val info = core.loginSmsVerify(challengeId, code)
        // 短信 verify 回包的 refresh 已由 Rust 写入本地 meta，经只读访问器取出。
        val refresh = core.sessionRefreshToken().orEmpty()
        return AuthLoginResult(refreshToken = refresh, userId = info.userId)
    }

    override suspend fun login(account: String, password: String): AuthLoginResult {
        val info = core.login(account, password)
        // 密码 /api/login 的 auth_reply 签发 refresh，Rust 已捕获进本地 meta。
        val refresh = core.sessionRefreshToken().orEmpty()
        return AuthLoginResult(refreshToken = refresh, userId = info.userId)
    }

    override suspend fun createQrTicket(): AuthQrTicket =
        core.qrCreate().toAuthQrTicket()

    override suspend fun pollQr(qrId: String, verifier: String): AuthQrPoll =
        core.qrPoll(qrId, verifier).toAuthQrPoll()

    override suspend fun exchangeQr(qrId: String, verifier: String): AuthLoginResult {
        // QR 兑换回执直接带 refresh_token（与短信/密码走 meta 访问器是不同来源）。
        val qr = core.qrExchange(qrId, verifier)
        return AuthLoginResult(refreshToken = qr.refreshToken, userId = qr.userId)
    }
}
