package com.wxlike.mobile.ui.v2.domain.outbox

/**
 * 发件箱域模型（A-2，架构边界 D6）。
 *
 * 本包只放 Kotlin 值类型与纯逻辑，**禁止 import uniffi**：FFI `OutboxState / OutboxSummary /
 * OutboxEntry / FlushReport` 只允许出现在 `com.wxlike.mobile.data.outbox.OutboxMappers`，
 * 由它投影成本文件的稳定模型。UI（ui/components/OutboxPanel）只依赖这里的类型与
 * [OutboxRepository] 接口。
 *
 * 发件箱真相在 Rust 持久 outbox（SQLite），本域不维护第二套发送队列；这里只做展示投影与
 * 纯状态归并。
 */

/** 发件箱条目状态（来源 FFI OutboxState，一一对应，UI 不再直接引用 uniffi 枚举）。 */
enum class OutboxEntryState {
    /** 还没发出去，或在退避重试中。 */
    PENDING,

    /** 已被服务端确认发送。 */
    SENT,

    /** 不再自动重试（服务端明确拒绝或尝试次数用尽）。 */
    FAILED,
}

/** 状态中文文案（与旧 OutboxPanel 内联 when 逐字一致：待发送 / 已发送 / 失败）。 */
fun OutboxEntryState.displayLabel(): String = when (this) {
    OutboxEntryState.PENDING -> "待发送"
    OutboxEntryState.SENT -> "已发送"
    OutboxEntryState.FAILED -> "失败"
}

/** 是否可手动重试：旧 UI 仅对 FAILED / PENDING 显示「重试」按钮。 */
fun OutboxEntryState.canRetry(): Boolean =
    this == OutboxEntryState.FAILED || this == OutboxEntryState.PENDING

/** 发件箱单条条目（来源 FFI OutboxEntry）。 */
data class OutboxEntry(
    val taskId: String,
    val conv: String,
    val kind: String,
    val text: String,
    val state: OutboxEntryState,
    /** 已经失败过几次。 */
    val attempts: Long,
    val lastError: String,
)

/** 发件箱汇总（来源 FFI OutboxSummary：全局计数 + 需要渲染的条目）。 */
data class OutboxSummary(
    val pending: Long,
    val failed: Long,
    val entries: List<OutboxEntry>,
)

/** 立即补发结果（来源 FFI FlushReport）。 */
data class OutboxFlushReport(
    val sent: Long,
    /** 失败但还会重试。 */
    val retrying: Long,
    /** 失败且不再重试。 */
    val failed: Long,
)

/** 补发完成提示文案（与旧 OutboxPanel 内联字符串逐字一致）。 */
fun OutboxFlushReport.summaryText(): String =
    "补发完成：发送 $sent，重试 $retrying，失败 $failed"

/** 按条目状态归并出的计数（纯逻辑派生；权威 pending/failed 仍以 Rust [OutboxSummary] 汇总为准）。 */
data class OutboxCounts(
    val pending: Long,
    val sent: Long,
    val failed: Long,
    val total: Long,
)

/**
 * 发件箱状态归并：把条目列表按 [OutboxEntry.state] 聚合成 [OutboxCounts]。
 * 纯 Kotlin、无 Android/FFI 依赖，便于 JVM 单测；UI 展示的全局计数仍用 Rust 回执，
 * 本函数供未来本地派生/测试使用，不改变既有刷新语义。
 */
fun mergeOutboxCounts(entries: List<OutboxEntry>): OutboxCounts {
    var pending = 0L
    var sent = 0L
    var failed = 0L
    entries.forEach { entry ->
        when (entry.state) {
            OutboxEntryState.PENDING -> pending++
            OutboxEntryState.SENT -> sent++
            OutboxEntryState.FAILED -> failed++
        }
    }
    return OutboxCounts(pending = pending, sent = sent, failed = failed, total = entries.size.toLong())
}
