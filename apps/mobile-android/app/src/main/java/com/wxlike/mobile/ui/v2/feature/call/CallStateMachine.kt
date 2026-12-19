package com.wxlike.mobile.ui.v2.feature.call

import com.wxlike.mobile.data.call.CallKind
import com.wxlike.mobile.data.call.CallSessionDto

/**
 * 通话页纯逻辑（可 JUnit4 + kotlinc 独立运行，不依赖 android/androidx）。
 *
 * 覆盖验收硬要求：
 *  1. 三态复用一套路由/一个状态模型：[CallUiState.Ringing] / [CallUiState.Active] /
 *     [CallUiState.ActiveLocked]（锁定+加人布局），非法转移被 [CallPhaseMachine] 拒绝；
 *  2. 时长只在真实 accepted 后由本地时钟累计（[formatCallDuration] 纯格式化，VM 控制起点）；
 *  3. 大小框“内容互换”与“摄像头翻转”是两件独立的事（[CallVideoLayout]）；
 *  4. 语音只显示头像；视频默认小框=自己/大框=对方；摄像头关闭/无权限退化为头像占位
 *     （[CallVideoLayout.areaMode]），不黑屏、不显示假视频。
 */

/** 通话 UI 三态 + 两个辅助终态/不可用态（同一 sealed 模型，页面 when 分发）。 */
sealed interface CallUiState {
    /** 等待接听（主叫等待对方接受 / 被叫来电等待接听）。 */
    data class Ringing(
        val callId: String?,
        val kind: CallKind,
        val peer: CallPeer,
        val isCaller: Boolean,
        val statusText: String,
        val busy: Boolean = false,
    ) : CallUiState

    /** 通话中：远端全屏 + 右上本地小窗 + 底部控制栏。 */
    data class Active(
        val callId: String,
        val kind: CallKind,
        val peer: CallPeer,
        val elapsedMs: Long,
        val micOn: Boolean = true,
        val speakerOn: Boolean = true,
        val cameraOn: Boolean = true,
        val cameraPermissionGranted: Boolean = true,
        val frontFacing: Boolean = false,
        val smallIsSelf: Boolean = true,
        val locked: Boolean = false,
        val media: MediaChannelStatus = MediaChannelStatus.WAITING_CHANNEL,
    ) : CallUiState

    /** 锁定 + 加人布局（由 Active 经 LOCK 进入；顶部锁定/加人，控制栏收敛）。 */
    data class ActiveLocked(
        val callId: String,
        val kind: CallKind,
        val peer: CallPeer,
        val elapsedMs: Long,
        val micOn: Boolean = true,
        val speakerOn: Boolean = true,
        val cameraOn: Boolean = true,
        val cameraPermissionGranted: Boolean = true,
        val frontFacing: Boolean = false,
        val smallIsSelf: Boolean = true,
        val media: MediaChannelStatus = MediaChannelStatus.WAITING_CHANNEL,
    ) : CallUiState

    /** 通话结束（真实 hangup/decline/cancel 后），展示结束原因并可返回。 */
    data class Ended(val callId: String?, val reason: String) : CallUiState

    /** 信令/核心不可用：明确阻塞，不伪造通话。 */
    data class Unavailable(val reason: String) : CallUiState
}

/** 通话 UI 阶段（三态 + 终态）。 */
enum class CallPhase { RINGING, ACTIVE, ACTIVE_LOCKED, ENDED, UNAVAILABLE }

/** 驱动阶段转移的 UI/信令事件。 */
enum class CallEvent { ACCEPT, DECLINE, HANGUP, LOCK, UNLOCK }

/**
 * 纯状态机：给定当前阶段与事件返回下一阶段；非法转移返回 null（VM 忽略，
 * 保证“非法状态不出现”）。注意：服务端信令状态机（ringing→accepted→ended…）
 * 在 `crates/platform/src/domain/call_signaling.rs`，本类只负责页面三态布局。
 */
object CallPhaseMachine {
    fun next(phase: CallPhase, event: CallEvent): CallPhase? = when (phase) {
        CallPhase.RINGING -> when (event) {
            CallEvent.ACCEPT -> CallPhase.ACTIVE
            CallEvent.DECLINE, CallEvent.HANGUP -> CallPhase.ENDED
            else -> null // 振铃期不允许锁定/解锁
        }
        CallPhase.ACTIVE -> when (event) {
            CallEvent.LOCK -> CallPhase.ACTIVE_LOCKED
            CallEvent.HANGUP -> CallPhase.ENDED
            else -> null
        }
        CallPhase.ACTIVE_LOCKED -> when (event) {
            CallEvent.UNLOCK -> CallPhase.ACTIVE
            CallEvent.HANGUP -> CallPhase.ENDED
            else -> null
        }
        CallPhase.ENDED, CallPhase.UNAVAILABLE -> null
    }

    /** 由服务端会话状态映射到页面阶段（accepted→ACTIVE，终态→ENDED，ringing→RINGING）。 */
    fun fromSession(state: String, locked: Boolean = false): CallPhase = when (state) {
        CallSessionDto.STATE_ACCEPTED -> if (locked) CallPhase.ACTIVE_LOCKED else CallPhase.ACTIVE
        CallSessionDto.STATE_RINGING -> CallPhase.RINGING
        else -> CallPhase.ENDED
    }
}

/** 通话时长格式化：毫秒 → `mm:ss`（≥1h 为 `h:mm:ss`）；<=0 显示 00:00，禁止假计时。 */
fun formatCallDuration(elapsedMs: Long): String {
    if (elapsedMs <= 0L) return "00:00"
    val totalSeconds = elapsedMs / 1000L
    val hours = totalSeconds / 3600L
    val minutes = (totalSeconds % 3600L) / 60L
    val seconds = totalSeconds % 60L
    return if (hours > 0L) {
        "%d:%02d:%02d".format(hours, minutes, seconds)
    } else {
        "%02d:%02d".format(minutes, seconds)
    }
}

/** 视频画面区域模式（语音/视频/权限退化的唯一裁决，页面据此渲染，不散落判断）。 */
enum class CallVideoAreaMode {
    /** 语音通话：只显示对方头像，不出现任何视频大小框。 */
    VOICE_AVATAR_ONLY,

    /** 视频通话且摄像头可用：大框=对方、小框=自己，点击交换内容。 */
    VIDEO_SWAP,

    /** 视频通话但摄像头关闭/无权限：头像占位，不黑屏、不显示假视频。 */
    AVATAR_PLACEHOLDER,
}

/**
 * 大小框互换 + 摄像头翻转的纯逻辑。
 *
 * 关键区分（验收硬要求）：
 *  - [swapContent]：点击画面，在大小框之间交换**内容归属**（自己↔对方），再点切回；
 *    这不是切换/翻转摄像头。
 *  - [flipCamera]：独立按钮，只切换前后摄（frontFacing），**不改变**大小框内容归属。
 */
object CallVideoLayout {
    /** 点击画面交换大小框内容：返回交换后的 `smallIsSelf`。 */
    fun swapContent(smallIsSelf: Boolean): Boolean = !smallIsSelf

    /** 翻转摄像头：返回新的前后摄方向；与大小框互换互不影响。 */
    fun flipCamera(frontFacing: Boolean): Boolean = !frontFacing

    /** 裁决画面区域模式。 */
    fun areaMode(
        kind: CallKind,
        cameraOn: Boolean,
        cameraPermissionGranted: Boolean,
    ): CallVideoAreaMode = when {
        kind == CallKind.AUDIO -> CallVideoAreaMode.VOICE_AVATAR_ONLY
        !cameraOn || !cameraPermissionGranted -> CallVideoAreaMode.AVATAR_PLACEHOLDER
        else -> CallVideoAreaMode.VIDEO_SWAP
    }

    /**
     * 视频通话默认布局：小框=自己、大框=对方。
     * 交换后 `smallIsSelf=false` 表示小框显示对方、大框显示自己（内容互换，非翻转摄像头）。
     */
    fun defaultSmallIsSelf(): Boolean = true
}
