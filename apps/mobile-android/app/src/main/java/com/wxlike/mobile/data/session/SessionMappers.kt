package com.wxlike.mobile.data.session

import com.wxlike.mobile.ui.v2.domain.session.SessionConnectionStatus
import uniffi.wxlike_ffi.LiveState

/**
 * 会话/连接态 FFI → domain 映射（B-2，架构边界 D6：只有 data 层允许 import uniffi）。
 *
 * 与 `CoreRepository.mapLiveState`（投影到 core.ConnectionState）同口径，但这里投影到
 * `ui.v2.domain.session.SessionConnectionStatus`，供设置页经 SessionRepository 接口消费，
 * UI 不直接引用 FFI `LiveState`。
 */

/** FFI [LiveState]? → 域 [SessionConnectionStatus]?；null 透传为 null（尚未发射/核心未就绪）。 */
fun LiveState?.toSessionConnectionStatus(): SessionConnectionStatus? = when (this) {
    null -> null
    LiveState.ONLINE -> SessionConnectionStatus.ONLINE
    LiveState.OFFLINE -> SessionConnectionStatus.OFFLINE
    LiveState.SIGNED_OUT -> SessionConnectionStatus.SIGNED_OUT
}
