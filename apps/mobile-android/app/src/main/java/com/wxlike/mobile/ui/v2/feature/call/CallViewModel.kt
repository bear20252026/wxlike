package com.wxlike.mobile.ui.v2.feature.call

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import com.wxlike.mobile.data.call.CallKind
import com.wxlike.mobile.data.call.CallSessionDto
import com.wxlike.mobile.data.call.CallSignalingGateway
import com.wxlike.mobile.ui.v2.runCatchingCancellable

/**
 * 单聊通话页 StateHolder（D4/D7：一页一 ViewModel + 一 UiState）。
 *
 * 边界（D6）：不 import uniffi.wxlike_ffi.*；只依赖纯 Kotlin [CallSignalingGateway]，
 * 真实 HTTP 实现由 Android 层注入。
 *
 * 诚实约束：
 *  - 信令（invite/accept/decline/hangup/ice）真实调用网关；失败落 [CallUiState.Unavailable]/Ended，不假成功；
 *  - 通话时长**只在服务端 accepted 后**由本地时钟累计（[startElapsedTicker]），振铃期不计时；
 *  - 无媒体通道时 [CallUiState.Active.media] 恒为 [MediaChannelStatus.WAITING_CHANNEL]，远端画面占位；
 *  - 大小框互换（[swapVideo]）与摄像头翻转（[flipCamera]）是独立动作。
 */
class CallViewModel(
    private val gateway: CallSignalingGateway?,
    private val peer: CallPeer,
    private val kind: CallKind,
    private val conversationId: String,
    private val isCaller: Boolean,
    initialCallId: String? = null,
) : ViewModel() {

    private val _uiState = MutableStateFlow<CallUiState>(
        if (gateway == null) {
            CallUiState.Unavailable("通话信令未连接：核心/登录未就绪，无法发起真实通话。")
        } else {
            CallUiState.Ringing(
                callId = initialCallId,
                kind = kind,
                peer = peer,
                isCaller = isCaller,
                statusText = if (isCaller) "等待对方接受邀请" else "邀请你进行${if (kind == CallKind.VIDEO) "视频" else "语音"}通话",
            )
        },
    )
    val uiState: StateFlow<CallUiState> = _uiState.asStateFlow()

    private var acceptedAtMs: Long = 0L
    private var tickerJob: Job? = null
    private var currentCallId: String? = initialCallId

    /** 主叫进入页面即发起 invite；被叫等待接听（callId 由来电参数带入）。 */
    fun start() {
        val gw = gateway ?: return
        if (!isCaller) return
        val current = _uiState.value as? CallUiState.Ringing ?: return
        if (current.busy) return
        _uiState.value = current.copy(busy = true, statusText = "正在发起邀请…")
        viewModelScope.launch {
            runCatchingCancellable { gw.invite(peer.id, kind, conversationId) }
                .onSuccess { dto ->
                    currentCallId = dto.id
                    _uiState.value = CallUiState.Ringing(
                        callId = dto.id, kind = kind, peer = peer, isCaller = true,
                        statusText = "等待对方接受邀请",
                    )
                    refreshIce()
                }
                .onFailure { e ->
                    _uiState.value = CallUiState.Unavailable(
                        "发起通话失败：${e.message ?: "信令错误"}（未发起成功，不会伪造接通）。",
                    )
                }
        }
    }

    /** 被叫接听：真实 accept；成功后才启动本地计时。 */
    fun accept() {
        val gw = gateway ?: return
        val ringing = _uiState.value as? CallUiState.Ringing ?: return
        val callId = ringing.callId ?: return
        if (ringing.busy) return
        _uiState.value = ringing.copy(busy = true)
        viewModelScope.launch {
            runCatchingCancellable { gw.accept(callId) }
                .onSuccess { dto -> enterActive(dto) }
                .onFailure { e ->
                    _uiState.value = ringing.copy(busy = false, statusText = "接听失败：${e.message ?: "信令错误"}")
                }
        }
    }

    /** 被叫拒绝。 */
    fun decline() {
        val gw = gateway ?: return
        val callId = (_uiState.value as? CallUiState.Ringing)?.callId ?: currentCallId
        viewModelScope.launch {
            if (callId != null) runCatchingCancellable { gw.decline(callId) }
            stopTicker()
            _uiState.value = CallUiState.Ended(callId, "已拒绝")
        }
    }

    /** 任一方挂断（振铃期主叫=取消、被叫=拒绝，由服务端按角色裁定）。 */
    fun hangup() {
        val gw = gateway
        val callId = currentCallId ?: (_uiState.value as? CallUiState.Ringing)?.callId
        viewModelScope.launch {
            if (gw != null && callId != null) runCatchingCancellable { gw.hangup(callId) }
            stopTicker()
            val reason = when (_uiState.value) {
                is CallUiState.Ringing -> if (isCaller) "已取消" else "已拒绝"
                else -> "通话已结束"
            }
            _uiState.value = CallUiState.Ended(callId, reason)
        }
    }

    /** Active → ActiveLocked（锁定+加人布局）；非法阶段由状态机拒绝。 */
    fun lock() {
        val phase = phaseOf(_uiState.value) ?: return
        if (CallPhaseMachine.next(phase, CallEvent.LOCK) != CallPhase.ACTIVE_LOCKED) return
        updateActiveLike { it.copy(locked = true) }
    }

    /** ActiveLocked → Active。 */
    fun unlock() {
        val phase = phaseOf(_uiState.value) ?: return
        if (CallPhaseMachine.next(phase, CallEvent.UNLOCK) != CallPhase.ACTIVE) return
        updateActiveLike { it.copy(locked = false) }
    }

    fun toggleMic() = updateActiveLike { it.copy(micOn = !it.micOn) }
    fun toggleSpeaker() = updateActiveLike { it.copy(speakerOn = !it.speakerOn) }
    fun toggleCamera() = updateActiveLike { it.copy(cameraOn = !it.cameraOn) }

    /** 摄像头权限结果由平台层回传（D10）；无权限时画面退化为头像占位。 */
    fun setCameraPermission(granted: Boolean) =
        updateActiveLike { it.copy(cameraPermissionGranted = granted) }

    /** 点击画面：大小框内容互换（自己↔对方），不是翻转摄像头。 */
    fun swapVideo() = updateActiveLike { it.copy(smallIsSelf = CallVideoLayout.swapContent(it.smallIsSelf)) }

    /** 独立按钮：翻转前后摄，不改变大小框内容归属。 */
    fun flipCamera() = updateActiveLike { it.copy(frontFacing = CallVideoLayout.flipCamera(it.frontFacing)) }

    private fun enterActive(dto: CallSessionDto) {
        acceptedAtMs = System.currentTimeMillis()
        currentCallId = dto.id
        _uiState.value = CallUiState.Active(
            callId = dto.id,
            kind = dto.kind,
            peer = peer,
            elapsedMs = 0L,
            media = MediaChannelStatus.WAITING_CHANNEL,
        )
        startElapsedTicker()
        // refreshIce 是 suspend（真实 GET /api/call/ice），必须在协程内调用；失败由其内部兜底。
        viewModelScope.launch { refreshIce() }
    }

    /** 仅在 accepted 后累计本地时长；每 500ms 刷新，结束即取消。 */
    private fun startElapsedTicker() {
        stopTicker()
        tickerJob = viewModelScope.launch {
            while (true) {
                delay(500L)
                val elapsed = System.currentTimeMillis() - acceptedAtMs
                updateActiveLike { it.copy(elapsedMs = elapsed) }
            }
        }
    }

    private fun stopTicker() {
        tickerJob?.cancel()
        tickerJob = null
    }

    private suspend fun refreshIce() {
        val gw = gateway ?: return
        runCatchingCancellable { gw.ice() }.onSuccess { ice ->
            if (!ice.enabled) {
                // 无 TURN/SFU：保持 WAITING_CHANNEL，UI 展示“等待媒体通道”，不编造地址。
                updateActiveLike { it.copy(media = MediaChannelStatus.WAITING_CHANNEL) }
            }
        }
    }

    private fun phaseOf(state: CallUiState): CallPhase? = when (state) {
        is CallUiState.Ringing -> CallPhase.RINGING
        is CallUiState.Active -> CallPhase.ACTIVE
        is CallUiState.ActiveLocked -> CallPhase.ACTIVE_LOCKED
        is CallUiState.Ended -> CallPhase.ENDED
        is CallUiState.Unavailable -> CallPhase.UNAVAILABLE
    }

    /** 同时更新 Active / ActiveLocked 两种形态的共享控件字段。 */
    private fun updateActiveLike(transform: (CallUiState.Active) -> CallUiState.Active) {
        when (val s = _uiState.value) {
            is CallUiState.Active -> _uiState.value = transform(s)
            is CallUiState.ActiveLocked -> {
                val base = CallUiState.Active(
                    callId = s.callId, kind = s.kind, peer = s.peer, elapsedMs = s.elapsedMs,
                    micOn = s.micOn, speakerOn = s.speakerOn, cameraOn = s.cameraOn,
                    cameraPermissionGranted = s.cameraPermissionGranted, frontFacing = s.frontFacing,
                    smallIsSelf = s.smallIsSelf, locked = true, media = s.media,
                )
                val updated = transform(base)
                _uiState.value = CallUiState.ActiveLocked(
                    callId = updated.callId, kind = updated.kind, peer = updated.peer,
                    elapsedMs = updated.elapsedMs, micOn = updated.micOn, speakerOn = updated.speakerOn,
                    cameraOn = updated.cameraOn, cameraPermissionGranted = updated.cameraPermissionGranted,
                    frontFacing = updated.frontFacing, smallIsSelf = updated.smallIsSelf, media = updated.media,
                )
            }
            else -> Unit
        }
    }

    override fun onCleared() {
        stopTicker()
        super.onCleared()
    }
}
