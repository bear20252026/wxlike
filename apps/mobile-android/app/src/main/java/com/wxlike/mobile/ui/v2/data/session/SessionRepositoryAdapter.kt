package com.wxlike.mobile.ui.v2.data.session

import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.session.toSessionConnectionStatus
import com.wxlike.mobile.ui.v2.domain.session.SessionConnectionStatus
import com.wxlike.mobile.ui.v2.domain.session.SessionRepository
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.map

/**
 * 会话/连接态域仓库的 UI 层适配入口（B-2，照抄 A-2 三层范式）。
 *
 * 本类位于 `ui/v2/data/session`，**不 import uniffi**：连接态流委托 [CoreRepository.liveState]，
 * 经 data 层 `com.wxlike.mobile.data.session.SessionMappers` 投影为域枚举；登出委托
 * [CoreRepository.logout]。UI（设置页）只依赖 [SessionRepository] 接口与
 * [SessionConnectionStatus]。
 *
 * 构造方式：`remember(repo) { repo?.let { SessionRepositoryAdapter(it) } }`。
 */
class SessionRepositoryAdapter(
    private val core: CoreRepository,
) : SessionRepository {

    override val connectionState: Flow<SessionConnectionStatus?> =
        core.liveState.map { it.toSessionConnectionStatus() }

    override suspend fun logout() {
        core.logout()
    }
}
