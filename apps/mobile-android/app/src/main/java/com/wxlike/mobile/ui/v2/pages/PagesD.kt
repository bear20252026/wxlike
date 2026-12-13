package com.wxlike.mobile.ui.v2.pages

import android.util.Base64
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items as rowItems
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.data.BuiltInEmoji
import com.wxlike.mobile.ui.v2.LocalWxRepository
import com.wxlike.mobile.ui.v2.WxBrand
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxCard
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxCardGroup
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.components.WxTextField
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.security.SecureRandom
import uniffi.wxlike_ffi.FfiQrTicket
import uniffi.wxlike_ffi.FfiSmsChallenge
import uniffi.wxlike_ffi.OutboxSummary
import uniffi.wxlike_ffi.LiveState
import com.wxlike.mobile.WxlikeApp
import androidx.compose.ui.platform.LocalContext
import androidx.compose.runtime.collectAsState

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
 * 登录页：短信验证码 / 扫码登录 / 账号密码三条链路。
 * 数据来源：repo != null 时调用 loginSmsChallenge/loginSmsVerify/loginSmsResend、
 * qrCreate/qrPoll/qrExchange、login；repo == null 时显示核心未就绪错误，不伪造任何成功。
 *
 * BLOCKED（交接，本轮未改实现）：扫码登录二维码生成（WxQrPlaceholder，见本文件 543/691/723 行）
 * 与扫码登录流程由扫码/同步代理接管，缺 FFI scanText/scanImageBase64/scanConfirm/qrEncode
 * 与真机相机验证；矩阵中本页按交接口径标 BLOCKED，不记 REAL/PARTIAL。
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
            smsError = "本地核心未就绪，无法发起真实登录，请重启应用或检查安装包"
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
            smsError = "本地核心未就绪，无法登录，请重启应用或检查安装包"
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
            qrError = "本地核心未就绪，无法生成登录二维码，请重启应用或检查安装包"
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
            pwdError = "本地核心未就绪，无法登录，请重启应用或检查安装包"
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

            if (repo == null) {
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

/**
 * 我的状态（BLOCKED）：status.* 无 FFI 方法、服务端无路由、无图片/视频媒体平面。
 * 不渲染任何伪造状态条目，发布/可见范围等写操作禁用并说明缺失层。
 */
@Composable
fun StatusPage(nav: WxNav) {
    WxBlockedScreen(
        title = "状态",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 status.* 方法（发布/可见范围/朋友状态均未导出）；服务端无状态路由；无图片/视频媒体平面。",
        detail = "当前版本不渲染任何演示状态，也不提供发布、点赞等写操作。",
        blockedRows = listOf(
            "发布新状态" to "发布缺 FFI status.create 与媒体平面，当前不可用",
            "朋友状态" to "状态列表缺 FFI status.list 与服务端路由，当前不可用",
        ),
    )
}

/* ================================================================== 我的二维码 */

// 旧版三色名片卡 wxCodeStyles 已在 v3 改造中移除：统一为 200dp 灰块占位 + 昵称/ID。

/**
 * 我的二维码（PARTIAL）：v3 白卡 + 200dp 方形灰块占位（radius 8）+ 昵称/ID + 保存图片按钮。
 * 个人名片码契约缺 EE-5/SE-2，保存仅给「演示数据」toast，不把登录票当名片码。
 */
@Composable
fun MyCodePage(nav: WxNav) {
    val toast = LocalWxToast.current
    val repo = LocalWxRepository.current
    var myName by remember { mutableStateOf("") }
    var myId by remember { mutableStateOf("") }
    // 个人名片码本身由扫码/同步代理接管（qrEncode/真机相机）；此处仅把昵称/ID 从已删除的演示对象改为真实 me()。
    LaunchedEffect(repo) {
        val r = repo ?: return@LaunchedEffect
        runCatching { r.me() }.onSuccess {
            myName = it.name
            myId = it.userId
        }
    }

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
                    Text(myName.ifBlank { "我" }, style = WxType.rowTitle)
                    Text(
                        "ID：${myId.ifBlank { "未登录" }}",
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

/**
 * 收藏（BLOCKED）：favorite.* 无 FFI 方法、服务端无路由、无收藏媒体平面。
 * 不渲染任何伪造收藏条目，分类筛选/删除等写操作禁用并说明原因。
 */
@Composable
fun FavoritesPage(nav: WxNav) {
    WxBlockedScreen(
        title = "收藏",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 favorite.* 方法（列表/新增/删除均未导出）；服务端无收藏路由；无收藏媒体平面。",
        detail = "当前版本不渲染任何演示收藏条目，也不提供收藏、删除等写操作。",
        blockedRows = listOf(
            "收藏文章/图片" to "收藏缺 FFI favorite.create 与媒体平面，当前不可用",
            "删除收藏" to "删除缺 FFI favorite.delete 与服务端路由，当前不可用",
        ),
    )
}

/* ================================================================== 卡包 */

/**
 * 卡包（BLOCKED）：card.* 无 FFI 方法、服务端无卡券/核销路由、无卡券媒体平面。
 * 不渲染任何伪造卡券，领取/核销等写操作禁用并说明原因。
 */
@Composable
fun CardsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "卡包",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 card.* 方法（卡券列表/领取/核销均未导出）；服务端无卡券路由；无卡券媒体平面。",
        detail = "当前版本不渲染任何演示卡券，也不提供领取、核销等写操作。",
        blockedRows = listOf(
            "领取卡券" to "领取缺 FFI card.claim 与服务端路由，当前不可用",
            "出示付款码/核销" to "核销缺 FFI card.verify 与支付媒体平面，当前不可用",
        ),
    )
}

/* ================================================================== 表情 */

/**
 * 表情：本地内置表情包（不依赖 sticker.* / 服务端资源路由）。
 *
 * 图片在 res/drawable-nodpi，清单在 res/values/builtin_emoji.xml；APK 安装后即可离线显示。
 * 聊天页点选后进入草稿，多个表情合并为同一条 text 消息发送；这里展示最近使用与全部表情。
 */
@Composable
fun StickersPage(nav: WxNav) {
    val context = LocalContext.current
    val emojiIds = remember(context) { BuiltInEmoji.items(context) }
    val recent = remember(context) { BuiltInEmoji.recent(context) }

    WxScreen(bg = WxColor.pageBg) {
        WxTopBar("表情", onBack = { nav.pop() })

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "表情",
                style = WxType.body.copy(fontWeight = androidx.compose.ui.text.font.FontWeight.Medium),
                color = WxColor.ink,
            )
            Text(
                text = " · ${emojiIds.size} 个 · 已随安装包内置",
                style = WxType.caption.copy(color = WxColor.ink3),
                modifier = Modifier.padding(start = 2.dp),
            )
        }

        Text(
            text = "最近使用",
            style = WxType.caption.copy(color = WxColor.ink2),
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
        )
        if (recent.isEmpty()) {
            Text(
                text = "在聊天里点选表情后会出现在这里",
                style = WxType.caption.copy(fontSize = 10.sp, color = WxColor.ink3),
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            )
        } else {
            LazyRow(
                modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
                contentPadding = PaddingValues(horizontal = 16.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                rowItems(recent, key = { it }) { resId ->
                    Box(
                        modifier = Modifier
                            .size(44.dp)
                            .clip(RoundedCornerShape(10.dp))
                            .background(WxColor.white)
                            .padding(5.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Image(
                            painter = painterResource(resId),
                            contentDescription = BuiltInEmoji.label(context, resId),
                            modifier = Modifier.fillMaxSize(),
                            contentScale = ContentScale.Fit,
                        )
                    }
                }
            }
        }

        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = "所有表情",
                style = WxType.caption.copy(color = WxColor.ink2),
            )
            Text(
                text = " · ${emojiIds.size} 个",
                style = WxType.caption.copy(fontSize = 10.sp, color = WxColor.ink3),
            )
        }

        LazyVerticalGrid(
            columns = GridCells.Fixed(6),
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
            contentPadding = PaddingValues(start = 12.dp, end = 12.dp, bottom = 12.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            items(emojiIds, key = { it }) { resId ->
                Box(
                    modifier = Modifier
                        .aspectRatio(1f)
                        .clip(RoundedCornerShape(12.dp))
                        .background(WxColor.white)
                        .padding(7.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Image(
                        painter = painterResource(resId),
                        contentDescription = BuiltInEmoji.label(context, resId),
                        modifier = Modifier.fillMaxSize(),
                        contentScale = ContentScale.Fit,
                    )
                }
            }
        }

        Text(
            text = "在聊天输入栏点表情按钮，可连续选择多个；发送时合并为一条表情消息，不依赖网络下载。",
            style = WxType.caption.copy(color = WxColor.ink3),
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 16.dp, vertical = 10.dp),
        )
    }
}

/* ================================================================== 设置 */

/**
 * 设置（PARTIAL）：
 * - REAL：退出登录（repo.logout()，成功才跳转，失败透出真实错误）、服务器地址只读展示、
 *   连接态只读展示、发件箱状态读取与手动补发（repo.outboxStatus/flushOutbox）。
 * - 其余二级页均为 BLOCKED（见 IntegrationMatrix 与各页 WxBlockedScreen）。
 * 搜索框为诚实占位：设置项检索无 FFI/服务端通道，点击只说明原因，不产生假结果。
 */
@Composable
fun SettingsPage(nav: WxNav) {
    val repo = LocalWxRepository.current
    val toast = LocalWxToast.current
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val baseUrl = remember {
        (context.applicationContext as? WxlikeApp)?.container?.config?.baseUrl.orEmpty()
    }
    val liveState by if (repo != null) {
        repo.liveState.collectAsState()
    } else {
        remember { mutableStateOf<LiveState?>(null) }
    }

    var search by remember { mutableStateOf("") }
    var showMatrix by remember { mutableStateOf(false) }

    var outbox by remember { mutableStateOf<OutboxSummary?>(null) }
    var outboxError by remember { mutableStateOf<String?>(null) }
    var outboxBusy by remember { mutableStateOf(false) }
    var outboxRefresh by remember { mutableStateOf(0) }
    var flushMsg by remember { mutableStateOf<String?>(null) }

    var loggingOut by remember { mutableStateOf(false) }
    var logoutError by remember { mutableStateOf<String?>(null) }

    LaunchedEffect(repo, outboxRefresh) {
        val r = repo ?: return@LaunchedEffect
        outboxBusy = true
        outboxError = null
        runCatching { r.outboxStatus() }
            .onSuccess { outbox = it }
            .onFailure { outboxError = it.message ?: it.toString() }
        outboxBusy = false
    }

    fun flushOutbox() {
        val r = repo ?: run {
            outboxError = "核心未就绪，无法补发"
            return
        }
        scope.launch {
            outboxBusy = true
            outboxError = null
            flushMsg = null
            runCatching { r.flushOutbox() }
                .onSuccess { report ->
                    flushMsg = "已补发：发送 ${report.sent}，重试 ${report.retrying}，失败 ${report.failed}"
                    outboxRefresh += 1
                }
                .onFailure { outboxError = it.message ?: it.toString() }
            outboxBusy = false
        }
    }

    fun doLogout() {
        val r = repo ?: run {
            logoutError = "核心未就绪，无法登出"
            return
        }
        scope.launch {
            loggingOut = true
            logoutError = null
            runCatching { r.logout() }
                .onSuccess { nav.reset(WxPage.LOGIN) }
                .onFailure { logoutError = it.message ?: it.toString() }
            loggingOut = false
        }
    }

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
                    onClick = { toast("设置项搜索未接入：无设置检索 FFI/服务端路由") },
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
                    WxCell("插件功能", onClick = { toast("插件功能未接入：FFI 无插件/扩展方法，服务端无路由") })
                    WxCell("版本与接入状态", onClick = { showMatrix = true })
                }
            }
            item { WxButtons.WxSectionBandV3("连接与同步") }
            item {
                WxCardGroup {
                    WxCell(
                        label = "服务器地址",
                        sublabel = baseUrl.ifBlank { "未配置" },
                        showChevron = false,
                        onClick = null,
                    )
                    WxCell(
                        label = "连接状态",
                        sublabel = liveStateLabel(liveState, repo != null),
                        showChevron = false,
                        onClick = null,
                    )
                    WxCell(
                        label = "发件箱",
                        sublabel = when {
                            outboxBusy && outbox == null -> "加载中…"
                            outboxError != null -> "错误：${outboxError}"
                            outbox != null -> "待发 ${outbox!!.pending} · 失败 ${outbox!!.failed}"
                            else -> "暂无状态（点击刷新）"
                        },
                        onClick = { outboxRefresh += 1 },
                    )
                    WxCell(
                        label = "立即补发",
                        sublabel = flushMsg ?: "将发送队列中的消息重新提交（flushOutbox）",
                        onClick = { flushOutbox() },
                    )
                    if (logoutError != null) {
                        WxCell(
                            label = "登出错误",
                            sublabel = logoutError,
                            showChevron = false,
                            onClick = null,
                        )
                    }
                    WxCell(
                        label = "退出登录",
                        sublabel = if (loggingOut) "正在退出…" else "repo.logout() 真实登出，成功后返回登录页",
                        onClick = { if (!loggingOut) doLogout() },
                    )
                }
            }
            item { Spacer(Modifier.height(16.dp)) }
        }
    }

    if (showMatrix) {
        IntegrationStatusSheet(onDismiss = { showMatrix = false })
    }
}

/** 连接态枚举 → 中文可读标签；核心未就绪/未知均明确标注，不伪造“已连接”。 */
private fun liveStateLabel(state: LiveState?, hasRepo: Boolean): String = when {
    !hasRepo -> "核心未就绪"
    state == null -> "连接状态未知"
    state == LiveState.ONLINE -> "已连接（ONLINE）"
    state == LiveState.OFFLINE -> "离线（OFFLINE）"
    state == LiveState.SIGNED_OUT -> "未登录（SIGNED_OUT）"
    else -> state.name
}

