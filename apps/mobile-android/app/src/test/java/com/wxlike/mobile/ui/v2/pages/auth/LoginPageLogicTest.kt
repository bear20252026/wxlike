package com.wxlike.mobile.ui.v2.pages.auth

import com.wxlike.mobile.ui.v2.domain.auth.AuthQrTicket
import com.wxlike.mobile.ui.v2.domain.auth.AuthSmsChallenge
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 登录页纯逻辑单测（B-2）：不依赖 android / compose / FFI，用 JUnit4 真跑。
 * 覆盖校验、按钮启用态/文案、扫码状态文案、PKCE verifier、本地二维码占位矩阵。
 */
class LoginPageLogicTest {

    @Test
    fun phoneAndCodeValidation() {
        assertTrue(isValidPhone("13800138000"))
        assertFalse(isValidPhone("1380013800")) // 10 位
        assertFalse(isValidPhone("138001380001")) // 12 位
        assertTrue(isValidSmsCode("123456"))
        assertFalse(isValidSmsCode("12345"))
        assertFalse(isValidSmsCode("1234567"))
    }

    @Test
    fun accountPasswordValidation() {
        assertTrue(isValidAccountPassword("wxid", "secret"))
        assertFalse(isValidAccountPassword("", "secret"))
        assertFalse(isValidAccountPassword("wxid", "  "))
        assertFalse(isValidAccountPassword("  ", "secret"))
    }

    @Test
    fun smsSendButtonEnabledAndText() {
        val challenge = AuthSmsChallenge("cid", "138****0000", 60_000L)
        assertTrue(smsSendButtonEnabled(busy = false, challenge = null, countdown = 0))
        assertTrue(smsSendButtonEnabled(busy = false, challenge = challenge, countdown = 0))
        assertFalse(smsSendButtonEnabled(busy = true, challenge = null, countdown = 0))
        assertFalse(smsSendButtonEnabled(busy = false, challenge = challenge, countdown = 30))

        assertEquals("获取验证码", smsSendButtonText(null, 0))
        assertEquals("30s 后重发", smsSendButtonText(challenge, 30))
        assertEquals("重新发送", smsSendButtonText(challenge, 0))
    }

    @Test
    fun loginButtonsEnabledAndText() {
        val challenge = AuthSmsChallenge("cid", "138****0000", 60_000L)
        assertTrue(smsLoginButtonEnabled(agreed = true, busy = false, challenge = challenge, code = "123456"))
        assertFalse(smsLoginButtonEnabled(agreed = false, busy = false, challenge = challenge, code = "123456"))
        assertFalse(smsLoginButtonEnabled(agreed = true, busy = true, challenge = challenge, code = "123456"))
        assertFalse(smsLoginButtonEnabled(agreed = true, busy = false, challenge = null, code = "123456"))
        assertFalse(smsLoginButtonEnabled(agreed = true, busy = false, challenge = challenge, code = "12345"))

        assertTrue(passwordLoginButtonEnabled(agreed = true, busy = false, account = "a", password = "b"))
        assertFalse(passwordLoginButtonEnabled(agreed = true, busy = false, account = "", password = "b"))
        assertFalse(passwordLoginButtonEnabled(agreed = false, busy = false, account = "a", password = "b"))

        assertEquals("登录", loginButtonText(false))
        assertEquals("登录中…", loginButtonText(true))
    }

    @Test
    fun qrGenerateButtonText() {
        assertEquals("生成登录二维码", qrGenerateButtonText(busy = false, ticket = null))
        assertEquals("重新生成二维码", qrGenerateButtonText(busy = false, ticket = AuthQrTicket("qr-1")))
        assertEquals("处理中…", qrGenerateButtonText(busy = true, ticket = null))
    }

    @Test
    fun qrStatusTextMapsRawStates() {
        assertEquals("等待生成二维码", qrStatusText(null))
        assertEquals("待扫描：请使用已登录的 WxLike 设备扫码", qrStatusText("CREATED"))
        assertEquals("已扫描，请在手机上确认登录", qrStatusText("SCANNED"))
        assertEquals("已确认，正在兑换会话…", qrStatusText("APPROVED"))
        assertEquals("二维码已过期，请重新生成", qrStatusText("EXPIRED"))
        assertEquals("登录已被拒绝，请重新生成", qrStatusText("REJECTED"))
        assertEquals("当前状态：UNKNOWN_X", qrStatusText("UNKNOWN_X"))
    }

    @Test
    fun pkceVerifierIsBase64UrlNoPaddingAndUnique() {
        val v1 = newWxPkceVerifier()
        val v2 = newWxPkceVerifier()
        // 32 字节 → base64url 无填充 43 字符
        assertEquals(43, v1.length)
        assertTrue(v1.matches(Regex("^[A-Za-z0-9_-]+$")))
        assertFalse(v1.contains("="))
        assertFalse(v1.contains("+"))
        assertFalse(v1.contains("/"))
        assertFalse(v1 == v2)
    }

    @Test
    fun qrMatrixIsDeterministicAndHasFinderCorners() {
        val a = wxQrMatrix("ticket-seed", 25)
        val b = wxQrMatrix("ticket-seed", 25)
        assertEquals(25, a.size)
        assertEquals(25, a[0].size)
        // 同种子确定性一致
        for (y in 0 until 25) for (x in 0 until 25) {
            assertEquals(a[y][x], b[y][x])
        }
        // 三个定位角左上角为实心
        assertTrue(a[0][0])
        assertTrue(a[0][6])
        assertTrue(a[6][0])
        assertTrue(a[0][18]) // 右上定位角
        assertTrue(a[6][24])
        assertTrue(a[24][0]) // 左下定位角
        assertTrue(a[24][6])
    }

    @Test
    fun defaultUiStateHasThreeTabsAndEmptyFields() {
        val s = LoginPageUiState()
        assertEquals(0, s.tab)
        assertFalse(s.agreed)
        assertEquals("", s.phone)
        assertEquals("", s.code)
        assertEquals(null, s.challenge)
        assertEquals(0, s.countdown)
        assertEquals(null, s.qrTicket)
        assertEquals("", s.account)
        assertEquals("", s.password)
    }
}
