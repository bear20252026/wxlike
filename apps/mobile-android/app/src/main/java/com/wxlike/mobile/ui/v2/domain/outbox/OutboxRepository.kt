package com.wxlike.mobile.ui.v2.domain.outbox

/**
 * 发件箱域仓库接口（A-2，照抄 A-1 ChatRepository 三层范式）。
 *
 * UI（ui/components/OutboxPanel）只依赖本接口与 [OutboxSummary] 等值类型，不 import 任何
 * `uniffi` 类型。实现位于 `ui/v2/data/outbox/OutboxRepositoryAdapter`（FFI-free 适配层），
 * 它委托 `com.wxlike.mobile.data.CoreRepository` 的 outbox 投影方法（`outboxDomain*`）；
 * FFI ↔ domain 映射在 `com.wxlike.mobile.data.outbox.OutboxMappers`（data 层允许 import FFI）。
 *
 * 约定：
 * - 读/写动作均为 suspend（底层 FFI 阻塞 IO，由 data 层切到 Dispatchers.IO）；
 *   [coreHandlePendingJobs] 是 CoreHandle 诊断计数，底层非 suspend，故接口也保持普通函数。
 * - 失败原样抛出 `com.wxlike.mobile.core.CoreFailure`（或异常），UI 落真实错误态。
 * - 发送状态真相在 Rust 持久 outbox；本接口不维护第二套发送队列。
 */
interface OutboxRepository {

    /** 读取持久 outbox 汇总（全局计数 + 条目列表）。 */
    suspend fun status(): OutboxSummary

    /** 立即补发全部可重试任务，返回发送/重试/失败计数。 */
    suspend fun flush(): OutboxFlushReport

    /** 重试单条任务（复用同一 task_id=幂等键），返回最新汇总。 */
    suspend fun retry(taskId: String): OutboxSummary

    /** 丢弃单条任务；返回 FFI 回执 Boolean。 */
    suspend fun drop(taskId: String): Boolean

    /** CoreHandle FFI 工作队列长度（诊断用，非持久 outbox 条数）。 */
    fun coreHandlePendingJobs(): Long
}
