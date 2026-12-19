package com.wxlike.mobile.ui.v2.feature.call

/**
 * 单聊通话页 UI 层纯模型（Phase 1）。
 *
 * 边界（D6）：本文件位于 `ui` 层，**不 import uniffi.wxlike_ffi.***，也不依赖 android.*；
 * 通话信令网关契约与线模型（`CallKind` / `CallSessionDto` / `CallIceInfo` /
 * `CallSignalingException` / `CallSignalingGateway`）及 HTTP 实现已物理下沉到
 * `com.wxlike.mobile.data.call`（issue #637 Android 残留收口），由 `di.AppContainer`
 * 装配并经 CompositionLocal 注入 CallScreen/CallViewModel；本文件只保留页面展示态模型。
 *
 * 诚实原则：当前服务端**没有媒体通道**（无 SFU/TURN/DTLS-SRTP，`GET /api/call/ice`
 * 在未配置 TURN 时返回 `{enabled:false,reason:"turn_not_configured"}`），因此通话页只做
 * “受真实信令状态驱动”的骨架：信令真实走 data 层网关，远端画面一律占位，绝不伪造视频/接通计时。
 */

/** 通话对端展示信息（版式示例，禁止硬编码真实联系人；由路由参数/资料层注入）。 */
data class CallPeer(
    val id: String,
    val name: String,
    val wxid: String = "",
    val avatarSeed: String = id,
)

/** 媒体通道状态：无 SFU/TURN 时恒为等待占位，不显示假视频。 */
enum class MediaChannelStatus {
    /** 媒体通道未建立（turn_not_configured / 无 SFU）：远端画面显示“等待媒体通道”。 */
    WAITING_CHANNEL,

    /** 媒体通道已建立（Phase 2 接入 WebRTC/SFU 后才会出现）。 */
    CONNECTED,
}
