package com.wxlike.mobile.ui.feature.voice

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.VoiceSendResult
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

/**
 * 语音录音弹层的不可变 UiState（架构 D7：一弹层一 StateHolder 一 UiState）。
 *
 * 四态映射（R10/D10）：
 * - Loading：[uploading]=true（真实分片上传进度）；
 * - Ready/录音中：[phase] 为 RECORDING/CANCEL_ARMED/FINISHING，或 IDLE 待按；
 * - Failed：[error] 非空（录音失败 / 上传失败 / 过短），可重试或关闭；
 * - Unavailable：[denied]=true（RECORD_AUDIO 权限被拒），不启动录音、不造假态。
 *
 * 波形 [samples] 是真实 maxAmplitude 采样（非随机），由 [VoiceWaveform.fromSamples] 降采样成 40 格。
 */
data class VoiceRecordUiState(
    val phase: VoiceRecordPhase = VoiceRecordPhase.IDLE,
    val elapsedMs: Long = 0L,
    val samples: List<Int> = emptyList(),
    val uploading: Boolean = false,
    val uploadProgress: Float = 0f,
    val denied: Boolean = false,
    val error: String? = null,
    val cancelArmed: Boolean = false,
    val isActive: Boolean = false,
)

/**
 * 录音弹层 StateHolder：持有 [VoiceRecorder] 与纯 Kotlin [VoiceRecordStateMachine]，
 * 把按住/上滑/松手/权限/生命周期中断/上传发送的状态与动作收拢到一处；Composable 只渲染与转发事件。
 *
 * 依赖方向：只依赖 data 层 [CoreRepository]（D6：UI 不 import uniffi）；发送结果是
 * data 层投影的 [VoiceSendResult]，不暴露 FFI OutboxState。
 *
 * D10 说明：运行时权限的 ActivityResult launcher 必须留在 Composable（Compose 机制），
 * 但“是否已授权/拒绝态/请求时机”的决策全部在本 Holder；完整 platform.api 权限网关属后续阶段债务。
 */
class VoiceRecordStateHolder(
    private val context: Context,
    private val scope: CoroutineScope,
    private val conv: String,
    private val repository: CoreRepository?,
    private val onSent: () -> Unit,
    private val onDismiss: () -> Unit,
) {
    private val recorder = VoiceRecorder(context)
    private val sm = VoiceRecordStateMachine()

    var uiState by mutableStateOf(VoiceRecordUiState())
        private set

    private val samples = mutableListOf<Int>()
    private var startWallMs = 0L
    private var finished = false

    /** 权限 launcher 回调：granted=true 立即开始；false 进入 Unavailable 拒绝态。 */
    fun onPermissionResult(granted: Boolean) {
        if (granted) {
            uiState = uiState.copy(denied = false)
            startRecording()
        } else {
            sm.permissionDenied()
            sync(denied = true)
        }
    }

    /** 按下录音钮：已授权直接开始，否则触发系统权限请求（launcher 由 Composable 持有）。 */
    fun ensurePermissionAndStart(onRequestPermission: () -> Unit) {
        if (uiState.uploading) return
        if (hasPermission()) {
            startRecording()
        } else {
            onRequestPermission()
        }
    }

    fun pressSlide(dyPx: Float) {
        sm.onSlide(dyPx)
        sync()
    }

    /** 松手：按状态机决策发送 / 取消 / 过短丢弃。 */
    fun release() {
        when (val decision = sm.release()) {
            VoiceRelease.Send -> finishAndSend()
            VoiceRelease.Cancel -> cancelAndDismiss()
            VoiceRelease.TooShort -> {
                recorder.cancel()
                error("说话太短（至少 1 秒），已取消")
                sm.reset()
                sync()
            }
            VoiceRelease.Ignore -> Unit
        }
    }

    /** 上滑取消 / 关闭按钮：释放麦克风、删临时文件并关闭。 */
    fun cancelAndDismiss() {
        recorder.cancel()
        sm.interrupt()
        onDismiss()
    }

    /** 来电 / 退后台 / 销毁：立即停止并清理，绝不后台录音。 */
    fun onLifecyclePause() {
        if (sm.isActive) {
            recorder.cancel()
            sm.interrupt()
            onDismiss()
        }
    }

    fun dispose() {
        recorder.cancel()
    }

    /** Composable 的 ~100ms 轮询 effect 调用：采振幅、更新墙钟时长、处理 60s 自动停。 */
    fun pollOnce() {
        if (!sm.isActive) return
        val amp = recorder.pollAmplitude()
        if (amp > 0) samples.add(amp)
        val elapsed = System.currentTimeMillis() - startWallMs
        val autoStop = sm.tick(elapsed)
        sync(elapsedMs = elapsed)
        if (autoStop) finishAndSend()
    }

    private fun hasPermission(): Boolean =
        androidx.core.content.ContextCompat.checkSelfPermission(
            context,
            android.Manifest.permission.RECORD_AUDIO,
        ) == android.content.pm.PackageManager.PERMISSION_GRANTED

    private fun startRecording() {
        if (sm.phase != VoiceRecordPhase.IDLE) return
        val file = recorder.start()
        if (file == null) {
            error("无法启动录音：麦克风被占用或未授权")
            return
        }
        samples.clear()
        startWallMs = System.currentTimeMillis()
        finished = false
        sm.start()
        sync(elapsedMs = 0L, denied = false, error = null)
    }

    private fun finishAndSend() {
        if (finished || uiState.uploading) return
        finished = true
        val recorded = recorder.stop()
        if (recorded == null) {
            error("录音失败或时长过短，已丢弃")
            finished = false
            sm.reset()
            sync()
            return
        }
        val waveform = VoiceWaveform.fromSamples(samples)
        val durationMs = recorded.durationMs.coerceIn(1L, 60_000L)
        sync(uploading = true, uploadProgress = 0f, error = null)
        scope.launch {
            try {
                val result: VoiceSendResult? = repository?.sendVoiceFile(
                    conv = conv,
                    audioFile = recorded.file,
                    durationMs = durationMs,
                    waveform = waveform,
                    onProgress = { uploaded, total ->
                        val p = if (total > 0L) uploaded.toFloat() / total else 0f
                        uiState = uiState.copy(uploadProgress = p)
                    },
                )
                if (result != null && !result.success) {
                    // 真失败（如服务端明确拒绝 / outbox FAILED）：停在失败态，允许重试，不假装已发送。
                    error(result.error.ifBlank { "发送失败，请重试" })
                    uiState = uiState.copy(uploading = false)
                    finished = false
                } else {
                    onSent()
                    onDismiss()
                }
            } catch (t: Throwable) {
                error(t.message ?: "语音上传失败")
                uiState = uiState.copy(uploading = false)
                finished = false
            }
        }
    }

    private fun error(message: String) {
        uiState = uiState.copy(error = message)
    }

    private fun sync(
        elapsedMs: Long = uiState.elapsedMs,
        denied: Boolean = uiState.denied,
        error: String? = uiState.error,
        uploading: Boolean = uiState.uploading,
        uploadProgress: Float = uiState.uploadProgress,
    ) {
        uiState = VoiceRecordUiState(
            phase = sm.phase,
            elapsedMs = elapsedMs,
            samples = samples.toList(),
            uploading = uploading,
            uploadProgress = uploadProgress,
            denied = denied,
            error = error,
            cancelArmed = sm.cancelArmed,
            isActive = sm.isActive,
        )
    }
}
