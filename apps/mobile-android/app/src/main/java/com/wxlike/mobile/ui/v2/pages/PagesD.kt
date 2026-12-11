package com.wxlike.mobile.ui.v2.pages

import android.util.Base64
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.horizontalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxBrand
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxCard
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxCardGroup
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxIconBtn
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSheet
import com.wxlike.mobile.ui.v2.components.WxSwitch
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.components.WxTextField
import com.wxlike.mobile.ui.v2.data.WxMe
import com.wxlike.mobile.ui.v2.data.WxFavKind
import com.wxlike.mobile.ui.v2.data.wxCards
import com.wxlike.mobile.ui.v2.data.wxFavorites
import com.wxlike.mobile.ui.v2.data.wxSettings
import com.wxlike.mobile.ui.v2.data.wxStickers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.security.SecureRandom
import uniffi.wxlike_ffi.FfiQrTicket
import uniffi.wxlike_ffi.FfiSmsChallenge

/** 仅在输入行底部画 0.5dp 分割线（公共层无 bottom-border 修饰符，页面内私有实现）。 */
private fun Modifier.bottomHairline(color: Color = WxColor.hair): Modifier = this.drawBehind {
    val h = 0.5.dp.toPx()
    drawRect(
        color = color,
        topLeft = Offset(0f, size.height - h),
        size = Size(size.width, h),
    )
}

/* ================================================================== 登录 */

/**
 * 登录（REAL）：短信验证码 / 扫码登录 / 账号密码三条真实链路，全部经 CoreRepository。
 * 数据来源：repo != null 时调用 loginSmsChallenge/loginSmsVerify/loginSmsResend、
 * qrCreate/qrPoll/qrExchange、login；repo == null 时仅保留演示入口，不伪造任何成功。
 */
@Composable
fun LoginPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()

    var tab by remember { mutableStateOf(0) } // 0 验证码 1 扫码 2 账号密码
    var agreed by remember { mutableStateOf(false) }

    // 短信
    var phone by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var challenge by remember { mutableStateOf<FfiSmsChallenge?>(null) }
    var countdown by remember { mutableStateOf(0) }
    var smsBusy by remember { mutableStateOf(false) }
    var smsError by remember { mutableStateOf<String?>(null) }

    // 扫码
    var qrTicket by remember { mutableStateOf<FfiQrTicket?>(null) }
    var qrVerifier by remember { mutableStateOf<String?>(null) }
    var qrState by remember { mutableStateOf<String?>(null) }
    var qrBusy by remember { mutableStateOf(false) }
    var qrError by remember { mutableStateOf<String?>(null) }
    var qrRetryKey by remember { mutableStateOf(0) }

    // 账号密码
    var account by remember { mutableStateOf("") }
    var password by remember { mutableStateOf("") }
    var pwdBusy by remember { mutableStateOf(false) }
    var pwdError by remember { mutableStateOf<String?>(null) }

    // 重发倒计时（本地计时，服务端 resendAfterMs 为准；缺省 60s）
    LaunchedEffect(challenge?.challengeId) {
        val c = challenge ?: return@LaunchedEffect
        var remain = (c.resendAfterMs / 1000L).toInt().coerceAtLeast(0)
        if (remain <= 0) remain = 60
        countdown = remain
        while (remain > 0) {
            delay(1000)
            remain--
            countdown = remain
        }
    }

    // 扫码轮询：每 2s 一次；APPROVED 后一次性兑换会话；EXPIRED/REJECTED/失败即停。
    LaunchedEffect(qrTicket?.qrId, qrVerifier, qrRetryKey, tab, repo) {
        val ticket = qrTicket ?: return@LaunchedEffect
        val verifier = qrVerifier ?: return@LaunchedEffect
        val r = repo ?: return@LaunchedEffect
        if (tab != 1) return@LaunchedEffect
        while (true) {
            try {
                val poll = r.qrPoll(ticket.qrId, verifier)
                qrState = poll.state
                when (poll.state) {
                    "APPROVED" -> {
                        qrBusy = true
                        runCatching { r.qrExchange(ticket.qrId, verifier) }
                            .onSuccess {
                                toast("已登录")
                                nav.reset(WxPage.CHATS)
                            }
                            .onFailure {
                                qrError = it.message ?: it.toString()
                                qrBusy = false
                            }
                        return@LaunchedEffect
                    }
                    "EXPIRED", "REJECTED" -> return@LaunchedEffect
                }
            } catch (e: Throwable) {
                qrError = e.message ?: e.toString()
                return@LaunchedEffect
            }
            delay(2000)
        }
    }

    fun sendSmsCode() {
        val r = repo
        if (r == null) {
            smsError = "本地核心未就绪，无法发起真实登录；可先进入演示界面"
            return
        }
        if (phone.length != 11) {
            smsError = "请输入 11 位手机号"
            return
        }
        smsError = null
        val cid = challenge?.challengeId
        scope.launch {
            smsBusy = true
            runCatching {
                if (cid == null) r.loginSmsChallenge(phone)
                else r.loginSmsResend(cid, phone)
            }.onSuccess { c ->
                challenge = c
                countdown = (c.resendAfterMs / 1000L).toInt().coerceAtLeast(0)
                smsError = null
            }.onFailure {
                // 服务端 404/网络错误等原样展示，绝不伪造“验证码已发送”
                smsError = it.message ?: it.toString()
            }
            smsBusy = false
        }
    }

    fun verifySms() {
        val r = repo
        val cid = challenge?.challengeId
        if (r == null) {
            smsError = "本地核心未就绪，无法登录；可先进入演示界面"
            return
        }
        if (cid == null) {
            smsError = "请先获取验证码"
            return
        }
        if (code.length != 6) {
            smsError = "请输入 6 位验证码"
            return
        }
        smsError = null
        scope.launch {
            smsBusy = true
            runCatching { r.loginSmsVerify(cid, code) }
                .onSuccess {
                    toast("已登录")
                    nav.reset(WxPage.CHATS)
                }
                .onFailure { smsError = it.message ?: it.toString() }
            smsBusy = false
        }
    }

    fun createQr() {
        val r = repo
        if (r == null) {
            qrError = "本地核心未就绪，无法生成登录二维码；可先进入演示界面"
            return
        }
        qrError = null
        qrState = null
        scope.launch {
            qrBusy = true
            runCatching { r.qrCreate() }
                .onSuccess { t ->
                    qrTicket = t
                    qrVerifier = newWxPkceVerifier()
                    qrRetryKey += 1
                }
                .onFailure { qrError = it.message ?: it.toString() }
            qrBusy = false
        }
    }

    fun loginPassword() {
        val r = repo
        if (r == null) {
            pwdError = "本地核心未就绪，无法登录；可先进入演示界面"
            return
        }
        if (account.isBlank() || password.isBlank()) {
            pwdError = "请输入 WxLike 号与密码"
            return
        }
        pwdError = null
        scope.launch {
            pwdBusy = true
            runCatching { r.login(account.trim(), password) }
                .onSuccess {
                    toast("已登录")
                    nav.reset(WxPage.CHATS)
                }
                .onFailure { pwdError = it.message ?: it.toString() }
            pwdBusy = false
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
                selectedIndex = tab,
                onSelect = { tab = it },
                modifier = Modifier.padding(horizontal = 4.dp),
            )

            Spacer(Modifier.height(20.dp))

            // 表单区（白色页面，输入行底部 hairline）
            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 24.dp),
            ) {

                when (tab) {
                    0 -> SmsLoginForm(
                        phone = phone,
                        onPhoneChange = { phone = it.filter(Char::isDigit).take(11) },
                        code = code,
                        onCodeChange = { code = it.filter(Char::isDigit).take(6) },
                        challenge = challenge,
                        countdown = countdown,
                        busy = smsBusy,
                        error = smsError,
                        agreed = agreed,
                        onSendCode = { sendSmsCode() },
                        onVerify = { verifySms() },
                    )

                    1 -> QrLoginForm(
                        ticket = qrTicket,
                        state = qrState,
                        busy = qrBusy,
                        error = qrError,
                        agreed = agreed,
                        onCreate = { createQr() },
                        onRetryPoll = { qrRetryKey += 1 },
                    )

                    else -> PasswordLoginForm(
                        account = account,
                        onAccountChange = { account = it },
                        password = password,
                        onPasswordChange = { password = it },
                        busy = pwdBusy,
                        error = pwdError,
                        agreed = agreed,
                        onLogin = { loginPassword() },
                    )
                }
            }

            // 协议勾选
            Row(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 28.dp, vertical = 14.dp)
                    .clickable { agreed = !agreed },
                verticalAlignment = Alignment.Top,
            ) {
                Box(
                    Modifier
                        .padding(top = 1.dp)
                        .size(16.dp)
                        .clip(CircleShape)
                        .border(
                            1.5.dp,
                            if (agreed) WxColor.green else WxColor.hairStrong,
                            CircleShape,
                        )
                        .background(if (agreed) WxColor.green else Color.Transparent),
                    contentAlignment = Alignment.Center,
                ) {
                    if (agreed) {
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

            // 演示模式次级入口
            Box(Modifier.fillMaxWidth().padding(horizontal = 20.dp), contentAlignment = Alignment.Center) {
                Text(
                    "先逛逛（演示模式）",
                    style = WxType.smallButton.copy(color = WxColor.link),
                    modifier = Modifier.clickable { nav.reset(WxPage.CHATS) },
                )
            }

            if (repo == null) {
                Text(
                    "本地核心未就绪，可先进入演示界面",
                    style = WxType.tab.copy(color = WxColor.ink4),
                    textAlign = TextAlign.Center,
                    modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                )
            }

            Spacer(Modifier.height(24.dp))
        }
    }
}

@Composable
private fun SmsLoginForm(
    phone: String,
    onPhoneChange: (String) -> Unit,
    code: String,
    onCodeChange: (String) -> Unit,
    challenge: FfiSmsChallenge?,
    countdown: Int,
    busy: Boolean,
    error: String?,
    agreed: Boolean,
    onSendCode: () -> Unit,
    onVerify: () -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        // 手机号：+86 前缀 + 11 位数字
        Row(
            Modifier
                .fillMaxWidth()
                .height(48.dp)
                .bottomHairline(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("+86", style = WxType.rowTitleSm)
            Spacer(Modifier.width(8.dp))
            Box(Modifier.width(1.dp).height(16.dp).background(WxColor.hairStrong))
            Spacer(Modifier.width(10.dp))
            WxTextField(
                value = phone,
                onValueChange = onPhoneChange,
                placeholder = "请输入手机号",
                keyboardType = KeyboardType.Phone,
                modifier = Modifier.weight(1f),
            )
        }

        // 验证码
        Row(
            Modifier
                .fillMaxWidth()
                .height(48.dp)
                .bottomHairline(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxTextField(
                value = code,
                onValueChange = onCodeChange,
                placeholder = "6 位验证码",
                keyboardType = KeyboardType.Number,
                modifier = Modifier.weight(1f),
            )
            val codeBtnEnabled = !busy && (challenge == null || countdown == 0)
            Box(
                Modifier
                    .clip(RoundedCornerShape(14.dp))
                    .background(if (codeBtnEnabled) WxColor.greenSoft else WxColor.pageTint)
                    .clickable(enabled = codeBtnEnabled, onClick = onSendCode)
                    .padding(horizontal = 10.dp, vertical = 6.dp),
                contentAlignment = Alignment.Center,
            ) {
                if (busy && challenge == null) {
                    CircularProgressIndicator(Modifier.size(14.dp), strokeWidth = 2.dp, color = WxColor.green)
                } else {
                    Text(
                        when {
                            challenge == null -> "获取验证码"
                            countdown > 0 -> "${countdown}s 后重发"
                            else -> "重新发送"
                        },
                        style = WxType.smallButton.copy(
                            color = if (codeBtnEnabled) WxColor.greenDeep else WxColor.ink3,
                        ),
                    )
                }
            }
        }

        if (challenge != null) {
            Text(
                "验证码已发送至 ${challenge.maskedPhone}，请输入 6 位验证码",
                style = WxType.caption.copy(color = WxColor.greenDeep),
                modifier = Modifier.padding(top = 8.dp),
            )
        }

        if (error != null) {
            Text(
                error,
                style = WxType.caption.copy(color = WxColor.red),
                modifier = Modifier.padding(top = 8.dp),
            )
        }

        WxButtons.WxGreenButton(
            text = if (busy) "登录中…" else "登录",
            onClick = onVerify,
            enabled = agreed && !busy && challenge != null && code.length == 6,
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 18.dp),
        )
    }
}

@Composable
private fun QrLoginForm(
    ticket: FfiQrTicket?,
    state: String?,
    busy: Boolean,
    error: String?,
    agreed: Boolean,
    onCreate: () -> Unit,
    onRetryPoll: () -> Unit,
) {
    Column(Modifier.fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally) {
        if (ticket == null) {
            Box(
                Modifier
                    .size(180.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(WxColor.pageTint),
                contentAlignment = Alignment.Center,
            ) {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Icon(WxIcons.Me.QrCode, contentDescription = null, tint = WxColor.ink4, modifier = Modifier.size(40.dp))
                    Spacer(Modifier.height(8.dp))
                    Text("点击下方按钮生成登录二维码", style = WxType.caption)
                }
            }
        } else {
            // 本地 Canvas 绘制的占位二维码方块（确定性伪随机矩阵，非图片资源）
            Box(
                Modifier
                    .size(180.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(WxColor.card)
                    .border(0.5.dp, WxColor.hairStrong, RoundedCornerShape(12.dp))
                    .padding(10.dp),
            ) {
                WxQrPlaceholder(
                    seed = ticket.qrId,
                    modifier = Modifier.fillMaxSize(),
                )
                Box(
                    Modifier
                        .align(Alignment.Center)
                        .size(34.dp)
                        .clip(RoundedCornerShape(8.dp))
                        .background(WxColor.green),
                    contentAlignment = Alignment.Center,
                ) {
                    Text("W", style = WxType.button)
                }
            }
            Spacer(Modifier.height(10.dp))
            Text(
                qrStatusText(state),
                style = WxType.caption.copy(
                    color = when (state) {
                        "APPROVED" -> WxColor.greenDeep
                        "EXPIRED", "REJECTED" -> WxColor.red
                        else -> WxColor.ink2
                    },
                ),
                textAlign = TextAlign.Center,
            )
        }

        if (error != null) {
            Text(
                error,
                style = WxType.caption.copy(color = WxColor.red),
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(top = 8.dp),
            )
        }

        if (ticket != null && error != null) {
            Text(
                "重试轮询",
                style = WxType.caption.copy(color = WxColor.link),
                modifier = Modifier
                    .padding(top = 8.dp)
                    .clickable(onClick = onRetryPoll),
            )
        }

        WxButtons.WxGreenButton(
            text = when {
                busy -> "处理中…"
                ticket == null -> "生成登录二维码"
                else -> "重新生成二维码"
            },
            onClick = onCreate,
            enabled = agreed && !busy,
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 16.dp),
        )
        Text(
            "请使用已登录的 WxLike 设备扫码，二维码仅用于登录",
            style = WxType.tab.copy(color = WxColor.ink4),
            modifier = Modifier.padding(top = 10.dp),
        )
    }
}

@Composable
private fun PasswordLoginForm(
    account: String,
    onAccountChange: (String) -> Unit,
    password: String,
    onPasswordChange: (String) -> Unit,
    busy: Boolean,
    error: String?,
    agreed: Boolean,
    onLogin: () -> Unit,
) {
    Column(Modifier.fillMaxWidth()) {
        Row(
            Modifier
                .fillMaxWidth()
                .height(48.dp)
                .bottomHairline(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxTextField(
                value = account,
                onValueChange = onAccountChange,
                placeholder = "WxLike 号",
                modifier = Modifier.weight(1f),
            )
        }
        Row(
            Modifier
                .fillMaxWidth()
                .height(48.dp)
                .bottomHairline(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxTextField(
                value = password,
                onValueChange = onPasswordChange,
                placeholder = "密码",
                keyboardType = KeyboardType.Password,
                modifier = Modifier.weight(1f),
            )
        }

        if (error != null) {
            Text(
                error,
                style = WxType.caption.copy(color = WxColor.red),
                modifier = Modifier.padding(top = 8.dp),
            )
        }

        WxButtons.WxGreenButton(
            text = if (busy) "登录中…" else "登录",
            onClick = onLogin,
            enabled = agreed && !busy && account.isNotBlank() && password.isNotBlank(),
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 18.dp),
        )
    }
}

/** 扫码轮询状态文案（按 FfiQrPoll.state 原始字符串映射，不写“扫码成功”）。 */
private fun qrStatusText(state: String?): String = when (state) {
    null -> "等待生成二维码"
    "CREATED" -> "待扫描：请使用已登录的 WxLike 设备扫码"
    "SCANNED" -> "已扫描，请在手机上确认登录"
    "APPROVED" -> "已确认，正在兑换会话…"
    "EXPIRED" -> "二维码已过期，请重新生成"
    "REJECTED" -> "登录已被拒绝，请重新生成"
    else -> "当前状态：$state"
}

/** 生成 PKCE code_verifier（base64url 无填充），与旧登录壳一致。 */
private fun newWxPkceVerifier(): String {
    val bytes = ByteArray(32)
    SecureRandom().nextBytes(bytes)
    return Base64.encodeToString(bytes, Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING)
}

/** 本地确定性二维码样式矩阵（25x25，含三个定位角），仅用于视觉占位。 */
private fun wxQrMatrix(seed: String, n: Int): Array<BooleanArray> {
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

/** Canvas 本地绘制的二维码方块（无图片资源、无网络图片）。 */
@Composable
private fun WxQrPlaceholder(
    seed: String,
    modifier: Modifier = Modifier,
    fg: Color = WxColor.ink,
    bg: Color = WxColor.card,
) {
    val n = 25
    val matrix = remember(seed) { wxQrMatrix(seed, n) }
    Canvas(modifier.clip(RoundedCornerShape(8.dp)).background(bg)) {
        val cell = size.minDimension / n
        drawRect(bg)
        val inset = cell * 0.08f
        for (y in 0 until n) {
            for (x in 0 until n) {
                if (matrix[y][x]) {
                    drawRect(
                        color = fg,
                        topLeft = Offset(x * cell + inset, y * cell + inset),
                        size = Size(cell - inset * 2, cell - inset * 2),
                    )
                }
            }
        }
    }
}

/* ================================================================== 我的状态 */

private data class WxStatusOption(val label: String, val emoji: String, val desc: String)

// 本地演示状态选项（PARTIAL：status.* 未进 catalog/FFI/CE，选择仅本地生效）
private val wxStatusOptions: List<WxStatusOption> = listOf(
    WxStatusOption("在忙", "🟢", "专注中"),
    WxStatusOption("摸鱼", "🐟", "偷偷歇会儿"),
    WxStatusOption("出差", "✈️", "在路上"),
    WxStatusOption("加班", "🌙", "今晚晚点回"),
    WxStatusOption("发呆", "💭", "放空一下"),
    WxStatusOption("运动", "🏃", "跑个步"),
    WxStatusOption("旅行", "🧳", "看世界"),
    WxStatusOption("开心", "😄", "今天不错"),
)

private data class WxFriendStatus(val name: String, val emoji: String, val label: String, val time: String)

private val wxFriendStatuses: List<WxFriendStatus> = listOf(
    WxFriendStatus("Anna Chen", "🌿", "在春天里", "2 分钟前"),
    WxFriendStatus("林小满", "📷", "拍照", "18 分钟前"),
    WxFriendStatus("妈妈", "☕", "喝咖啡", "1 小时前"),
)

/**
 * 我的状态（PARTIAL）：v3 列表语言（44dp 顶栏 / page 底 / 白卡 8dp 圆角 / 49dp 行）。
 * 「＋ 新状态」入口 + 本地状态选项 + 可见范围 + 朋友状态；选择为纯本地交互，
 * 发布/可见范围写操作缺 EE-2/CE-5（status.* 未进 catalog/FFI/CE），不伪造“已发布”。
 */
@Composable
fun StatusPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var selected by remember { mutableStateOf<String?>(null) }
    var visibility by remember { mutableStateOf(0) } // 0 公开 1 仅朋友 2 仅自己

    WxScreen {
        WxTopBar("我的状态", onBack = { nav.pop() })
        LazyColumn(
            Modifier.weight(1f).fillMaxWidth(),
            contentPadding = PaddingValues(top = 8.dp, bottom = 20.dp),
        ) {
            // ＋ 新状态入口（状态发布缺 EE-2/CE-5，点击仅本地提示，不伪造已发布）
            item {
                WxCard {
                    Row(
                        Modifier
                            .fillMaxWidth()
                            .height(49.dp)
                            .clickable { toast("演示模式，状态发布未接入（EE-2/CE-5）") }
                            .padding(horizontal = 16.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Icon(WxIcons.Nav.Plus, contentDescription = null, tint = WxColor.green, modifier = Modifier.size(24.dp))
                        Spacer(Modifier.width(12.dp))
                        Text("新状态", style = WxType.rowTitle)
                    }
                }
            }
            item { Spacer(Modifier.height(10.dp)) }

            item { WxButtons.WxSectionBandV3("我的状态") }
            item {
                WxCardGroup {
                    wxStatusOptions.forEach { opt ->
                        WxCell(
                            label = opt.label,
                            sublabel = opt.desc,
                            icon = { Text(opt.emoji, style = WxType.bigTitle) },
                            showChevron = false,
                            onClick = { selected = if (selected == opt.label) null else opt.label },
                            trailing = {
                                if (selected == opt.label) {
                                    Icon(WxIcons.Common.Check, contentDescription = null, tint = WxColor.green, modifier = Modifier.size(18.dp))
                                }
                            },
                        )
                    }
                }
            }
            item { Spacer(Modifier.height(10.dp)) }

            item { WxButtons.WxSectionBandV3("谁可以看") }
            item {
                WxCardGroup {
                    listOf("公开", "仅朋友", "仅自己").forEachIndexed { i, label ->
                        WxCell(
                            label = label,
                            showChevron = false,
                            onClick = { visibility = i },
                            trailing = {
                                Box(
                                    Modifier
                                        .size(18.dp)
                                        .clip(CircleShape)
                                        .border(1.5.dp, if (visibility == i) WxColor.green else WxColor.hairStrong, CircleShape),
                                    contentAlignment = Alignment.Center,
                                ) {
                                    if (visibility == i) {
                                        Box(Modifier.size(9.dp).clip(CircleShape).background(WxColor.green))
                                    }
                                }
                            },
                        )
                    }
                }
            }

            item { Spacer(Modifier.height(10.dp)) }
            item { WxButtons.WxSectionBandV3("朋友的状态") }
            item {
                WxCardGroup {
                    wxFriendStatuses.forEach { fs ->
                        WxCell(
                            label = fs.name,
                            sublabel = "${fs.emoji} ${fs.label} · ${fs.time}",
                            icon = { com.wxlike.mobile.ui.v2.components.WxAvatar(fs.name, size = 40.dp) },
                            showChevron = false,
                            onClick = { toast("演示模式，未接入后端") },
                        )
                    }
                }
            }
            item { Spacer(Modifier.height(20.dp)) }
        }
    }
}

// 旧版 4 列状态网格 StatusOptionCell 已在 v3 改造中移除：状态选项统一为 49dp WxCell 列表行。

/* ================================================================== 我的二维码 */

// 旧版三色名片卡 wxCodeStyles 已在 v3 改造中移除：统一为 200dp 灰块占位 + 昵称/ID。

/**
 * 我的二维码（PARTIAL）：v3 白卡 + 200dp 方形灰块占位（radius 8）+ 昵称/ID + 保存图片按钮。
 * 个人名片码契约缺 EE-5/SE-2，保存仅给「演示数据」toast，不把登录票当名片码。
 */
@Composable
fun MyCodePage(nav: WxNav) {
    val toast = LocalWxToast.current

    WxScreen {
        WxTopBar("我的二维码", onBack = { nav.pop() })
        Column(
            Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(vertical = 10.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            // 白卡：200dp 方形灰块占位 + 昵称/ID（WxCard 自带左右 8dp 外距）
            WxCard {
                Column(
                    Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 20.dp, vertical = 24.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                ) {
                    // 二维码灰块占位：200dp 方形、圆角 8（等价规范 WxPlaceholder：#CED4DA）
                    Box(
                        Modifier
                            .size(200.dp)
                            .clip(RoundedCornerShape(8.dp))
                            .background(WxColor.placeholder),
                    )
                    Spacer(Modifier.height(16.dp))
                    Text(WxMe.name, style = WxType.rowTitle)
                    Text(
                        "ID：${WxMe.account}",
                        style = WxType.idText,
                        modifier = Modifier.padding(top = 4.dp),
                    )
                    Spacer(Modifier.height(12.dp))
                    Text(
                        "扫一扫上面的二维码，加我为朋友",
                        style = WxType.caption,
                        textAlign = TextAlign.Center,
                    )
                }
            }

            Spacer(Modifier.height(16.dp))

            // 个人名片码契约缺 EE-5/SE-2：保存仅给「演示数据」提示，不把登录票当名片码
            WxButtons.WxGreenButton(
                text = "保存图片",
                onClick = { toast("演示数据：保存图片未接入（EE-5/SE-2）") },
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 8.dp),
            )
            Spacer(Modifier.height(20.dp))
        }
    }
}

/* ================================================================== 收藏 */

/** 06 筛选页签模型：[key] 为 null 表示「最近使用」（全部），其余对应 [FavCardUi.filterKey]。 */
private data class WxFavFilterTab(val label: String, val key: String?)

private val wxFavFilterTabs: List<WxFavFilterTab> = listOf(
    WxFavFilterTab("最近使用", null),
    WxFavFilterTab("文件", "file"),
    WxFavFilterTab("链接", "link"),
    WxFavFilterTab("语音", "voice"),
    WxFavFilterTab("小程序", "mini"),
)

/** 06 收藏卡片变体（对应设计稿 4 种：两行标题+图 / 单行标题+图 / 一行标题+小图 / 纯文件无图）。 */
private enum class FavCardVariant { TWO_LINES, ONE_LINE, ONE_LINE_SMALL, FILE_NO_IMAGE }

/**
 * 06 收藏卡片视觉模型：几何/文案按 `ui-design-reference-v3/06-收藏.png` 实测摆放
 * （卡左右 8dp、间距 10dp、圆角 8dp；标题横条高 7dp #CED4DA；右侧 66dp 灰块；
 * 底部「用户」13sp ink2 + 日期 12sp ink3）。分类本地过滤语义沿用旧 wxFavorites，
 * 点击仍只给 toast（收藏增删/搜索缺 EE-2/CE-5）。
 * 来源：docs/ui-v3-spec.md 第 5 节 06；docs/ui-v3-icon-inventory.md IC-06 / BT-06。
 */
private data class FavCardUi(
    val id: String,
    val filterKey: String,
    val variant: FavCardVariant,
    val date: String,
    val barWidths: List<Float>,
    val thumb: Boolean = true,
    val thumbSmall: Boolean = false,
    val fileTag: Boolean = false,
)

private val favoriteCards: List<FavCardUi> = listOf(
    FavCardUi("f1", "link", FavCardVariant.ONE_LINE, "9月28日", listOf(0.42f)),
    FavCardUi("f2", "image", FavCardVariant.ONE_LINE, "7月29日", listOf(0.42f)),
    FavCardUi("f3", "note", FavCardVariant.TWO_LINES, "7月19日", listOf(0.92f, 0.40f)),
    FavCardUi("f4", "file", FavCardVariant.ONE_LINE_SMALL, "2024年8月13日", listOf(0.28f), thumbSmall = true, fileTag = true),
    FavCardUi("f5", "link", FavCardVariant.ONE_LINE, "2024年2月8日", listOf(0.86f)),
    FavCardUi("f6", "file", FavCardVariant.FILE_NO_IMAGE, "2024年1月12日", listOf(0.55f), thumb = false, fileTag = true),
    FavCardUi("f7", "voice", FavCardVariant.ONE_LINE, "2023年12月3日", listOf(0.60f)),
)

/**
 * 收藏（PARTIAL）：06 设计稿 1:1 还原。顶栏返回/居中标题/加号圆；38dp 搜索框；
 * 最近使用/文件/链接/语音/小程序/˅ 横滚筛选（WxFilterTabV3，首项选中加粗）；
 * 卡片列表为本地 mock 视觉模型，分类切换本地过滤，点击仅 toast。
 * 收藏增删/搜索缺 EE-2/CE-5，不冒充已接入。
 */
@Composable
fun FavoritesPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var filterIndex by remember { mutableStateOf(0) }
    var search by remember { mutableStateOf("") }
    val selectedKey = wxFavFilterTabs[filterIndex].key
    val visibleCards = if (selectedKey == null) {
        favoriteCards
    } else {
        favoriteCards.filter { it.filterKey == selectedKey }
    }

    WxScreen {
        WxTopBar(
            title = "收藏",
            onBack = { nav.pop() },
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { toast("演示模式，未接入后端") },
                    icon = WxIcons.Nav.PlusCircle,
                    contentDescription = "新建收藏",
                )
            },
        )

        // 搜索框：白底 38dp、圆角 8、左右 8dp（BT-06-03）。
        WxButtons.WxSearchFieldV3(
            value = search,
            onValueChange = { search = it },
            hint = "搜索",
            height = 38.dp,
            centered = true,
            onClick = { toast("演示模式") },
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 8.dp, vertical = 6.dp),
        )

        // 筛选行：15sp、首项选中加粗、可横向滚动；右端固定下拉箭头（BT-06-04 / IC-06-04）。
        // 外层不加横向 padding：WxFilterTabV3 首项自带 14dp 内边距，标签落在约 14dp（实测 14.4dp）。
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Row(
                modifier = Modifier
                    .weight(1f)
                    .horizontalScroll(rememberScrollState()),
            ) {
                WxButtons.WxFilterTabV3(
                    tabs = wxFavFilterTabs.map { it.label },
                    selectedIndex = filterIndex,
                    onSelect = { filterIndex = it },
                    modifier = Modifier.width(IntrinsicSize.Max),
                )
            }
            WxButtons.WxNavIconButton(
                onClick = { toast("更多筛选 · 演示模式") },
                icon = WxIcons.Nav.ChevronDown,
                iconSize = 18.dp,
                hotZone = 32.dp,
                modifier = Modifier
                    .clip(CircleShape)
                    .background(WxColor.gap),
                contentDescription = "更多筛选",
            )
        }

        if (visibleCards.isEmpty()) {
            WxEmpty(title = "暂无该类型的收藏", desc = "切换其他分类看看")
        } else {
            LazyColumn(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth(),
                // WxCard 自带横向 8dp 外距，这里只给纵向 10dp，避免双重内缩。
                contentPadding = PaddingValues(vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                items(visibleCards, key = { it.id }) { card ->
                    FavoriteCard(card) { toast("演示模式，未接入后端") }
                }
            }
        }
    }
}

/**
 * 06 收藏卡片（BT-06-05/06）：白底 8dp 圆角；左侧 1~2 条 7dp #CED4DA 标题横条，
 * 右侧 66dp 灰块缩略图（小图变体 54×66）；底部「用户」13sp ink2 + 日期 12sp ink3。
 * 卡内几何按 06-收藏.png 实测：标题条左 15dp、缩略图贴右、底行左右 8dp。
 */
@Composable
private fun FavoriteCard(card: FavCardUi, onClick: () -> Unit) {
    WxCard(modifier = Modifier.fillMaxWidth(), radius = WxDimen.cardRadius) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 110.dp)
                .clickable(onClick = onClick)
                .padding(top = 14.dp, bottom = 12.dp),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .padding(start = 15.dp, end = 0.dp),
                verticalAlignment = Alignment.Top,
            ) {
                Column(modifier = Modifier.weight(1f).padding(end = 10.dp)) {
                    card.barWidths.forEachIndexed { index, fraction ->
                        if (index > 0) Spacer(Modifier.height(6.dp))
                        Box(
                            modifier = Modifier
                                .fillMaxWidth(fraction)
                                .height(7.dp)
                                .clip(RoundedCornerShape(3.5.dp))
                                .background(WxColor.placeholder),
                        )
                    }
                    if (card.fileTag) {
                        Spacer(Modifier.height(10.dp))
                        Text(text = "文件", fontSize = 15.sp, color = WxColor.ink)
                    }
                }
                if (card.thumb) {
                    Box(
                        modifier = Modifier
                            .width(if (card.thumbSmall) 54.dp else 66.dp)
                            .height(if (card.thumbSmall) 69.dp else 66.dp)
                            .clip(RoundedCornerShape(WxDimen.radiusSm))
                            .background(WxColor.placeholder),
                    )
                }
            }
            Spacer(Modifier.height(10.dp))
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 6.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(text = "用户", fontSize = 13.sp, color = WxColor.ink2)
                Spacer(Modifier.weight(1f))
                Text(text = card.date, fontSize = 12.sp, color = WxColor.ink3)
            }
        }
    }
}

/* ================================================================== 卡包 */

/**
 * 卡包（PARTIAL）：横向卡面与分组列表为演示数据；绑定/领取/核销缺 EE-2/SE-4，点击仅提示。
 */
@Composable
fun CardsPage(nav: WxNav) {
    val toast = LocalWxToast.current

    WxScreen {
        WxTopBar("卡包", onBack = { nav.pop() })
        if (wxCards.isEmpty()) {
            // 空态：居中 22sp 标题 + 14sp 说明
            Column(
                Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .padding(horizontal = 32.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Text("暂无卡券", style = WxType.bigTitle, textAlign = TextAlign.Center)
                Spacer(Modifier.height(12.dp))
                Text("卡包为空，去发现更多优惠与票证", style = WxType.rowSub, textAlign = TextAlign.Center)
            }
        } else {
            // 卡券列表：白卡 8dp 圆角 / 8dp 外距，左 40dp 灰块图标 + 17sp 标题 + 14sp 副标题 + 右侧「去使用」
            LazyColumn(
                Modifier.weight(1f).fillMaxWidth(),
                contentPadding = PaddingValues(top = 10.dp, bottom = 20.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                items(wxCards, key = { it.id }) { card ->
                    WxCard {
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .clickable { toast("演示模式，卡包核销未接入（EE-2/SE-4）") }
                                .padding(horizontal = 16.dp, vertical = 12.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(
                                Modifier
                                    .size(40.dp)
                                    .clip(RoundedCornerShape(6.dp))
                                    .background(WxColor.placeholder),
                            )
                            Spacer(Modifier.width(12.dp))
                            Column(Modifier.weight(1f)) {
                                Text(
                                    card.name,
                                    style = WxType.rowTitle,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                )
                                Text(
                                    card.sub,
                                    style = WxType.rowSub,
                                    maxLines = 1,
                                    overflow = TextOverflow.Ellipsis,
                                    modifier = Modifier.padding(top = 2.dp),
                                )
                            }
                            Spacer(Modifier.width(8.dp))
                            WxButtons.WxAddButton(text = "去使用", onClick = {
                                toast("演示模式，卡包核销未接入（EE-2/SE-4）")
                            })
                        }
                    }
                }
            }
        }
    }
}

/* ================================================================== 表情 */

/** 09 轮播横幅占位模型：灰底 + 令牌纯色渐变（不复制第三方表情图），左下 15sp 白字标签。 */
private data class StickerBanner(val label: String, val c1: Color, val c2: Color)

private val stickerBanners: List<StickerBanner> = listOf(
    StickerBanner("精选表情 · 第一弹", WxColor.blue, WxColor.green),
    StickerBanner("精选表情 · 第二弹", WxColor.orange, WxColor.red),
    StickerBanner("精选表情 · 第三弹", WxColor.greenCard, WxColor.blue),
)

/**
 * 精选表情（PARTIAL）：09 设计稿 1:1 还原。
 * 顶栏双页签（精选表情选中 17sp SemiBold + 3dp 黑下划线 / 更多表情 ink2）+ 右 •••；
 * 32dp 搜索框；304×160dp 横向轮播（第二张露 40dp，灰块+渐变占位）；
 * 「精选」13sp section；白色列表卡 72dp 行、56dp 灰块、17sp 名称、WxAddButton。
 * 添加/发送缺 EE-2/CE-5（sticker.* 未进 catalog/FFI/CE），点击仅本地 toast。
 */
@Composable
fun StickersPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var tabIndex by remember { mutableStateOf(0) }
    var search by remember { mutableStateOf("") }
    val stickerNames = wxStickers

    WxScreen {
        // 顶栏：左返回 + 居中双页签 + 右 •••（BT-09-01/02/04）。
        // WxTopBar 标题仅支持 String、无法放双页签，故用页面私有导航行（仍只引用 WxButtons 图标按钮）。
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(WxDimen.navHeight)
                .background(WxColor.page)
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxButtons.WxNavIconButton(
                onClick = { nav.pop() },
                icon = WxIcons.Nav.Back,
                contentDescription = "返回",
            )
            Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.Center) {
                WxButtons.WxSegmentTab(
                    tabs = listOf("精选表情", "更多表情"),
                    selectedIndex = tabIndex,
                    onSelect = { tabIndex = it },
                    underlineWidth = 78.dp,
                )
            }
            WxButtons.WxNavIconButton(
                onClick = { toast("更多 · 演示模式") },
                icon = WxIcons.Nav.More,
                contentDescription = "更多",
            )
        }

        // 搜索框：32dp、WxColor.field 浅灰底、居中只读、左右 8dp（BT-09-03）。
        WxButtons.WxSearchFieldV3(
            value = search,
            onValueChange = { search = it },
            hint = "搜索",
            height = 32.dp,
            bg = WxColor.field,
            centered = true,
            onClick = { toast("演示模式") },
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 8.dp, vertical = 6.dp),
        )

        // 横向轮播：卡宽 304dp、高 160dp、圆角 8dp；首项左 8dp、间距 8dp，第二张露 40dp。
        LazyRow(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 6.dp),
            contentPadding = PaddingValues(horizontal = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            items(stickerBanners, key = { it.label }) { banner ->
                StickerBannerCard(banner) { toast("演示模式，未接入后端") }
            }
        }

        Text(
            text = "精选",
            style = WxType.section,
            modifier = Modifier.padding(start = 16.dp, top = 14.dp, bottom = 10.dp),
        )

        // 白色列表卡占满剩余高度（设计稿白卡延伸至屏幕底部），卡内 LazyColumn 可纵向滚动。
        WxCard(modifier = Modifier.weight(1f).fillMaxWidth()) {
            LazyColumn(modifier = Modifier.fillMaxSize()) {
                itemsIndexed(stickerNames, key = { _, name -> name }) { index, name ->
                    StickerListRow(
                        name = name,
                        showDivider = index < stickerNames.size - 1,
                        onAdd = { toast("已添加「$name」· 仅本地演示") },
                    )
                }
            }
        }
    }
}

/** 09 轮播卡（BT-09-06）：304×160dp、8dp 圆角、灰底 + 令牌渐变、左下 15sp 白字标签。 */
@Composable
private fun StickerBannerCard(banner: StickerBanner, onClick: () -> Unit) {
    Box(
        modifier = Modifier
            .width(304.dp)
            .height(160.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(WxColor.placeholder)
            .clickable(onClick = onClick),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(
                    Brush.linearGradient(
                        listOf(banner.c1.copy(alpha = 0.55f), banner.c2.copy(alpha = 0.55f)),
                    ),
                ),
        )
        Text(
            text = banner.label,
            fontSize = 15.sp,
            color = WxColor.white,
            modifier = Modifier
                .align(Alignment.BottomStart)
                .padding(12.dp),
        )
    }
}

/** 09 精选列表行（BT-09-06）：72dp 高、56dp 灰块（radius 6）、17sp 名称、右侧 WxAddButton；分割线从 88dp 起。 */
@Composable
private fun StickerListRow(name: String, showDivider: Boolean, onAdd: () -> Unit) {
    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(72.dp)
                .padding(horizontal = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(56.dp)
                    .clip(RoundedCornerShape(WxDimen.radiusSm))
                    .background(WxColor.placeholder),
            )
            Spacer(Modifier.width(16.dp))
            Text(
                text = name,
                style = WxType.rowTitle,
                maxLines = 1,
                modifier = Modifier.weight(1f),
            )
            WxButtons.WxAddButton(onClick = onAdd)
        }
        if (showDivider) {
            // WxCard 内容区已内缩 8dp，相对内容再 inset 80dp → 屏幕 88dp。
            WxDivider(insetStart = 80.dp)
        }
    }
}

/* ================================================================== 设置 */

/**
 * 设置（PARTIAL）：11 设计稿 1:1 还原。
 * 顶栏返回/居中「设置」；32dp 搜索框（左右 16dp，与行标签对齐，实测 14.4dp）；
 * 账号/通用/功能三组 WxSectionBandV3（31dp #ECECEC）+ WxCardGroup 白卡，行高 49dp、
 * 17sp、右 chevron、分割线 16dp 起；末组末尾新增「关于与演示数据」打开 WxSheet。
 * 退出登录为 REAL 动作（repo.logout() → nav.reset(LOGIN)），保留在 Sheet 底部。
 */
@Composable
fun SettingsPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()
    var search by remember { mutableStateOf("") }
    var showAbout by remember { mutableStateOf(false) }

    WxScreen {
        WxTopBar("设置", onBack = { nav.pop() })
        LazyColumn(Modifier.weight(1f).fillMaxWidth()) {
            item {
                WxButtons.WxSearchFieldV3(
                    value = search,
                    onValueChange = { search = it },
                    hint = "搜索",
                    height = 32.dp,
                    centered = true,
                    onClick = { toast("演示模式") },
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = 16.dp, vertical = 8.dp),
                )
            }
            item { WxButtons.WxSectionBandV3("账号") }
            item {
                WxCardGroup {
                    WxCell("个人资料", onClick = { nav.push(WxPage.PROFILE_EDIT) })
                    WxCell("账号安全", onClick = { nav.push(WxPage.ACCOUNT_SECURITY) })
                    WxCell("个人信息与权限", onClick = { nav.push(WxPage.PRIVACY_PERMISSIONS) })
                }
            }
            item { WxButtons.WxSectionBandV3("通用") }
            item {
                WxCardGroup {
                    WxCell("通知", onClick = { nav.push(WxPage.NOTIFICATION_SETTINGS) })
                    WxCell("界面与显示", onClick = { nav.push(WxPage.DISPLAY_SETTINGS) })
                    WxCell("朋友权限", onClick = { nav.push(WxPage.FRIEND_PERMISSIONS) })
                    WxCell("存储空间", onClick = { nav.push(WxPage.STORAGE) })
                    WxCell("更多", onClick = { nav.push(WxPage.MORE_SETTINGS) })
                    WxCell("其他功能", onClick = { nav.push(WxPage.SETTINGS_OTHER) })
                }
            }
            item { WxButtons.WxSectionBandV3("功能") }
            item {
                WxCardGroup {
                    WxCell("聊天", onClick = { nav.push(WxPage.CHAT_SETTINGS) })
                    WxCell("音视频通话", onClick = { nav.push(WxPage.AV_CALL_SETTINGS) })
                    WxCell("聊天记录管理", onClick = { nav.push(WxPage.CHAT_HISTORY) })
                    WxCell("支付消息", onClick = { nav.push(WxPage.PAY_CHAT) })
                    WxCell("插件功能", onClick = { toast("演示模式，未接入后端") })
                    WxCell("关于与演示数据", onClick = { showAbout = true })
                }
            }
            item { Spacer(Modifier.height(16.dp)) }
        }
    }

    if (showAbout) {
        AboutDemoSheet(
            hasRepo = repo != null,
            onDismiss = { showAbout = false },
            onLogout = {
                scope.launch {
                    runCatching { repo?.logout() }
                    nav.reset(WxPage.LOGIN)
                }
            },
        )
    }
}

/** 「关于与演示数据」Sheet 单行：路由名 + 能力说明 + REAL/PARTIAL/DEMO 徽标。 */
private data class RouteStatus(val page: WxPage, val status: String, val note: String)

/**
 * 30 个路由能力状态硬编码结论表。
 * 来源：docs/ui-v2-contract-matrix.md 第 1 节 27 行（REAL 3：CHATS/CHAT/LOGIN；
 * PARTIAL 23：除 DISCOVER 外的其余现有路由；DEMO 1：DISCOVER 为 DEMO-ONLY 纯本地导航）；
 * 另按 docs/ui-v3-spec.md 第 8 节补 3 个 v3 新增路由 MOMENTS_HOME/SHOP_CARDS/STICKER_WORK，
 * 它们无后端契约，按 DEMO（纯本地 UI）处理。状态不实时查询，仅作演示说明。
 */
private val routeStatusTable: List<RouteStatus> = listOf(
    RouteStatus(WxPage.CHATS, "REAL", "会话列表主链路 FFI+CE+SE 已接通"),
    RouteStatus(WxPage.CHAT, "REAL", "文本/图片收发主链路齐备"),
    RouteStatus(WxPage.CONTACTS, "PARTIAL", "CE 缺；FFI 仅通用通道，SE/契约齐备"),
    RouteStatus(WxPage.PROFILE, "PARTIAL", "EE+CE+DE 缺；SE 读端点有"),
    RouteStatus(WxPage.NEWFRIENDS, "PARTIAL", "CE 缺；FFI 仅通用通道"),
    RouteStatus(WxPage.OFFICIAL, "PARTIAL", "EE+CE+DE 缺；SE 有"),
    RouteStatus(WxPage.DISCOVER, "DEMO", "纯本地导航枢纽（矩阵 MISSING/DEMO-ONLY）"),
    RouteStatus(WxPage.MOMENTS, "PARTIAL", "EE+CE+DE 缺；SE+契约有"),
    RouteStatus(WxPage.CHANNELS, "PARTIAL", "EE+CE+DE 缺；SE 有"),
    RouteStatus(WxPage.MINI, "PARTIAL", "EE+CE+DE 缺；SE+契约有"),
    RouteStatus(WxPage.SEARCH, "PARTIAL", "CE 缺；FFI 仅通用通道"),
    RouteStatus(WxPage.SCAN, "PARTIAL", "EE+CE 缺；现有 FFI 仅登录扫码"),
    RouteStatus(WxPage.READING, "PARTIAL", "EE+CE+DE 缺；SE 有"),
    RouteStatus(WxPage.LOCATION, "PARTIAL", "SE+EE+CE+DE 全缺；仅契约与未挂载模块"),
    RouteStatus(WxPage.ME, "PARTIAL", "CE+DE 缺；仅 user_id 与退出登录可用"),
    RouteStatus(WxPage.STATUS, "PARTIAL", "EE+CE+DE 缺；SE 有"),
    RouteStatus(WxPage.MYCODE, "PARTIAL", "EE+CE 缺；SE 部分（登录票≠个人名片码）"),
    RouteStatus(WxPage.FAVORITES, "PARTIAL", "EE+CE+DE 缺；SE+契约有"),
    RouteStatus(WxPage.CARDS, "PARTIAL", "EE+CE+DE 缺；SE 经通用 action 挂载"),
    RouteStatus(WxPage.STICKERS, "PARTIAL", "EE+CE+DE 缺；SE 有"),
    RouteStatus(WxPage.SETTINGS, "PARTIAL", "CE+DE 缺；仅退出登录为 REAL 动作"),
    RouteStatus(WxPage.LOGIN, "REAL", "密码/短信/扫码三流程 FFI+CE+SE 齐备"),
    RouteStatus(WxPage.WALLET, "PARTIAL", "EE+CE+DE 缺；SE+契约有"),
    RouteStatus(WxPage.PAY, "PARTIAL", "EE+CE+DE 缺；SE+契约有"),
    RouteStatus(WxPage.TRANSFER, "PARTIAL", "EE+CE+DE 缺；SE+契约有"),
    RouteStatus(WxPage.REDPACKET, "PARTIAL", "EE+CE+DE 缺；SE+契约有"),
    RouteStatus(WxPage.CALL, "PARTIAL", "EE+CE+DE 缺；SE 信令两套、媒体面待补"),
    RouteStatus(WxPage.MOMENTS_HOME, "DEMO", "v3 新增路由；纯本地 UI，无后端契约"),
    RouteStatus(WxPage.SHOP_CARDS, "DEMO", "v3 新增路由；纯本地 UI，无后端契约"),
    RouteStatus(WxPage.STICKER_WORK, "DEMO", "v3 新增路由；纯本地 UI，无后端契约"),
)

@Composable
private fun StatusBadge(text: String, color: Color) {
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(4.dp))
            .background(color.copy(alpha = 0.12f))
            .padding(horizontal = 8.dp, vertical = 3.dp),
    ) {
        Text(text = text, fontSize = 11.sp, color = color, fontWeight = FontWeight.Medium)
    }
}

@Composable
private fun RouteStatusRow(item: RouteStatus) {
    val color = when (item.status) {
        "REAL" -> WxColor.green
        "PARTIAL" -> WxColor.orange
        else -> WxColor.ink3
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(text = item.page.title, fontSize = 15.sp, color = WxColor.ink, maxLines = 1)
            Text(
                text = item.note,
                fontSize = 11.sp,
                color = WxColor.ink3,
                maxLines = 2,
                modifier = Modifier.padding(top = 2.dp),
            )
        }
        Spacer(Modifier.width(10.dp))
        StatusBadge(text = item.status, color = color)
    }
}

/** 「关于与演示数据」底部 Sheet：30 路由状态表 + 保留 REAL 退出登录动作。 */
@Composable
private fun AboutDemoSheet(hasRepo: Boolean, onDismiss: () -> Unit, onLogout: () -> Unit) {
    WxSheet(visible = true, onDismiss = onDismiss) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 8.dp, top = 14.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(text = "关于与演示数据", style = WxType.navTitle, modifier = Modifier.weight(1f))
            WxButtons.WxNavIconButton(
                onClick = onDismiss,
                icon = WxIcons.Nav.Close,
                iconSize = 18.dp,
                hotZone = 32.dp,
                contentDescription = "关闭",
            )
        }
        Text(
            text = "数据源：docs/ui-v2-contract-matrix.md 第 1 节 27 行结论（REAL 3 / PARTIAL 23 / DEMO 1），外加 ui-v3-spec.md 第 8 节 3 个 v3 新增路由（DEMO）。状态为本地硬编码结论表，不实时查询。",
            fontSize = 11.sp,
            color = WxColor.ink3,
            modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 16.dp, bottom = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            StatusBadge(text = "REAL 3", color = WxColor.green)
            StatusBadge(text = "PARTIAL 23", color = WxColor.orange)
            StatusBadge(text = "DEMO 4", color = WxColor.ink3)
        }
        LazyColumn(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(max = 520.dp),
        ) {
            items(routeStatusTable, key = { it.page.name }) { item ->
                RouteStatusRow(item)
            }
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable(onClick = onLogout)
                .padding(vertical = 14.dp),
            horizontalArrangement = Arrangement.Center,
        ) {
            Text(
                text = if (hasRepo) "退出登录（REAL · repo.logout()）" else "退出登录（本地跳转 · 未连接核心）",
                fontSize = 15.sp,
                color = WxColor.red,
            )
        }
    }
}
