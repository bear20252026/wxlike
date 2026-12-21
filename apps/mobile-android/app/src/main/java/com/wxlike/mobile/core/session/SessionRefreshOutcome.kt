package com.wxlike.mobile.core.session

/**
 * 401/EXPIRED 静默续期结果（issue #685 从已删除的 `SessionRefreshCoordinator.kt` 迁出，
 * 供 AppContainer 的 FFI `refresh_session()` 适配、[SessionRestoreCoordinator] 冷启动编排、
 * [SessionRequestRetry] / `SessionExecutor` 运行期重试共享）。
 *
 * 语义（与旧 Android 协调器保持一致，UI 零业务改动）：
 *  - [Refreshed]：续期成功且新凭证已加密落盘，调用方可拿它重试原请求；
 *  - [RefreshedUnpersisted]：服务端轮换成功、进程内凭证可用，但加密落盘失败
 *    （旧密文已清，本次进程可用，重启后需重新登录）；
 *  - [RefreshedInjectionFailed]：轮换成功但注入业务核心失败，**不得**映射为 Restored 假恢复；
 *  - [Unavailable]：网络/5xx/轮换响应损坏等瞬时失败，**保留密文与内存凭证**，可稍后重试；
 *  - [Failed]：服务端明确拒绝（refresh 重放吊销/过期/缺 refresh），调用方应清会话降级。
 *
 * 安全：本类型只携带凭证对象，不打印 token；FFI 适配层不得把 refresh_token 写进日志。
 */
sealed interface SessionRefreshOutcome {
    /** 携带可用新凭证的结果：调用方可以拿它重试原请求。 */
    interface CarriesCredential {
        val credential: SessionCredential
    }

    data class Refreshed(
        override val credential: SessionCredential,
    ) : SessionRefreshOutcome, CarriesCredential

    data class RefreshedUnpersisted(
        override val credential: SessionCredential,
        val reason: String,
    ) : SessionRefreshOutcome, CarriesCredential

    data class RefreshedInjectionFailed(
        override val credential: SessionCredential,
        val reason: String,
    ) : SessionRefreshOutcome, CarriesCredential

    data class Unavailable(val reason: String) : SessionRefreshOutcome

    data class Failed(val reason: String) : SessionRefreshOutcome
}
