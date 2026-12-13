package com.wxlike.mobile.ui.v2.feature.call

/**
 * 单聊通话域纯模型（Phase 1）。
 *
 * 边界（D6）：本文件位于 `ui` 层，**不 import uniffi.wxlike_ffi.***，也不依赖 android.*；
 * 服务端 `CallSessionView`（`crates/platform/src/domain/call_signaling.rs`）由
 * [CallSignalingGateway] 的 Android/HTTP 实现解析成本文件的 [CallSessionDto]。
 *
 * 诚实原则：当前服务端**没有媒体通道**（无 SFU/TURN/DTLS-SRTP，`GET /api/call/ice`
 * 在未配置 TURN 时返回 `{enabled:false,reason:"turn_not_configured"}`），因此通话页只做
 * “受真实信令状态驱动”的骨架：信令（invite/accept/decline/hangup）真实走 HTTP，
 * 远端画面一律占位，绝不伪造视频/接通计时。
 */

/** 通话类型：由真实信令 `kind`（audio|video）决定，不能只改 UI 标签。 */
enum class CallKind(val wire: String) {
    AUDIO("audio"),
    VIDEO("video"),
    ;

    companion object {
        fun fromWire(value: String?): CallKind =
            if (value?.trim()?.equals("video", ignoreCase = true) == true) VIDEO else AUDIO
    }
}

/** 通话对端展示信息（版式示例，禁止硬编码真实联系人；由路由参数/资料层注入）。 */
data class CallPeer(
    val id: String,
    val name: String,
    val wxid: String = "",
    val avatarSeed: String = id,
)

/** 服务端 `CallSessionView` 的本地纯模型（字段与 snake_case JSON 契约一一对应）。 */
data class CallSessionDto(
    val id: String,
    val convId: String,
    val callerId: String,
    val calleeId: String,
    val kind: CallKind,
    val state: String,
    val createdAtMs: Long,
    val endedAtMs: Long,
) {
    /** 服务端 accepted 才代表真正接通（本地时钟计时的唯一合法起点）。 */
    val isAccepted: Boolean get() = state == STATE_ACCEPTED

    val isTerminal: Boolean get() = state in TERMINAL_STATES

    companion object {
        const val STATE_RINGING = "ringing"
        const val STATE_ACCEPTED = "accepted"
        const val STATE_ENDED = "ended"
        const val STATE_DECLINED = "declined"
        const val STATE_CANCELED = "canceled"
        const val STATE_MISSED = "missed"

        val TERMINAL_STATES: Set<String> =
            setOf(STATE_ENDED, STATE_DECLINED, STATE_CANCELED, STATE_MISSED)
    }
}

/** `GET /api/call/ice` 的诚实探测结果。 */
data class CallIceInfo(
    val enabled: Boolean,
    val reason: String? = null,
    val uris: List<String> = emptyList(),
    val credentialEndpoint: String? = null,
)

/** 信令失败：携带服务端稳定 code（如 ILLEGAL_CALL_TRANSITION / 401），UI 明确展示。 */
class CallSignalingException(
    message: String,
    val code: String? = null,
    cause: Throwable? = null,
) : Exception(message, cause)

/**
 * 通话信令网关（D10：通话走 platform/api，页面不直接散落 HttpURLConnection/权限代码）。
 *
 * 真实实现见 `AndroidHttpCallSignalingGateway`（feature 层 HTTP，不碰 FFI）；
 * 核心未就绪/未登录时由 VM 注入空实现并落 [CallUiState.Unavailable]，不做假成功。
 */
interface CallSignalingGateway {
    /** 主叫发起：`POST /api/call/invite`，body `{callee_id, kind, conv_id?}`。 */
    suspend fun invite(calleeId: String, kind: CallKind, convId: String?): CallSessionDto

    /** 被叫接听：`POST /api/call/{id}/accept`。 */
    suspend fun accept(callId: String): CallSessionDto

    /** 被叫拒绝：`POST /api/call/{id}/decline`。 */
    suspend fun decline(callId: String): CallSessionDto

    /** 任一方挂断：`POST /api/call/{id}/hangup`（振铃期按角色记取消/拒绝）。 */
    suspend fun hangup(callId: String): CallSessionDto

    /** ICE/TURN 探测：`GET /api/call/ice`。 */
    suspend fun ice(): CallIceInfo
}

/** 媒体通道状态：无 SFU/TURN 时恒为等待占位，不显示假视频。 */
enum class MediaChannelStatus {
    /** 媒体通道未建立（turn_not_configured / 无 SFU）：远端画面显示“等待媒体通道”。 */
    WAITING_CHANNEL,

    /** 媒体通道已建立（Phase 2 接入 WebRTC/SFU 后才会出现）。 */
    CONNECTED,
}
