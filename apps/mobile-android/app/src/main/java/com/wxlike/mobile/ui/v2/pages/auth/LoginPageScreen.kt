package com.wxlike.mobile.ui.v2.pages.auth

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.WxlikeApp
import com.wxlike.mobile.core.session.SessionSaveResult
import com.wxlike.mobile.ui.v2.LocalSessionRejectedReason
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxBrand
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.domain.auth.AuthLoginResult
import com.wxlike.mobile.ui.v2.data.auth.AuthRepositoryAdapter
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStateHolder
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/** 登录页 StateHolder：收拢 [LoginPageUiState]，纯状态容器；协程编排保留在 Composable 效果中。 */
private class LoginPageStateHolder(
    initial: LoginPageUiState = LoginPageUiState(),
) : ContactsStateHolder<LoginPageUiState>(initial) {
    fun mutate(block: LoginPageUiState.() -> LoginPageUiState) = update(block)
}

/**
 * 登录页：短信验证码 / 扫码登录 / 账号密码三条链路。
 * 数据来源：auth != null 时调用 AuthRepository（经 domain 三层，不直接碰 FFI）的
 * sendSmsChallenge/resendSmsChallenge/verifySms、createQrTicket/pollQr/exchangeQr、login；
 * auth == null 时显示核心未就绪错误，不伪造任何成功。
 *
 * BLOCKED（交接，本轮未改实现）：扫码登录二维码生成（WxQrPlaceholder，见 LoginPageWidgets）
 * 与扫码登录流程由扫码/同步代理接管，缺 FFI scanText/scanImageBase64/scanConfirm/qrEncode
 * 与真机相机验证；矩阵中本页按交接口径标 BLOCKED，不记 REAL/PARTIAL。
 */
@Composable
fun LoginPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()
    val auth = remember(repo) { repo?.let { AuthRepositoryAdapter(it) } }
    val holder = remember { LoginPageStateHolder() }
    val state by holder.state.collectAsState()
    val context = LocalContext.current
    val rejectedReason = LocalSessionRejectedReason.current

    /**
     * 三条登录链路成功后的统一收口：把 token 经 AndroidKeyStore 加密落盘，再进会话列表。
     * 加密失败不假装已持久化：如实 toast 原因（本次运行核心会话仍有效），但不阻断进入。
     */
    fun persistAndEnter(result: AuthLoginResult) {
        scope.launch {
            val container = (context.applicationContext as? WxlikeApp)?.container
            val refreshToken = result.refreshToken
            val expiresAtMs = result.expiresAtMs
            // 拿不到 refresh 不得假装可静默续期：记一条可见诊断（仍允许进入会话列表），
            // 避免"登录成功但落盘 refresh 恒为空、30 天后直接掉登录"却无人察觉。
            if (refreshToken.isBlank()) {
                android.util.Log.w(
                    "WxlikeLogin",
                    "登录成功但未取得 refresh_token（userId=${result.userId}）；access 过期后需重新登录",
                )
                toast("登录成功，但本次未取得刷新令牌，长期在线可能需要重新登录")
            }
            val outcome: SessionSaveResult? = if (container != null) {
                runCatching {
                    container.persistSessionAfterLogin(refreshToken, expiresAtMs)
                }.getOrNull()
            } else {
                null
            }
            when (outcome) {
                is SessionSaveResult.Saved ->
                    toast("已登录，登录态已加密保存")
                is SessionSaveResult.Failed ->
                    toast("登录成功，但本地加密保存失败：${outcome.reason}；重启后需重新登录")
                null ->
                    toast("登录成功，但会话持久化不可用；重启后需重新登录")
            }
            nav.reset(WxPage.CHATS)
        }
    }

    // 重发倒计时（本地计时，服务端 resendAfterMs 为准；缺省 60s）
    LaunchedEffect(state.challenge?.challengeId) {
        val c = state.challenge ?: return@LaunchedEffect
        var remain = (c.resendAfterMs / 1000L).toInt().coerceAtLeast(0)
        if (remain <= 0) remain = 60
        holder.mutate { copy(countdown = remain) }
        while (remain > 0) {
            delay(1000)
            remain--
            holder.mutate { copy(countdown = remain) }
        }
    }

    // 扫码轮询：每 2s 一次；APPROVED 后一次性兑换会话；EXPIRED/REJECTED/失败即停。
    LaunchedEffect(state.qrTicket?.qrId, state.qrVerifier, state.qrRetryKey, state.tab, auth) {
        val ticket = state.qrTicket ?: return@LaunchedEffect
        val verifier = state.qrVerifier ?: return@LaunchedEffect
        val r = auth ?: return@LaunchedEffect
        if (state.tab != 1) return@LaunchedEffect
        while (true) {
            try {
                val poll = r.pollQr(ticket.qrId, verifier)
                holder.mutate { copy(qrState = poll.state) }
                when (poll.state) {
                    "APPROVED" -> {
                        holder.mutate { copy(qrBusy = true) }
                        runCatching { r.exchangeQr(ticket.qrId, verifier) }
                            .onSuccess { result -> persistAndEnter(result) }
                            .onFailure {
                                holder.mutate { copy(qrError = it.message ?: it.toString(), qrBusy = false) }
                            }
                        return@LaunchedEffect
                    }
                    "EXPIRED", "REJECTED" -> return@LaunchedEffect
                }
            } catch (e: Throwable) {
                holder.mutate { copy(qrError = e.message ?: e.toString()) }
                return@LaunchedEffect
            }
            delay(2000)
        }
    }

    fun sendSmsCode() {
        val r = auth
        if (r == null) {
            holder.mutate { copy(smsError = "本地核心未就绪，无法发起真实登录，请重启应用或检查安装包") }
            return
        }
        if (!isValidPhone(state.phone)) {
            holder.mutate { copy(smsError = "请输入 11 位手机号") }
            return
        }
        holder.mutate { copy(smsError = null) }
        val cid = state.challenge?.challengeId
        scope.launch {
            holder.mutate { copy(smsBusy = true) }
            runCatching {
                val phone = holder.state.value.phone
                if (cid == null) r.sendSmsChallenge(phone)
                else r.resendSmsChallenge(cid, phone)
            }.onSuccess { c ->
                holder.mutate {
                    copy(
                        challenge = c,
                        countdown = (c.resendAfterMs / 1000L).toInt().coerceAtLeast(0),
                        smsError = null,
                    )
                }
            }.onFailure {
                // 服务端 404/网络错误等原样展示，绝不伪造“验证码已发送”
                holder.mutate { copy(smsError = it.message ?: it.toString()) }
            }
            holder.mutate { copy(smsBusy = false) }
        }
    }

    fun verifySms() {
        val r = auth
        val cid = state.challenge?.challengeId
        if (r == null) {
            holder.mutate { copy(smsError = "本地核心未就绪，无法登录，请重启应用或检查安装包") }
            return
        }
        if (cid == null) {
            holder.mutate { copy(smsError = "请先获取验证码") }
            return
        }
        if (!isValidSmsCode(state.code)) {
            holder.mutate { copy(smsError = "请输入 6 位验证码") }
            return
        }
        holder.mutate { copy(smsError = null) }
        scope.launch {
            holder.mutate { copy(smsBusy = true) }
            runCatching { r.verifySms(cid, holder.state.value.code) }
                .onSuccess { result -> persistAndEnter(result) }
                .onFailure { holder.mutate { copy(smsError = it.message ?: it.toString()) } }
            holder.mutate { copy(smsBusy = false) }
        }
    }

    fun createQr() {
        val r = auth
        if (r == null) {
            holder.mutate { copy(qrError = "本地核心未就绪，无法生成登录二维码，请重启应用或检查安装包") }
            return
        }
        holder.mutate { copy(qrError = null, qrState = null) }
        scope.launch {
            holder.mutate { copy(qrBusy = true) }
            runCatching { r.createQrTicket() }
                .onSuccess { t ->
                    holder.mutate {
                        copy(
                            qrTicket = t,
                            qrVerifier = newWxPkceVerifier(),
                            qrRetryKey = qrRetryKey + 1,
                        )
                    }
                }
                .onFailure { holder.mutate { copy(qrError = it.message ?: it.toString()) } }
            holder.mutate { copy(qrBusy = false) }
        }
    }

    fun loginPassword() {
        val r = auth
        if (r == null) {
            holder.mutate { copy(pwdError = "本地核心未就绪，无法登录，请重启应用或检查安装包") }
            return
        }
        if (!isValidAccountPassword(state.account, state.password)) {
            holder.mutate { copy(pwdError = "请输入 WxLike 号与密码") }
            return
        }
        holder.mutate { copy(pwdError = null) }
        scope.launch {
            holder.mutate { copy(pwdBusy = true) }
            runCatching { r.login(holder.state.value.account.trim(), holder.state.value.password) }
                .onSuccess { result -> persistAndEnter(result) }
                .onFailure { holder.mutate { copy(pwdError = it.message ?: it.toString()) } }
            holder.mutate { copy(pwdBusy = false) }
        }
    }

    WxScreen(bg = WxColor.card) {
        Column(
            Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState()),
        ) {
            // 品牌区：居中品牌标题（v3 白色页面，不使用大插图/第三方 logo）
            Column(
                Modifier.fillMaxWidth().padding(top = 48.dp, bottom = 20.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Box(
                    Modifier
                        .size(56.dp)
                        .clip(RoundedCornerShape(14.dp))
                        .background(WxColor.green),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        "W",
                        style = WxType.bigTitle.copy(color = WxColor.white),
                    )
                }
                Spacer(Modifier.height(12.dp))
                Text(WxBrand.appName, style = WxType.bigTitle)
                Text(
                    WxBrand.loginSlogan,
                    style = WxType.caption.copy(color = WxColor.ink3),
                    modifier = Modifier.padding(top = 6.dp),
                )
            }

            // 三种登录方式页签（v3 页签组件）
            WxButtons.WxSegmentTab(
                tabs = listOf("验证码登录", "扫码登录", "账号密码"),
                selectedIndex = state.tab,
                onSelect = { holder.mutate { copy(tab = it) } },
                modifier = Modifier.padding(horizontal = 4.dp),
            )

            Spacer(Modifier.height(20.dp))

            // 冷启动会话恢复被拒绝（篡改/密钥失效/Keystore 不可用）：显式提示，不静默吞错。
            if (!rejectedReason.isNullOrBlank()) {
                Text(
                    text = "本地登录态已失效：$rejectedReason 请重新登录。",
                    style = WxType.tab.copy(color = WxColor.red),
                    textAlign = TextAlign.Center,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 24.dp, vertical = 4.dp),
                )
                Spacer(Modifier.height(8.dp))
            }

            // 表单区（白色页面，输入行底部 hairline）
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 24.dp),
            ) {

                when (state.tab) {
                    0 -> SmsLoginForm(
                        phone = state.phone,
                        onPhoneChange = { holder.mutate { copy(phone = it.filter(Char::isDigit).take(11)) } },
                        code = state.code,
                        onCodeChange = { holder.mutate { copy(code = it.filter(Char::isDigit).take(6)) } },
                        challenge = state.challenge,
                        countdown = state.countdown,
                        busy = state.smsBusy,
                        error = state.smsError,
                        agreed = state.agreed,
                        onSendCode = { sendSmsCode() },
                        onVerify = { verifySms() },
                    )

                    1 -> QrLoginForm(
                        ticket = state.qrTicket,
                        state = state.qrState,
                        busy = state.qrBusy,
                        error = state.qrError,
                        agreed = state.agreed,
                        onCreate = { createQr() },
                        onRetryPoll = { holder.mutate { copy(qrRetryKey = qrRetryKey + 1) } },
                    )

                    else -> PasswordLoginForm(
                        account = state.account,
                        onAccountChange = { holder.mutate { copy(account = it) } },
                        password = state.password,
                        onPasswordChange = { holder.mutate { copy(password = it) } },
                        busy = state.pwdBusy,
                        error = state.pwdError,
                        agreed = state.agreed,
                        onLogin = { loginPassword() },
                    )
                }
            }

            // 协议勾选
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 28.dp, vertical = 14.dp)
                    .clickable { holder.mutate { copy(agreed = !agreed) } },
                verticalAlignment = Alignment.Top,
            ) {
                Box(
                    Modifier
                        .padding(top = 1.dp)
                        .size(16.dp)
                        .clip(CircleShape)
                        .border(
                            1.5.dp,
                            if (state.agreed) WxColor.green else WxColor.hairStrong,
                            CircleShape,
                        )
                        .background(if (state.agreed) WxColor.green else Color.Transparent),
                    contentAlignment = Alignment.Center,
                ) {
                    if (state.agreed) {
                        Icon(
                            WxIcons.Common.Check,
                            contentDescription = null,
                            tint = WxColor.white,
                            modifier = Modifier.size(11.dp),
                        )
                    }
                }
                Spacer(Modifier.width(8.dp))
                Text(
                    "我已阅读并同意《服务协议》与《隐私保护指引》",
                    style = WxType.tab.copy(color = WxColor.ink3),
                )
            }

            if (auth == null) {
                Text(
                    "本地核心未就绪：无法登录。请重启应用或检查安装包。",
                    style = WxType.tab.copy(color = WxColor.red),
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                )
            }

            Spacer(Modifier.height(24.dp))
        }
    }
}
