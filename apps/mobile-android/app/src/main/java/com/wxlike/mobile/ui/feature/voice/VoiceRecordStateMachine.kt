package com.wxlike.mobile.ui.feature.voice

/**
 * 语音录音状态机（纯 Kotlin，不依赖 android.*，可 JVM 单测）。
 *
 * 覆盖任务要求的全部交互/中断分支：
 * - 按住开始（[start]）；
 * - 上滑超过阈值进入"取消待发"（[onSlide]），滑回恢复录音；
 * - 松开发送（[release] → [VoiceRelease.Send]）；
 * - 最短 1s：不足则 [VoiceRelease.TooShort] 丢弃并提示；
 * - 60s 自动停（[tick] 到达上限返回 true，UI 据此 stop+send）；
 * - 来电 / 退后台 / 录音中断 → [interrupt] 立即取消并清理，**不允许后台偷录**；
 * - 权限拒绝 → [permissionDenied] 进入失败态。
 *
 * 状态机本身不碰 MediaRecorder/文件，UI 层（VoiceRecordOverlay）负责把动作
 * 翻译成真实录音器操作，保证逻辑可在无真机环境下被单测覆盖。
 */
class VoiceRecordStateMachine(
    val minDurationMs: Long = 1_000L,
    val maxDurationMs: Long = 60_000L,
    /** 上滑取消阈值（像素，相对按下点向上为负）。 */
    val cancelSlidePx: Float = 120f,
) {
    var phase: VoiceRecordPhase = VoiceRecordPhase.IDLE
        private set
    var durationMs: Long = 0L
        private set
    var cancelArmed: Boolean = false
        private set
    var error: String? = null
        private set

    /** 仅 IDLE 可开始；返回是否成功进入录音。 */
    fun start(): Boolean {
        if (phase != VoiceRecordPhase.IDLE) return false
        phase = VoiceRecordPhase.RECORDING
        durationMs = 0L
        cancelArmed = false
        error = null
        return true
    }

    /**
     * 录音中定时回调（UI 每 ~100ms 调一次，传入已录毫秒）。
     * 到达 60s 上限且未处于取消待发时，自动进入 FINISHING 并返回 true，
     * UI 应立即停止录音并发送（60s 自动停）。
     */
    fun tick(elapsedMs: Long): Boolean {
        if (phase != VoiceRecordPhase.RECORDING && phase != VoiceRecordPhase.CANCEL_ARMED) {
            return false
        }
        durationMs = elapsedMs.coerceAtLeast(0L)
        if (phase == VoiceRecordPhase.RECORDING && durationMs >= maxDurationMs) {
            phase = VoiceRecordPhase.FINISHING
            cancelArmed = false
            return true
        }
        return false
    }

    /** 手指移动：dyPx 为相对按下点的纵向位移（向上为负）。 */
    fun onSlide(dyPx: Float) {
        if (phase != VoiceRecordPhase.RECORDING && phase != VoiceRecordPhase.CANCEL_ARMED) return
        cancelArmed = dyPx <= -cancelSlidePx
        phase = if (cancelArmed) VoiceRecordPhase.CANCEL_ARMED else VoiceRecordPhase.RECORDING
    }

    /** 松开手指：返回 UI 应执行的动作。 */
    fun release(): VoiceRelease {
        return when (phase) {
            VoiceRecordPhase.CANCEL_ARMED -> {
                phase = VoiceRecordPhase.CANCELED
                VoiceRelease.Cancel
            }
            VoiceRecordPhase.RECORDING -> when {
                durationMs < minDurationMs -> {
                    phase = VoiceRecordPhase.TOO_SHORT
                    VoiceRelease.TooShort
                }
                else -> {
                    phase = VoiceRecordPhase.FINISHING
                    VoiceRelease.Send
                }
            }
            else -> VoiceRelease.Ignore
        }
    }

    /** 来电 / 退后台 / 录音被系统中断：立即取消，UI 必须 stop+delete 临时文件。 */
    fun interrupt() {
        if (phase == VoiceRecordPhase.RECORDING || phase == VoiceRecordPhase.CANCEL_ARMED) {
            phase = VoiceRecordPhase.CANCELED
            cancelArmed = false
        }
    }

    /** 运行时权限被拒：进入失败态，UI 提示去设置，不启动录音。 */
    fun permissionDenied() {
        phase = VoiceRecordPhase.FAILED
        error = "RECORD_AUDIO_PERMISSION_DENIED"
        cancelArmed = false
    }

    fun reset() {
        phase = VoiceRecordPhase.IDLE
        durationMs = 0L
        cancelArmed = false
        error = null
    }

    val isActive: Boolean
        get() = phase == VoiceRecordPhase.RECORDING || phase == VoiceRecordPhase.CANCEL_ARMED
}

enum class VoiceRecordPhase {
    IDLE,
    RECORDING,
    CANCEL_ARMED,
    FINISHING,
    CANCELED,
    TOO_SHORT,
    FAILED,
}

/** 松手后 UI 要执行的动作。 */
sealed class VoiceRelease {
    /** 有效录音：停止并上传发送。 */
    data object Send : VoiceRelease()
    /** 用户上滑取消：丢弃录音并清理。 */
    data object Cancel : VoiceRelease()
    /** 录音不足 1s：丢弃并提示"说话太短"。 */
    data object TooShort : VoiceRelease()
    /** 非录音态松手（忽略）。 */
    data object Ignore : VoiceRelease()
}
