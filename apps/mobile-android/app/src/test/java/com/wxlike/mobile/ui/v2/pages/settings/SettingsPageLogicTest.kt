package com.wxlike.mobile.ui.v2.pages.settings

import com.wxlike.mobile.ui.v2.domain.outbox.OutboxSummary
import com.wxlike.mobile.ui.v2.domain.session.SessionConnectionStatus
import com.wxlike.mobile.ui.v2.domain.session.connectionStatusLabel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 设置页纯逻辑单测（B-2）：不依赖 android / compose / FFI，用 JUnit4 真跑。
 * 覆盖服务器地址、发件箱副文案、补发文案、登出副文案、连接态标签。
 */
class SettingsPageLogicTest {

    @Test
    fun serverAddressSublabelFallsBackToUnconfigured() {
        assertEquals("https://wx.example", serverAddressSublabel("https://wx.example"))
        assertEquals("未配置", serverAddressSublabel(""))
    }

    @Test
    fun outboxSublabelBranches() {
        // 忙且无数据 → 加载中
        assertEquals("加载中…", outboxSublabel(outbox = null, busy = true, error = null))
        // 错误优先
        assertEquals("错误：网络断了", outboxSublabel(outbox = null, busy = false, error = "网络断了"))
        // 有数据 → 待发/失败计数
        val summary = OutboxSummary(pending = 3, failed = 2, entries = emptyList())
        assertEquals("待发 3 · 失败 2", outboxSublabel(outbox = summary, busy = false, error = null))
        // 空闲无数据 → 提示点击刷新
        assertEquals("暂无状态（点击刷新）", outboxSublabel(outbox = null, busy = false, error = null))
    }

    @Test
    fun flushOutboxMessageFormat() {
        assertEquals("已补发：发送 5，重试 1，失败 2", flushOutboxMessage(sent = 5, retrying = 1, failed = 2))
        assertEquals("已补发：发送 0，重试 0，失败 0", flushOutboxMessage(0, 0, 0))
    }

    @Test
    fun flushCellSublabelFallback() {
        assertEquals("将发送队列中的消息重新提交（flushOutbox）", flushCellSublabel(null))
        assertEquals("已补发：发送 1，重试 0，失败 0", flushCellSublabel("已补发：发送 1，重试 0，失败 0"))
    }

    @Test
    fun logoutSublabel() {
        assertEquals("正在退出…", logoutSublabel(loggingOut = true))
        assertEquals("repo.logout() 真实登出，成功后返回登录页", logoutSublabel(loggingOut = false))
    }

    @Test
    fun connectionStatusLabelMatchesLegacyBranches() {
        // 核心未就绪优先
        assertEquals("核心未就绪", connectionStatusLabel(SessionConnectionStatus.ONLINE, hasRepo = false))
        // 有仓库但状态 null
        assertEquals("连接状态未知", connectionStatusLabel(null, hasRepo = true))
        assertEquals("已连接（ONLINE）", connectionStatusLabel(SessionConnectionStatus.ONLINE, hasRepo = true))
        assertEquals("离线（OFFLINE）", connectionStatusLabel(SessionConnectionStatus.OFFLINE, hasRepo = true))
        assertEquals("未登录（SIGNED_OUT）", connectionStatusLabel(SessionConnectionStatus.SIGNED_OUT, hasRepo = true))
        // UNKNOWN 兜底走枚举名
        assertEquals("UNKNOWN", connectionStatusLabel(SessionConnectionStatus.UNKNOWN, hasRepo = true))
    }

    @Test
    fun unavailableToastConstantsAreHonest() {
        assertTrue(SETTINGS_SEARCH_UNAVAILABLE_TOAST.contains("未接入"))
        assertTrue(SETTINGS_PLUGIN_UNAVAILABLE_TOAST.contains("插件功能未接入"))
        assertFalse(SETTINGS_SEARCH_UNAVAILABLE_TOAST.isBlank())
    }

    @Test
    fun defaultUiStateIsEmptyAndNotBusy() {
        val s = SettingsUiState()
        assertEquals("", s.search)
        assertFalse(s.showMatrix)
        assertEquals(null, s.outbox)
        assertEquals(null, s.outboxError)
        assertFalse(s.outboxBusy)
        assertEquals(0, s.outboxRefresh)
        assertEquals(null, s.flushMsg)
        assertFalse(s.loggingOut)
        assertEquals(null, s.logoutError)
        assertEquals("", s.baseUrl)
    }
}
