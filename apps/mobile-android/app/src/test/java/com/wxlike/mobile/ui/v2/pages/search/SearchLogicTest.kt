package com.wxlike.mobile.ui.v2.pages.search

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 搜索页纯逻辑单测（kotlinc + JUnit4 真跑）。
 * 覆盖：最近搜索写入去重/置顶/上限/空串、展开收起切片、本地过滤、持久化编解码。
 */
class SearchLogicTest {

    @Test
    fun recent_addNew_frontAndCapAt20() {
        var recent = emptyList<String>()
        repeat(25) { i -> recent = RecentSearchHistory.add(recent, "q$i") }
        assertEquals(20, recent.size)
        assertEquals("q24", recent.first())
    }

    @Test
    fun recent_duplicateCaseInsensitive_movesToFrontAndDedups() {
        val initial = listOf("腾讯云", "即梦ai", "天气")
        val result = RecentSearchHistory.add(initial, "  腾讯云 ")
        assertEquals(3, result.size)
        assertEquals("腾讯云", result.first())
        assertEquals(listOf("腾讯云", "即梦ai", "天气"), result)
    }

    @Test
    fun recent_blankQuery_noop() {
        assertEquals(listOf("a"), RecentSearchHistory.add(listOf("a"), "   "))
    }

    @Test
    fun recent_clear_isEmpty() {
        assertTrue(RecentSearchHistory.clear().isEmpty())
    }

    @Test
    fun recent_visible_collapsedSixThenExpandedAll() {
        val all = (1..10).map { "q$it" }
        assertEquals(6, RecentSearchHistory.visible(all, expanded = false).size)
        assertEquals(10, RecentSearchHistory.visible(all, expanded = true).size)
    }

    @Test
    fun filter_matchesTitleOrSubtitle_caseInsensitive() {
        val items = listOf(
            SearchableItem("1", "张三", "朋友"),
            SearchableItem("2", "李四", "同事"),
            SearchableItem("3", "王五", "群聊"),
        )
        assertEquals(listOf("1"), SearchResultFilter.filterItems(items, "张").map { it.id })
        assertEquals(listOf("3"), SearchResultFilter.filterItems(items, "群聊").map { it.id })
        assertTrue(SearchResultFilter.filterItems(items, "").isEmpty())
        assertTrue(SearchResultFilter.filterItems(items, "不存在").isEmpty())
    }

    @Test
    fun codec_roundTrip_preservesOrderAndSpaces() {
        val original = listOf("腾讯", "a b", "c")
        val encoded = RecentSearchCodec.encode(original)
        assertEquals(original, RecentSearchCodec.decode(encoded))
    }

    @Test
    fun codec_decodeNullBlankAndSegments() {
        assertTrue(RecentSearchCodec.decode(null).isEmpty())
        assertTrue(RecentSearchCodec.decode("  \u0001  ").isEmpty())
        assertEquals(listOf("a", "b"), RecentSearchCodec.decode("a\u0001b"))
    }
}
