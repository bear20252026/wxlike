package com.wxlike.mobile.ui.v2.feature.favorites

import com.wxlike.mobile.data.favorites.FavoriteItem
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** 发送收藏：tab 过滤 / 搜索 / 单选 / 日期 的纯 JVM 单测。 */
class FavoritesLogicTest {

    private fun item(id: String, title: String, source: String, sender: String, kind: String) =
        FavoriteItem(id = id, title = title, source = source, sender = sender, dateMs = 0L, kind = kind)

    private val items = listOf(
        item("1", "季度报告.pdf", "文件传输助手", "我", "file"),
        item("2", "https://example.com/article", "公众号", "科技日报", "link"),
        item("3", "语音消息", "张三", "张三", "voice"),
        item("4", "点餐小程序", "群聊", "李四", "miniapp"),
        item("5", "会议纪要.docx", "工作群", "王五", "file"),
    )

    @Test
    fun tab_filter_matches_kind() {
        assertEquals(5, FavoritesLogic.filterByTab(items, FavoriteTab.RECENT).size)
        assertEquals(2, FavoritesLogic.filterByTab(items, FavoriteTab.FILE).size)
        assertEquals(1, FavoritesLogic.filterByTab(items, FavoriteTab.LINK).size)
        assertEquals(1, FavoritesLogic.filterByTab(items, FavoriteTab.VOICE).size)
        assertEquals(1, FavoritesLogic.filterByTab(items, FavoriteTab.MINI).size)
    }

    @Test
    fun query_matches_title_source_sender_kind_case_insensitive() {
        assertEquals(1, FavoritesLogic.filterByQuery(items, "pdf").size)
        assertEquals(1, FavoritesLogic.filterByQuery(items, "科技日报").size)
        assertEquals(1, FavoritesLogic.filterByQuery(items, "张三").size)
        assertEquals(1, FavoritesLogic.filterByQuery(items, "MINIAPP").size)
        assertEquals(5, FavoritesLogic.filterByQuery(items, "  ").size)
        assertEquals(0, FavoritesLogic.filterByQuery(items, "不存在的关键字").size)
    }

    @Test
    fun apply_filters_tab_then_query() {
        // 文件 tab 内再搜 docx
        val r = FavoritesLogic.apply(items, FavoriteTab.FILE, "docx")
        assertEquals(listOf("5"), r.map { it.id })
        // 链接 tab 搜 pdf 无结果（不跨 tab）
        assertTrue(FavoritesLogic.apply(items, FavoriteTab.LINK, "pdf").isEmpty())
    }

    @Test
    fun single_selection_toggle_and_send_availability() {
        // 初始未选（null）点击 → 选中该 id
        assertEquals("1", FavoritesLogic.toggleSelection(null, "1"))
        assertEquals(null, FavoritesLogic.toggleSelection("1", "1")) // 再点取消
        assertEquals("2", FavoritesLogic.toggleSelection("1", "2")) // 切换
        assertFalse(FavoritesLogic.canSend(null))
        assertFalse(FavoritesLogic.canSend("  "))
        assertTrue(FavoritesLogic.canSend("1"))
    }

    @Test
    fun format_date_empty_for_non_positive_and_iso_for_valid() {
        assertEquals("", FavoritesLogic.formatDate(0L))
        assertEquals("", FavoritesLogic.formatDate(-1L))
        val d = FavoritesLogic.formatDate(1_700_000_000_000L)
        assertTrue(Regex("\\d{4}-\\d{2}-\\d{2}").matches(d))
    }
}
