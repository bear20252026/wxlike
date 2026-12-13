package com.wxlike.mobile.ui.v2.domain.outbox

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 发件箱域纯逻辑单测（A-2）。
 *
 * 覆盖从 OutboxPanel 下沉到 domain 的状态文案 / 可重试判定 / 补发提示文案 / 状态归并，
 * 保证 UI 去 FFI 后交互与文案不变：
 *  - 状态中文：待发送 / 已发送 / 失败；
 *  - 仅 PENDING / FAILED 显示「重试」；
 *  - 补发完成提示与旧内联字符串逐字一致；
 *  - mergeOutboxCounts 按状态归并计数。
 */
class OutboxDomainLogicTest {

    private fun entry(taskId: String, state: OutboxEntryState, attempts: Long = 0L) =
        OutboxEntry(
            taskId = taskId,
            conv = "c1",
            kind = "text",
            text = "t",
            state = state,
            attempts = attempts,
            lastError = "",
        )

    @Test
    fun labels_matchLegacyChinese() {
        assertEquals("待发送", OutboxEntryState.PENDING.displayLabel())
        assertEquals("已发送", OutboxEntryState.SENT.displayLabel())
        assertEquals("失败", OutboxEntryState.FAILED.displayLabel())
    }

    @Test
    fun retryable_onlyPendingAndFailed() {
        assertTrue(OutboxEntryState.PENDING.canRetry())
        assertTrue(OutboxEntryState.FAILED.canRetry())
        assertFalse(OutboxEntryState.SENT.canRetry())
    }

    @Test
    fun flushReportText_matchesLegacyFormat() {
        val report = OutboxFlushReport(sent = 3, retrying = 1, failed = 2)
        assertEquals("补发完成：发送 3，重试 1，失败 2", report.summaryText())
    }

    @Test
    fun mergeCounts_groupsByState() {
        val entries = listOf(
            entry("1", OutboxEntryState.PENDING),
            entry("2", OutboxEntryState.PENDING),
            entry("3", OutboxEntryState.SENT),
            entry("4", OutboxEntryState.FAILED),
        )
        val counts = mergeOutboxCounts(entries)
        assertEquals(2L, counts.pending)
        assertEquals(1L, counts.sent)
        assertEquals(1L, counts.failed)
        assertEquals(4L, counts.total)
    }

    @Test
    fun mergeCounts_empty_allZero() {
        val counts = mergeOutboxCounts(emptyList())
        assertEquals(0L, counts.pending)
        assertEquals(0L, counts.sent)
        assertEquals(0L, counts.failed)
        assertEquals(0L, counts.total)
    }
}
