package com.wxlike.mobile.ui.v2.pages.auth

import com.wxlike.mobile.ui.v2.domain.auth.AuthSmsChallenge
import java.security.SecureRandom
import java.util.Base64

/**
 * 登录页纯 Kotlin 逻辑（B-2 从 拆分前的合集文件 下沉；架构边界：不依赖 android.* / compose / uniffi，
 * 可用 JUnit4 直接跑）。
 *
 * 覆盖：三页签表单 UiState、手机号/验证码/账号密码校验、按钮启用态与文案、扫码轮询状态文案、
 * PKCE verifier 生成、本地确定性二维码占位矩阵。所有输入均为 domain 模型/基础类型，UI 不接触 FFI。
 *
 * 行为保真：以下函数的判定与文案与旧 旧合集·LoginPage 内联表达式逐字一致，仅做下沉与可测化，
 * 不"顺手加校验"。
 */

/** 登录页唯一 UiState（短信 / 扫码 / 账号密码三条链路的全部表单与忙/错状态）。 */
data class LoginPageUiState(
    /** 0 验证码登录 / 1 扫码登录 / 2 账号密码。 */
    val tab: Int = 0,
    val agreed: Boolean = false,
    // 短信
    val phone: String = "",
    val code: String = "",
    val challenge: AuthSmsChallenge? = null,
    val countdown: Int = 0,
    val smsBusy: Boolean = false,
    val smsError: String? = null,
    // 扫码
    val qrTicket: com.wxlike.mobile.ui.v2.domain.auth.AuthQrTicket? = null,
    val qrVerifier: String? = null,
    val qrState: String? = null,
    val qrBusy: Boolean = false,
    val qrError: String? = null,
    val qrRetryKey: Int = 0,
    // 账号密码
    val account: String = "",
    val password: String = "",
    val pwdBusy: Boolean = false,
    val pwdError: String? = null,
)

/** 手机号输入过滤后应为 11 位数字（旧实现 `phone.length != 11`）。 */
fun isValidPhone(phone: String): Boolean = phone.length == 11

/** 短信验证码应为 6 位数字（旧实现 `code.length != 6`）。 */
fun isValidSmsCode(code: String): Boolean = code.length == 6

/** 账号密码登录：账号与密码均非空白（旧实现 `account.isBlank() || password.isBlank()` 取反）。 */
fun isValidAccountPassword(account: String, password: String): Boolean =
    account.isNotBlank() && password.isNotBlank()

/** 「获取验证码/重新发送」按钮启用态：非忙且（无挑战或倒计时为 0）。 */
fun smsSendButtonEnabled(busy: Boolean, challenge: AuthSmsChallenge?, countdown: Int): Boolean =
    !busy && (challenge == null || countdown == 0)

/** 短信登录主按钮启用态：已协议、非忙、已有挑战、验证码 6 位。 */
fun smsLoginButtonEnabled(agreed: Boolean, busy: Boolean, challenge: AuthSmsChallenge?, code: String): Boolean =
    agreed && !busy && challenge != null && code.length == 6

/** 账号密码登录主按钮启用态：已协议、非忙、账号密码非空。 */
fun passwordLoginButtonEnabled(agreed: Boolean, busy: Boolean, account: String, password: String): Boolean =
    agreed && !busy && account.isNotBlank() && password.isNotBlank()

/** 短信发送按钮文案（与旧 SmsLoginForm 内联 when 逐字一致）。 */
fun smsSendButtonText(challenge: AuthSmsChallenge?, countdown: Int): String = when {
    challenge == null -> "获取验证码"
    countdown > 0 -> "${countdown}s 后重发"
    else -> "重新发送"
}

/** 登录主按钮文案：忙时「登录中…」，否则「登录」（短信/密码两表单一致）。 */
fun loginButtonText(busy: Boolean): String = if (busy) "登录中…" else "登录"

/** 扫码主按钮文案（与旧 QrLoginForm 内联 when 逐字一致）。 */
fun qrGenerateButtonText(busy: Boolean, ticket: com.wxlike.mobile.ui.v2.domain.auth.AuthQrTicket?): String = when {
    busy -> "处理中…"
    ticket == null -> "生成登录二维码"
    else -> "重新生成二维码"
}

/** 扫码轮询状态文案（按 FfiQrPoll.state 原始字符串映射，不写"扫码成功"）。 */
fun qrStatusText(state: String?): String = when (state) {
    null -> "等待生成二维码"
    "CREATED" -> "待扫描：请使用已登录的 WxLike 设备扫码"
    "SCANNED" -> "已扫描，请在手机上确认登录"
    "APPROVED" -> "已确认，正在兑换会话…"
    "EXPIRED" -> "二维码已过期，请重新生成"
    "REJECTED" -> "登录已被拒绝，请重新生成"
    else -> "当前状态：$state"
}

/**
 * 生成 PKCE code_verifier（base64url 无填充），与旧登录壳一致。
 *
 * 旧实现用 `android.util.Base64.URL_SAFE | NO_WRAP | NO_PADDING`；这里改用 JVM 自带
 * `java.util.Base64.getUrlEncoder().withoutPadding()`，二者对 32 随机字节产出完全相同的
 * base64url 无填充字符串，且本函数可在 JVM 单测中直接运行。
 */
fun newWxPkceVerifier(): String {
    val bytes = ByteArray(32)
    SecureRandom().nextBytes(bytes)
    return Base64.getUrlEncoder().withoutPadding().encodeToString(bytes)
}

/** 本地确定性二维码样式矩阵（25x25，含三个定位角），仅用于视觉占位。 */
fun wxQrMatrix(seed: String, n: Int): Array<BooleanArray> {
    val m = Array(n) { BooleanArray(n) }
    var h = seed.hashCode().toLong() and 0x7fffffffL
    fun next(): Long {
        h = (h * 1103515245L + 12345L) and 0x7fffffffL
        return h
    }
    for (y in 0 until n) {
        for (x in 0 until n) {
            if (x < 8 && y < 8) continue
            if (x > n - 9 && y < 8) continue
            if (x < 8 && y > n - 9) continue
            m[y][x] = next() % 100 < 42
        }
    }
    fun finder(ox: Int, oy: Int) {
        for (y in 0..6) {
            for (x in 0..6) {
                val edge = x == 0 || x == 6 || y == 0 || y == 6
                val core = x in 2..4 && y in 2..4
                m[oy + y][ox + x] = edge || core
            }
        }
    }
    finder(0, 0)
    finder(n - 7, 0)
    finder(0, n - 7)
    return m
}
