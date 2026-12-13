package com.wxlike.mobile.ui.chat

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.wxlike.mobile.data.TranslationDirectClient
import com.wxlike.mobile.data.TranslationDirectException
import com.wxlike.mobile.data.TranslationResult
import kotlinx.coroutines.launch

/** 翻译弹层阶段。 */
private enum class TranslatePhase { IDLE, CONSENT, LOADING, RESULT, ERROR }

private val TARGET_OPTIONS = listOf(
    "zh-CN" to "简体中文",
    "en-US" to "English",
    "ja-JP" to "日本語",
    "zh-TR" to "繁體中文",
)

private fun targetLabel(value: String): String =
    TARGET_OPTIONS.firstOrNull { it.first == value }?.second ?: value

/**
 * 聊天消息翻译底部弹层（第二轮：Android 进程内 FFI 直连腾讯混元）。
 *
 * 口径：
 * - 只通过 [TranslationDirectClient]（FFI/Rust）发起翻译，Kotlin 不拼 HTTP、不碰 token；
 * - 所有 FFI 调用在 [TranslationDirectClient] 内切到 `Dispatchers.IO`，本 Composable 不阻塞主线程；
 * - 无网络/超时/429/503/未授权/取消都按稳定错误码诚实展示，**不使用样例译文或空串假成功**；
 * - 纯 UI 组件，不修改 ChatScreen.kt；挂载方式见
 *   `artifacts/agent-reports/translate-direct-report.md` 末尾“待挂载一行 diff”。
 *
 * @param visible 是否展示。
 * @param text 待翻译原文。
 * @param source 源语言；null 表示自动检测。
 * @param target 默认目标语言。
 * @param client 翻译客户端（建议由上层 ViewModel/Repository 持有单例；本文件提供 [rememberTranslationDirectClient]）。
 * @param onClose 关闭回调。
 */
@Composable
fun TranslateSheet(
    visible: Boolean,
    text: String,
    client: TranslationDirectClient,
    onClose: () -> Unit,
    source: String? = null,
    target: String = "zh-CN",
) {
    if (!visible) return

    val scope = rememberCoroutineScope()
    var phase by remember { mutableStateOf(TranslatePhase.IDLE) }
    var result by remember { mutableStateOf<TranslationResult?>(null) }
    var errorCode by remember { mutableStateOf("") }
    var errorMessage by remember { mutableStateOf("") }
    var targetLang by remember { mutableStateOf(target) }
    var consentGranted by remember { mutableStateOf(false) }
    var targetMenuOpen by remember { mutableStateOf(false) }

    fun startTranslate() {
        if (text.isBlank()) {
            errorCode = "TRANSLATION_INVALID_ARGUMENT"
            errorMessage = "没有可翻译的文本。"
            phase = TranslatePhase.ERROR
            return
        }
        phase = TranslatePhase.LOADING
        result = null
        errorCode = ""
        errorMessage = ""
        scope.launch {
            try {
                val r = client.translate(text, source, targetLang)
                if (r.text.isBlank()) {
                    errorCode = "TRANSLATION_BAD_RESPONSE"
                    errorMessage = "翻译服务返回了空结果，未展示样例译文。"
                    phase = TranslatePhase.ERROR
                } else {
                    result = r
                    phase = TranslatePhase.RESULT
                }
            } catch (e: TranslationDirectException) {
                if (e.code == "TRANSLATION_CANCELLED") {
                    phase = TranslatePhase.IDLE
                    return@launch
                }
                errorCode = e.code
                errorMessage = e.message
                phase = TranslatePhase.ERROR
            }
        }
    }

    // 每次打开：重置并探测 consent；已授权则自动翻译，否则先展示授权说明。
    LaunchedEffect(visible, text) {
        phase = TranslatePhase.IDLE
        result = null
        errorCode = ""
        errorMessage = ""
        targetLang = target
        try {
            val status = client.consentStatus()
            consentGranted = status.granted
            if (status.granted) {
                startTranslate()
            } else {
                phase = TranslatePhase.CONSENT
            }
        } catch (_: TranslationDirectException) {
            // 查不到状态时保守要求同意，绝不默认放行。
            phase = TranslatePhase.CONSENT
        }
    }

    fun agreeAndTranslate() {
        scope.launch {
            try {
                client.grantConsent()
                consentGranted = true
                startTranslate()
            } catch (e: TranslationDirectException) {
                errorCode = e.code
                errorMessage = e.message
                phase = TranslatePhase.ERROR
            }
        }
    }

    fun cancelTranslate() {
        scope.launch { runCatching { client.cancel() } }
        phase = TranslatePhase.IDLE
    }

    Dialog(
        onDismissRequest = onClose,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(8.dp),
            contentAlignment = Alignment.BottomCenter,
        ) {
            Surface(
                shape = RoundedCornerShape(topStart = 20.dp, topEnd = 20.dp),
                color = MaterialTheme.colorScheme.surface,
                tonalElevation = 6.dp,
                modifier = Modifier
                    .fillMaxWidth()
                    .widthIn(max = 560.dp),
            ) {
                Column(
                    modifier = Modifier
                        .padding(18.dp)
                        .verticalScroll(rememberScrollState()),
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        Text("翻译", style = MaterialTheme.typography.titleMedium)
                        TextButton(onClick = onClose) { Text("关闭") }
                    }

                    Surface(
                        color = MaterialTheme.colorScheme.surfaceVariant,
                        shape = RoundedCornerShape(10.dp),
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 8.dp),
                    ) {
                        Text(
                            text = text,
                            style = MaterialTheme.typography.bodyMedium,
                            maxLines = 6,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.padding(10.dp),
                        )
                    }

                    when (phase) {
                        TranslatePhase.IDLE -> {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                Box {
                                    OutlinedButton(onClick = { targetMenuOpen = true }) {
                                        Text(targetLabel(targetLang))
                                    }
                                    DropdownMenu(
                                        expanded = targetMenuOpen,
                                        onDismissRequest = { targetMenuOpen = false },
                                    ) {
                                        TARGET_OPTIONS.forEach { (value, label) ->
                                            DropdownMenuItem(
                                                text = { Text(label) },
                                                onClick = {
                                                    targetLang = value
                                                    targetMenuOpen = false
                                                },
                                            )
                                        }
                                    }
                                }
                                Button(onClick = { startTranslate() }) { Text("开始翻译") }
                            }
                            if (!consentGranted) {
                                Text(
                                    "首次使用需先同意授权",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.padding(top = 6.dp),
                                )
                            }
                        }

                        TranslatePhase.CONSENT -> {
                            Text(
                                "翻译将由客户端直接联网调用腾讯混元服务（不经过 WxLike 服务器转发原文）。" +
                                    "请确认同意在本机发起翻译请求；授权有效期 10 分钟，可随时在设置中撤回。",
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.padding(bottom = 12.dp),
                            )
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                Button(onClick = { agreeAndTranslate() }) { Text("同意并翻译") }
                                TextButton(onClick = onClose) { Text("取消") }
                            }
                        }

                        TranslatePhase.LOADING -> {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(12.dp),
                                modifier = Modifier.padding(vertical = 8.dp),
                            ) {
                                CircularProgressIndicator(modifier = Modifier.padding(2.dp))
                                Text("正在翻译，请稍候…")
                            }
                            TextButton(onClick = { cancelTranslate() }) { Text("取消") }
                        }

                        TranslatePhase.RESULT -> {
                            val r = result
                            if (r != null) {
                                Text(
                                    r.text,
                                    style = MaterialTheme.typography.bodyLarge,
                                    modifier = Modifier.padding(bottom = 8.dp),
                                )
                                Text(
                                    "${if (r.mode == "local_direct") "客户端直连" else "服务端代理"} · " +
                                        "${r.provider} · ${r.targetLanguage}",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.padding(bottom = 12.dp),
                                )
                                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                    Button(onClick = { startTranslate() }) { Text("重新翻译") }
                                    TextButton(onClick = onClose) { Text("完成") }
                                }
                            }
                        }

                        TranslatePhase.ERROR -> {
                            Text(
                                errorMessage,
                                style = MaterialTheme.typography.bodyMedium,
                                color = MaterialTheme.colorScheme.error,
                                modifier = Modifier.padding(bottom = 4.dp),
                            )
                            if (errorCode.isNotBlank()) {
                                Text(
                                    "错误码：$errorCode",
                                    style = MaterialTheme.typography.bodySmall,
                                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                                    modifier = Modifier.padding(bottom = 12.dp),
                                )
                            }
                            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                                if (errorCode != "TRANSLATION_DISABLED" &&
                                    errorCode != "WEB_UNSUPPORTED"
                                ) {
                                    Button(onClick = { startTranslate() }) { Text("重试") }
                                }
                                TextButton(onClick = onClose) { Text("关闭") }
                            }
                        }
                    }
                }
            }
        }
    }
}

/** 在 Composable 中持有一个翻译客户端（绑定重新生成后可用）。 */
@Composable
fun rememberTranslationDirectClient(mode: String = "local_direct"): TranslationDirectClient {
    return remember(mode) { TranslationDirectClient.create(mode) }
}
