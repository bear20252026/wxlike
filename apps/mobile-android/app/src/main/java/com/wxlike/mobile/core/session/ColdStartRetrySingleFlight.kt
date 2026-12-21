package com.wxlike.mobile.core.session

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * 冷启动「重试」的容器级单飞闸（纯 Kotlin，不依赖 Android，可 JVM 单测）。
 *
 * 背景（审计 P1-3）：冷启动 refresh 网络失败进入 SessionRestoreState.Unavailable 后，
 * 慢网下用户连点「重试」，若每次都新建独立刷新编排，各编排内部的单飞互不共享，会并发用同一枚
 * 一次性 refresh_token 打两次 `/api/sessions/refresh`；败者的降级清理可能在胜者落盘/注入之后
 * 清掉新凭证，导致误登出，极端情况下触发 refresh 重放吊销。issue #685 后刷新统一走 FFI
 * `refresh_session()`（Rust 状态机单飞），本闸仍负责冷启动重试入口的容器级并发去重。
 *
 * 语义：
 *  - 并发调用 [run] 时，第二次起复用同一个在途 [Deferred]，**绝不**并发执行 [action]；
 *  - 在途结束（成功/失败/取消）后槽位清空，下一次点击（如失败落 Unavailable 后再次重试）
 *    可以重新发起；
 *  - [action] 运行在传入的容器级 [scope]（生产为 AppContainer.appScope，SupervisorJob + IO），
 *    调用方协程取消只中断对 [Deferred.await] 的等待，不取消容器级刷新 Job，避免页面离开/重组
 *    中断已在服务端消费一次性 refresh 的请求（审计 P3-4 第 4 条：冷启动重试统一挂 appScope）。
 */
class ColdStartRetrySingleFlight {

    private val claimLock = Mutex()

    @Volatile
    private var inFlight: Deferred<Unit>? = null

    /**
     * 并发单飞执行 [action]：已有在途任务时复用其结果（等待者不重复执行）；
     * 无在途任务时在 [scope] 中启动新任务并返回其结果。
     */
    suspend fun run(scope: CoroutineScope, action: suspend () -> Unit) {
        val deferred = claimLock.withLock {
            val active = inFlight?.takeIf { it.isActive }
            if (active != null) {
                active
            } else {
                scope.async {
                    try {
                        action()
                    } finally {
                        // 最佳努力清槽：若本 Job 已被取消，withLock 可能立即抛 CancellationException，
                        // 包 runCatching 避免掩盖取消；即使没清掉，下一次 run 的 takeIf { isActive }
                        // 也会因 isActive=false 而新建任务，不会卡死。
                        runCatching {
                            claimLock.withLock {
                                if (inFlight === coroutineContext[Job]) {
                                    inFlight = null
                                }
                            }
                        }
                    }
                }.also { inFlight = it }
            }
        }
        deferred.await()
    }
}
