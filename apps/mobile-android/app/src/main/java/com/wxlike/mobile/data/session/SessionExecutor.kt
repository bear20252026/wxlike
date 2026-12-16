package com.wxlike.mobile.data.session

import com.wxlike.mobile.core.session.SessionRefreshTrigger
import com.wxlike.mobile.core.session.SessionRequestRetry

/**
 * 数据层运行期 401 续期重试执行器（issue #528 Batch C2）。
 *
 * 构造函数直接注入 [SessionRefreshTrigger]（依赖倒置：data 层只依赖 `core.session` 端口，
 * 不 import `di.AppContainer`），替代旧 `CoreRepository` 构造后回填的
 * `@Volatile var sessionRefreshTrigger`，消除仓库与容器之间的构造后回填环。
 *
 * 内部复用 [SessionRequestRetry] 的纯编排：首次 Unauthorized → 触发单飞续期 → 成功后重试一次；
 * 网络/5xx 瞬时失败抛 `SessionRefreshUnavailableException`（不清密文、不踢登录）；
 * 服务端明确拒绝则把原始 401 原样上抛，由容器状态机切登录页。
 */
class SessionExecutor(
    refreshTrigger: SessionRefreshTrigger,
) {
    private val retry = SessionRequestRetry(
        refresh = { refreshTrigger.refreshSessionAfterUnauthorized() },
    )

    /** 仅用于幂等读请求的 401 包装：首次 Unauthorized 触发续期，成功后重试一次。 */
    suspend fun <T> withSessionRetry(block: suspend () -> T): T = retry.execute(block)
}
