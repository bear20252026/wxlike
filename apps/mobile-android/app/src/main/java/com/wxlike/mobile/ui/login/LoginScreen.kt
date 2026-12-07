package com.wxlike.mobile.ui.login

import android.util.Base64
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.ServerConfig
import kotlinx.coroutines.launch
import java.security.SecureRandom
import uniffi.wxlike_ffi.FfiQrTicket
import uniffi.wxlike_ffi.FfiSmsChallenge

/**
 * 登录页：短信验证码 + 扫码登录 + 账号密码（WxlikeClient 真实 identity/凭据动作）。
 *
 * 诚实口径：
 *  - 短信通道未配置时，服务端 identity 适配器 fail-closed 返回真实 501/错误帧，
 *    这里原样展示，**不生成假验证码**；
 *  - QR 票由 qrLoginCreate 真实创建；本壳不内置二维码位图编码器，故展示票号/轮询状态，
 *    不伪造二维码图片；轮询到 approved 后 qrLoginExchange 兑换会话。
 */
@Composable
fun LoginScreen(
    repository: CoreRepository,
    config: ServerConfig,
    onLoggedIn: () -> Unit,
    onReopenCore: () -> Unit,
) {
    val scope = rememberCoroutineScope()

    var serverUrl by remember { mutableStateOf(config.baseUrl) }
    var phone by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    var challengeId by remember { mutableStateOf<String?>(null) }
    var smsInfo by remember { mutableStateOf<FfiSmsChallenge?>(null) }
    var qrTicket by remember { mutableStateOf<FfiQrTicket?>(null) }
    var qrVerifier by remember { mutableStateOf<String?>(null) }
    var qrPollState by remember { mutableStateOf<String?>(null) }
    var accountName by remember { mutableStateOf("") }
    var accountPassword by remember { mutableStateOf("") }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var info by remember { mutableStateOf<String?>(null) }

    fun runAction(block: suspend () -> Unit) {
        scope.launch {
            busy = true
            error = null
            try {
                block()
            } catch (e: CoreFailure) {
                error = e.message ?: e.toString()
            } catch (t: Throwable) {
                error = t.message ?: t.toString()
            } finally {
                busy = false
            }
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text("WxLike 原生壳登录", style = androidx.compose.material3.MaterialTheme.typography.headlineSmall)

        // 服务端配置
        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("服务端", style = androidx.compose.material3.MaterialTheme.typography.titleSmall)
                OutlinedTextField(
                    value = serverUrl,
                    onValueChange = { serverUrl = it },
                    label = { Text("Base URL（http://10.0.2.2:8099 或局域网 IP）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                RowButtons(
                    primary = "保存地址并重开核心",
                    onPrimary = {
                        config.baseUrl = serverUrl
                        onReopenCore()
                    },
                )
            }
        }

        // 短信登录
        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("短信验证码登录", style = androidx.compose.material3.MaterialTheme.typography.titleSmall)
                OutlinedTextField(
                    value = phone,
                    onValueChange = { phone = it },
                    label = { Text("手机号（含国家码，如 13800138000）") },
                    singleLine = true,
                    keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(keyboardType = KeyboardType.Phone),
                    modifier = Modifier.fillMaxWidth(),
                )
                RowButtons(
                    primary = if (challengeId == null) "获取验证码" else "重新发送",
                    onPrimary = {
                        if (phone.isBlank()) {
                            error = "请先填写手机号"
                            return@RowButtons
                        }
                        runAction {
                            val challenge = if (challengeId == null) {
                                repository.loginSmsChallenge(phone)
                            } else {
                                repository.loginSmsResend(challengeId!!, phone)
                            }
                            challengeId = challenge.challengeId
                            smsInfo = challenge
                            info = "挑战已创建：${challenge.maskedPhone}，投递=${challenge.delivery}"
                        }
                    },
                )
                smsInfo?.let { c ->
                    Text(
                        "challenge=${c.challengeId.take(12)}… 有效期 ${c.expiresAtMs}ms，" +
                            "重发间隔 ${c.resendAfterMs}ms，剩余尝试 ${c.attemptsLeft}",
                        style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
                    )
                }
                OutlinedTextField(
                    value = code,
                    onValueChange = { code = it },
                    label = { Text("6 位验证码") },
                    singleLine = true,
                    keyboardOptions = androidx.compose.foundation.text.KeyboardOptions(keyboardType = KeyboardType.Number),
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(
                    onClick = {
                        val cid = challengeId
                        if (cid == null || code.isBlank()) {
                            error = "请先获取验证码并填写"
                            return@Button
                        }
                        runAction {
                            repository.loginSmsVerify(cid, code)
                            onLoggedIn()
                        }
                    },
                    enabled = !busy,
                    modifier = Modifier.fillMaxWidth(),
                ) { Text("校验并登录") }
            }
        }

        // 扫码登录
        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("扫码登录（发起端）", style = androidx.compose.material3.MaterialTheme.typography.titleSmall)
                Text(
                    "本壳作为登录发起端：建票 → 轮询 → 兑换。二维码位图需 ZXing 等编码器，" +
                        "当前展示真实票号与轮询状态，不伪造二维码图片。",
                    style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
                )
                RowButtons(
                    primary = if (qrTicket == null) "生成登录票" else "重新生成",
                    onPrimary = {
                        runAction {
                            val ticket = repository.qrCreate()
                            qrTicket = ticket
                            qrVerifier = newPkceVerifier()
                            qrPollState = null
                            info = "qr_id=${ticket.qrId}，有效期 ${ticket.expiresAt}ms，轮询间隔 ${ticket.pollIntervalMs}ms"
                        }
                    },
                )
                qrTicket?.let { t ->
                    Text(
                        "qr_id=${t.qrId}\nsecret=${t.secret.take(10)}…\n" +
                            "verifier_required=${t.verifierRequired}，bind_endpoint=${t.bindEndpoint}",
                        style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
                    )
                    RowButtons(
                        primary = "轮询一次状态",
                        onPrimary = {
                            val v = qrVerifier
                            if (v == null) {
                                error = "缺少 PKCE verifier"
                                return@RowButtons
                            }
                            runAction {
                                val poll = repository.qrPoll(t.qrId, v)
                                qrPollState = poll.state
                                info = "QR 状态：${poll.state}"
                            }
                        },
                        secondary = "兑换会话",
                        onSecondary = {
                            val v = qrVerifier
                            if (v == null) {
                                error = "缺少 PKCE verifier"
                                return@RowButtons
                            }
                            runAction {
                                repository.qrExchange(t.qrId, v)
                                onLoggedIn()
                            }
                        },
                    )
                    qrPollState?.let { Text("最近轮询：$it", style = androidx.compose.material3.MaterialTheme.typography.bodySmall) }
                }
            }
        }

        // 账号密码（备用，WxlikeClient.login 真实凭据）
        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("账号密码登录（备用）", style = androidx.compose.material3.MaterialTheme.typography.titleSmall)
                OutlinedTextField(
                    value = accountName,
                    onValueChange = { accountName = it },
                    label = { Text("用户名") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = accountPassword,
                    onValueChange = { accountPassword = it },
                    label = { Text("密码") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(
                    onClick = {
                        if (accountName.isBlank() || accountPassword.isBlank()) {
                            error = "请填写用户名与密码"
                            return@Button
                        }
                        runAction {
                            repository.login(accountName, accountPassword)
                            onLoggedIn()
                        }
                    },
                    enabled = !busy,
                    modifier = Modifier.fillMaxWidth(),
                ) { Text("登录") }
            }
        }

        if (busy) {
            CircularProgressIndicator(modifier = Modifier.padding(8.dp))
        }
        info?.let { Text(it, style = androidx.compose.material3.MaterialTheme.typography.bodySmall) }
        error?.let {
            Text(
                "失败：$it",
                color = androidx.compose.material3.MaterialTheme.colorScheme.error,
                style = androidx.compose.material3.MaterialTheme.typography.bodyMedium,
            )
        }
    }
}

@Composable
private fun RowButtons(primary: String, onPrimary: () -> Unit, secondary: String? = null, onSecondary: (() -> Unit)? = null) {
    androidx.compose.foundation.layout.Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Button(onClick = onPrimary, modifier = Modifier.weight(1f)) { Text(primary) }
        if (secondary != null && onSecondary != null) {
            OutlinedButton(onClick = onSecondary, modifier = Modifier.weight(1f)) { Text(secondary) }
        }
    }
}

/** 生成 PKCE code_verifier（base64url，无填充）。 */
private fun newPkceVerifier(): String {
    val bytes = ByteArray(32)
    SecureRandom().nextBytes(bytes)
    return Base64.encodeToString(
        bytes,
        Base64.URL_SAFE or Base64.NO_WRAP or Base64.NO_PADDING,
    )
}
