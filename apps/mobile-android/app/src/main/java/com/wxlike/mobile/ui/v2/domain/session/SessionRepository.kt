package com.wxlike.mobile.ui.v2.domain.session

import kotlinx.coroutines.flow.Flow

/**
 * 会话/连接态域仓库接口（B-2，照抄 A-2 三层范式）。
 *
 * UI（设置页）只依赖本接口与 [SessionConnectionStatus]，不 import 任何 `uniffi` 类型。
 * 实现位于 `ui/v2/data/session/SessionRepositoryAdapter`（FFI-free），委托
 * `com.wxlike.mobile.data.CoreRepository` 的 `liveState` 流与 `logout()`；FFI ↔ domain 映射在
 * `com.wxlike.mobile.data.session.SessionMappers` 完成。
 */
interface SessionRepository {

    /** 权威连接态流（FFI LiveState 经 mapper 投影；核心未就绪时 UI 不派生 adapter）。 */
    val connectionState: Flow<SessionConnectionStatus?>

    /** 真实登出（底层 FFI logout）；失败原样抛出，UI 落错误态且不跳转。 */
    suspend fun logout()
}
