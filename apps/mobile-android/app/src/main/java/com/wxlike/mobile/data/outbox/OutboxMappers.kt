package com.wxlike.mobile.data.outbox

import com.wxlike.mobile.ui.v2.domain.outbox.OutboxEntry
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxEntryState
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxFlushReport
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxSummary
import uniffi.wxlike_ffi.FlushReport
import uniffi.wxlike_ffi.OutboxEntry as FfiOutboxEntry
import uniffi.wxlike_ffi.OutboxState
import uniffi.wxlike_ffi.OutboxSummary as FfiOutboxSummary

/**
 * 发件箱线 FFI → domain 映射（架构边界 D6：只有 data 层允许 import uniffi）。
 *
 * UI 层只消费 `ui.v2.domain.outbox.*`；FFI 字段改名/枚举调整只影响本文件。
 * 与 A-1 `data/chat/ChatMappers.kt` 同范式：扩展函数 + 纯投影，不做 IO。
 */

/** FFI outbox 状态 → 领域枚举（穷尽映射，新增 FFI 枚举值时编译期提醒补全）。 */
fun OutboxState.toOutboxEntryState(): OutboxEntryState = when (this) {
    OutboxState.PENDING -> OutboxEntryState.PENDING
    OutboxState.SENT -> OutboxEntryState.SENT
    OutboxState.FAILED -> OutboxEntryState.FAILED
}

/** FFI 发件箱条目 → 领域条目；attempts 保持 Long。 */
fun FfiOutboxEntry.toOutboxEntry(): OutboxEntry = OutboxEntry(
    taskId = taskId,
    conv = conv,
    kind = kind,
    text = text,
    state = state.toOutboxEntryState(),
    attempts = attempts,
    lastError = lastError,
)

/** FFI 发件箱汇总 → 领域汇总（全局 pending/failed 以 Rust 回执为准，条目逐条映射）。 */
fun FfiOutboxSummary.toOutboxSummary(): OutboxSummary = OutboxSummary(
    pending = pending,
    failed = failed,
    entries = entries.map { it.toOutboxEntry() },
)

/** 补发结果 → 领域结果。 */
fun FlushReport.toOutboxFlushReport(): OutboxFlushReport = OutboxFlushReport(
    sent = sent,
    retrying = retrying,
    failed = failed,
)
