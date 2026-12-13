package com.wxlike.mobile.ui.feature.voice

import android.Manifest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxIcons
import kotlinx.coroutines.delay

/**
 * 语音录音覆盖层（独立 feature 文件，D7；不进 PagesA 合集）：按住录音、上滑取消、松开发送；
 * 最短 1s、60s 自动停。状态与动作全部在 [VoiceRecordStateHolder]，本 Composable 只渲染/转发事件。
 *
 * 安全/中断分支：
 * - 运行时权限拒绝 → Unavailable 拒绝态，不启动录音；
 * - 来电 / 退后台（ON_PAUSE/ON_STOP）→ Holder 立即 cancel 并关闭，释放麦克风、删临时文件，不后台偷录；
 * - 上滑取消 / 松手过短 → 丢弃并清理；
 * - 发送走 [CoreRepository.sendVoiceFile]（data 层投影为 [com.wxlike.mobile.data.VoiceSendResult]，
 *   UI 不 import uniffi，D6），复用现有持久 outbox 与幂等键；上传进度只反映真实分片回执。
 *
 * 四态：Loading=上传中；Ready=待按/录音中；Failed=error 文案（过短/录音或上传失败，可重试）；
 * Unavailable=麦克风权限被拒。Idle 未录音时为 Empty 态（零波形 + “按住 说话”），不展示假波形。
 */
@Composable
fun VoiceRecordOverlay(
    conv: String,
    repository: CoreRepository?,
    onDismiss: () -> Unit,
    onSent: () -> Unit,
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    val scope = rememberCoroutineScope()
    val holder = remember(conv, repository) {
        VoiceRecordStateHolder(context, scope, conv, repository, onSent, onDismiss)
    }
    val s = holder.uiState

    // 权限 launcher 是 Compose 机制要求的系统桥；授权决策在 Holder（D10 局部隔离，platform.api 为后续债务）。
    val permissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted -> holder.onPermissionResult(granted) }

    // 录音中 ~100ms 轮询真实振幅 + 墙钟时长；60s 自动停（逻辑在 Holder）。
    LaunchedEffect(s.phase) {
        if (holder.uiState.isActive) {
            while (holder.uiState.isActive) {
                delay(100)
                holder.pollOnce()
            }
        }
    }

    // 来电 / 退后台 / 销毁：立即停止并清理，绝不后台录音。
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_PAUSE || event == Lifecycle.Event.ON_STOP) {
                holder.onLifecyclePause()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            holder.dispose()
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(WxColor.mask),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(OVERLAY_OUTER_PAD)
                .clip(RoundedCornerShape(OVERLAY_RADIUS))
                .background(WxColor.card)
                .padding(OVERLAY_INNER_PAD),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            when {
                s.denied -> PermissionUnavailable(
                    onRetry = { permissionLauncher.launch(Manifest.permission.RECORD_AUDIO) },
                    onClose = onDismiss,
                )

                s.uploading -> UploadingState(progress = s.uploadProgress)

                else -> RecordingState(
                    elapsedMs = s.elapsedMs,
                    samples = s.samples,
                    active = s.isActive,
                    cancelArmed = s.cancelArmed,
                    error = s.error,
                    onPointerDown = {
                        holder.ensurePermissionAndStart {
                            permissionLauncher.launch(Manifest.permission.RECORD_AUDIO)
                        }
                    },
                    onSlide = { dy -> holder.pressSlide(dy) },
                    onRelease = { holder.release() },
                    onClose = { holder.cancelAndDismiss() },
                )
            }
        }
    }
}

/** Unavailable：麦克风权限被拒，明确阻塞并引导去系统设置，不伪造录音能力。 */
@Composable
private fun PermissionUnavailable(onRetry: () -> Unit, onClose: () -> Unit) {
    Text("需要麦克风权限才能录制语音", style = WxType.body)
    Spacer(Modifier.height(WxDimen.cardPad))
    Text(
        "请在系统设置中允许本应用使用麦克风，然后重试。",
        style = WxType.caption.copy(color = WxColor.ink3),
    )
    Spacer(Modifier.height(WxDimen.pagePad))
    Row {
        Box(
            Modifier
                .clip(RoundedCornerShape(WxDimen.cardRadius))
                .background(WxColor.link)
                .clickable { onRetry() }
                .padding(horizontal = BTN_H_PAD, vertical = BTN_V_PAD),
        ) { Text("重新授权", color = WxColor.white, style = WxType.bodySm) }
        Spacer(Modifier.width(BTN_GAP))
        Box(
            Modifier
                .clip(RoundedCornerShape(WxDimen.cardRadius))
                .background(WxColor.placeholder)
                .clickable { onClose() }
                .padding(horizontal = BTN_H_PAD, vertical = BTN_V_PAD),
        ) { Text("关闭", style = WxType.bodySm) }
    }
}

/** Loading：真实分片上传进度。 */
@Composable
private fun UploadingState(progress: Float) {
    CircularProgressIndicator(modifier = Modifier.size(UPLOAD_SPINNER))
    Spacer(Modifier.height(UPLOAD_GAP))
    Text("语音上传中 ${(progress * 100).toInt()}%", style = WxType.bodySm)
}

/** Ready/录音中/Idle：按住录音主区 + 实时波形 + 提示 + 失败文案。 */
@Composable
private fun RecordingState(
    elapsedMs: Long,
    samples: List<Int>,
    active: Boolean,
    cancelArmed: Boolean,
    error: String?,
    onPointerDown: () -> Unit,
    onSlide: (Float) -> Unit,
    onRelease: () -> Unit,
    onClose: () -> Unit,
) {
    Text(formatRecordTime(elapsedMs), style = WxType.bigTitle)
    Spacer(Modifier.height(TIME_GAP))
    LiveWaveform(samples = samples, active = active)
    Spacer(Modifier.height(WxDimen.icon))

    Box(
        modifier = Modifier
            .size(RECORD_BTN_SIZE)
            .clip(CircleShape)
            .background(if (cancelArmed) WxColor.red else WxColor.link)
            .pointerInput(Unit) {
                awaitPointerEventScope {
                    while (true) {
                        val down = awaitFirstDown(requireUnconsumed = false)
                        onPointerDown()
                        var dy = 0f
                        while (true) {
                            val event = awaitPointerEvent()
                            val change = event.changes.firstOrNull() ?: break
                            if (!change.pressed) {
                                onRelease()
                                break
                            }
                            dy = change.position.y - down.position.y
                            onSlide(dy)
                            change.consume()
                        }
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            WxIcons.Voice.Mic,
            contentDescription = "按住录音",
            tint = WxColor.white,
            modifier = Modifier.size(MIC_ICON_SIZE),
        )
    }
    Spacer(Modifier.height(TIME_GAP))
    Text(
        when {
            cancelArmed -> "松开手指取消发送"
            active -> "上滑取消 · 松开发送"
            else -> "按住 说话"
        },
        style = WxType.bodySm.copy(
            color = if (cancelArmed) WxColor.red else WxColor.ink2,
        ),
    )
    if (error != null) {
        Spacer(Modifier.height(WxDimen.cardPad))
        Text(error, style = WxType.caption.copy(color = WxColor.red))
    }
    Spacer(Modifier.height(BTN_GAP))
    Row(verticalAlignment = Alignment.CenterVertically) {
        Icon(
            WxIcons.Nav.Close,
            contentDescription = "关闭",
            tint = WxColor.ink3,
            modifier = Modifier
                .size(CLOSE_ICON_SIZE)
                .clickable { onClose() },
        )
        Spacer(Modifier.width(WxDimen.cardPad))
        Text("关闭", style = WxType.caption.copy(color = WxColor.ink3))
    }
}

/** 录音中的实时波形：把真实振幅采样降采样成 40 格展示。 */
@Composable
private fun LiveWaveform(samples: List<Int>, active: Boolean) {
    val bars = VoiceWaveform.fromSamples(samples)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(LIVE_WAVE_H),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(LIVE_WAVE_GAP),
    ) {
        bars.forEach { v ->
            val h = (LIVE_BAR_MIN + (v.coerceIn(0, 100) / 100f) * LIVE_BAR_EXTRA).dp
            Box(
                Modifier
                    .weight(1f)
                    .height(h)
                    .clip(RoundedCornerShape(LIVE_BAR_RADIUS))
                    .background(if (active) WxColor.link else WxColor.placeholder),
            )
        }
    }
}

private fun formatRecordTime(ms: Long): String {
    val totalSec = (ms / 1000).coerceAtLeast(0)
    return "%d:%02d".format(totalSec / 60, totalSec % 60)
}

/* 弹层内部几何常量（WxDimen 未覆盖的录音钮/波形细粒度尺寸，集中命名；全量收敛属 Phase 4 债务）。 */
private val OVERLAY_OUTER_PAD = 28.dp
private val OVERLAY_INNER_PAD = 24.dp
private val OVERLAY_RADIUS = 16.dp
private val BTN_GAP = 10.dp
private val UPLOAD_GAP = 12.dp
private val TIME_GAP = 14.dp
private val BTN_H_PAD = 18.dp
private val BTN_V_PAD = 9.dp
private val UPLOAD_SPINNER = 40.dp
private val RECORD_BTN_SIZE = 84.dp
private val MIC_ICON_SIZE = 38.dp
private val CLOSE_ICON_SIZE = 22.dp
private val LIVE_WAVE_H = 34.dp
private val LIVE_WAVE_GAP = 2.dp
private val LIVE_BAR_MIN = 4f
private val LIVE_BAR_EXTRA = 26f
private val LIVE_BAR_RADIUS = 1.dp
