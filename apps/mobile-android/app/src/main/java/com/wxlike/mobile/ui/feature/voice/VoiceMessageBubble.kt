package com.wxlike.mobile.ui.feature.voice

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxIcons
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File

/**
 * 语音消息气泡（接收/发送同格式）——架构 D7：独立 feature 文件，不进 PagesA 合集。
 *
 * 首次播放时经 [CoreRepository.voiceMediaBytes]（data 层已把 FFI 类型投影成 ByteArray，
 * UI 不 import uniffi，D6）下载媒体字节到缓存临时文件，再由 [VoicePlayer] 播放；
 * 支持播放/暂停、进度条点击跳转、扬声器/听筒切换、加载中与加载失败重试。
 * 波形来自服务端 history 原样读回的 40 格 0..100。
 *
 * 四态（R10 / D10）：
 * - Loading：下载/prepare 中，转圈 + “语音加载中…”；
 * - Empty：波形缺失（非 40 格）时渲染 40 格零值平条 + 真实时长，不伪造波形；
 * - Failed：下载/播放失败，红色原因 + 点击重试（不假装可播）；
 * - Unavailable：mediaId 为空（本地未上传完成占位），明确提示“语音尚未上传完成”，不发请求。
 * Ready（可播放）是成功常态，额外渲染 40 格波形与进度。
 *
 * 桌面端另有独立实现（apps/desktop-web），本文件只服务 Android。
 */
@Composable
fun VoiceMessageBubble(
    mediaId: String,
    durationMs: Int,
    waveform: List<Int>,
    fromMe: Boolean,
    repository: CoreRepository?,
    modifier: Modifier = Modifier,
) {
    val context = LocalContext.current
    val player = remember { VoicePlayer(context) }
    DisposableEffect(Unit) {
        onDispose { player.release() }
    }

    var status by remember { mutableStateOf(VoiceLoadStatus.Loading) }
    var isPlaying by remember { mutableStateOf(false) }
    var progress by remember { mutableFloatStateOf(0f) }
    var speakerOn by remember { mutableStateOf(true) }
    var errorMsg by remember { mutableStateOf<String?>(null) }
    var retryKey by remember { mutableStateOf(0) }

    // 下载并准备播放（IO）。mediaId 为空（本地待发送占位）时不下载，直接 Unavailable。
    LaunchedEffect(mediaId, retryKey) {
        if (mediaId.isBlank()) {
            status = VoiceLoadStatus.Unavailable
            errorMsg = "语音尚未上传完成"
            return@LaunchedEffect
        }
        status = VoiceLoadStatus.Loading
        errorMsg = null
        try {
            val file = withContext(Dispatchers.IO) {
                val bytes = repository?.voiceMediaBytes(mediaId)
                    ?: throw IllegalStateException("核心未连接")
                val dir = File(context.cacheDir, "voice-play").apply { mkdirs() }
                val out = File(dir, "$mediaId.m4a")
                out.writeBytes(bytes)
                out
            }
            val ok = withContext(Dispatchers.IO) { player.prepare(file) }
            if (ok) {
                status = VoiceLoadStatus.Ready
                player.onCompletion = {
                    isPlaying = false
                    progress = 1f
                }
                player.onError = { msg ->
                    status = VoiceLoadStatus.Failed
                    errorMsg = msg
                    isPlaying = false
                }
            } else {
                status = VoiceLoadStatus.Failed
                errorMsg = "播放器准备失败"
            }
        } catch (t: Throwable) {
            status = VoiceLoadStatus.Failed
            errorMsg = t.message ?: t.toString()
        }
    }

    // 播放进度轮询。
    LaunchedEffect(isPlaying) {
        while (isPlaying) {
            delay(150)
            val total = player.durationMs
            progress = if (total > 0) player.positionMs.toFloat() / total else 0f
        }
    }

    fun togglePlay() {
        when (status) {
            VoiceLoadStatus.Ready -> {
                if (player.isPlaying) {
                    player.pause()
                    isPlaying = false
                } else {
                    player.play()
                    isPlaying = true
                }
            }
            VoiceLoadStatus.Failed -> retryKey += 1
            else -> Unit // Loading / Unavailable 不响应播放，避免假可播
        }
    }

    val bubbleBg = if (fromMe) WxColor.bubble else WxColor.card
    val contentColor = WxColor.ink
    val playedColor = WxColor.link
    val unplayedColor = WxColor.ink3.copy(alpha = 0.35f)

    Row(
        modifier = modifier
            .widthIn(min = BUBBLE_MIN_WIDTH, max = BUBBLE_MAX_WIDTH)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .background(bubbleBg)
            .padding(horizontal = BUBBLE_H_PAD, vertical = BUBBLE_V_PAD),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(PLAY_BTN_SIZE)
                .clip(CircleShape)
                .background(WxColor.link.copy(alpha = 0.14f))
                .clickable { togglePlay() },
            contentAlignment = Alignment.Center,
        ) {
            when (status) {
                VoiceLoadStatus.Loading ->
                    CircularProgressIndicator(modifier = Modifier.size(WxDimen.iconSm), strokeWidth = SPINNER_STROKE)
                VoiceLoadStatus.Failed ->
                    Text("!", style = WxType.button.copy(color = WxColor.red))
                VoiceLoadStatus.Unavailable ->
                    Icon(WxIcons.Voice.Play, contentDescription = "语音暂不可用", tint = WxColor.ink3)
                else ->
                    if (isPlaying) {
                        Icon(WxIcons.Voice.Pause, contentDescription = "暂停", tint = WxColor.link)
                    } else {
                        Icon(WxIcons.Voice.Play, contentDescription = "播放", tint = WxColor.link)
                    }
            }
        }
        Spacer(Modifier.width(BUBBLE_GAP))
        Column(Modifier.weight(1f)) {
            when (status) {
                VoiceLoadStatus.Ready -> {
                    VoiceWaveformBars(
                        waveform = waveform,
                        progress = progress,
                        playedColor = playedColor,
                        unplayedColor = unplayedColor,
                    )
                    Spacer(Modifier.height(WAVE_GAP))
                    LinearProgressIndicator(
                        progress = { progress },
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(PROGRESS_H)
                            .clip(RoundedCornerShape(PROGRESS_RADIUS))
                            .clickable {
                                val total = player.durationMs
                                if (total > 0) player.seekTo((progress * total).toInt())
                            },
                        color = playedColor,
                        trackColor = unplayedColor,
                    )
                }
                VoiceLoadStatus.Loading ->
                    Text("语音加载中…", style = WxType.caption)
                VoiceLoadStatus.Failed ->
                    Text(
                        errorMsg ?: "语音加载失败，点击重试",
                        style = WxType.caption.copy(color = WxColor.red),
                        modifier = Modifier.clickable { retryKey += 1 },
                    )
                VoiceLoadStatus.Unavailable ->
                    Text("语音尚未上传完成", style = WxType.caption.copy(color = WxColor.ink3))
            }
            Spacer(Modifier.height(META_GAP))
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    formatDuration(durationMs),
                    style = WxType.caption.copy(color = contentColor),
                )
                Spacer(Modifier.weight(1f))
                Text(
                    if (speakerOn) "扬声器" else "听筒",
                    style = WxType.tab.copy(color = WxColor.ink3),
                    modifier = Modifier
                        .clip(RoundedCornerShape(SPEAKER_RADIUS))
                        .clickable(enabled = status == VoiceLoadStatus.Ready) {
                            speakerOn = player.toggleSpeaker()
                        }
                        .padding(horizontal = SPEAKER_H_PAD, vertical = SPEAKER_V_PAD),
                )
            }
        }
    }
}

/** 40 格波形条；已播放部分按进度高亮。波形缺失（Empty）时渲染 40 格零值平条。 */
@Composable
private fun VoiceWaveformBars(
    waveform: List<Int>,
    progress: Float,
    playedColor: Color,
    unplayedColor: Color,
) {
    val bars = if (waveform.size == VoiceWaveform.BARS) waveform else List(VoiceWaveform.BARS) { 0 }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(WAVE_AREA_H),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(WAVE_BAR_GAP),
    ) {
        bars.forEachIndexed { i, value ->
            val played = i / bars.size.toFloat() <= progress
            val h = (BAR_MIN_H + (value.coerceIn(0, 100) / 100f) * BAR_MAX_EXTRA_H).dp
            Box(
                Modifier
                    .weight(1f)
                    .height(h)
                    .clip(RoundedCornerShape(BAR_RADIUS))
                    .background(if (played) playedColor else unplayedColor),
            )
        }
    }
}

private fun formatDuration(ms: Int): String {
    val totalSec = (ms / 1000).coerceAtLeast(0)
    val m = totalSec / 60
    val s = totalSec % 60
    return "%d:%02d".format(m, s)
}

/** Loading / Ready / Failed / Unavailable；Empty 由波形零值平条表达（见 [VoiceWaveformBars]）。 */
private enum class VoiceLoadStatus { Loading, Ready, Failed, Unavailable }

/* 语音气泡内部几何常量（WxDimen 未覆盖的细粒度波形/内边距，集中命名，避免散落魔法数；
 * 全量收敛到 WxDimen 间距/圆角尺度属架构 Phase 4 设计系统收口债务，见报告）。 */
private val BUBBLE_MIN_WIDTH = 132.dp
private val BUBBLE_MAX_WIDTH = 232.dp
private val BUBBLE_H_PAD = 12.dp
private val BUBBLE_V_PAD = 10.dp
private val BUBBLE_GAP = 8.dp
private val PLAY_BTN_SIZE = 34.dp
private val WAVE_GAP = 4.dp
private val PROGRESS_H = 3.dp
private val PROGRESS_RADIUS = 2.dp
private val SPINNER_STROKE = 2.dp
private val META_GAP = 3.dp
private val SPEAKER_RADIUS = 4.dp
private val SPEAKER_H_PAD = 4.dp
private val SPEAKER_V_PAD = 1.dp
private val WAVE_AREA_H = 18.dp
private val WAVE_BAR_GAP = 2.dp
private val BAR_MIN_H = 4f
private val BAR_MAX_EXTRA_H = 12f
private val BAR_RADIUS = 1.dp
