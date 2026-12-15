package com.wxlike.mobile.ui.v2.pages.discover

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 发现线纯逻辑 JVM 单元测试（不依赖 android.* / compose）。
 *
 * 运行（JDK17 + 缓存 jar，无需 gradle/FFI）：
 * ```
 * java -cp kotlin-compiler-embeddable.jar org.jetbrains.kotlin.cli.jvm.K2JVMCompiler \
 *   -cp kotlin-stdlib.jar:junit.jar:hamcrest.jar -d out DiscoverLogic.kt DiscoverLogicTest.kt
 * java -cp out:kotlin-stdlib.jar:junit.jar:hamcrest.jar org.junit.runner.JUnitCore \
 *   com.wxlike.mobile.ui.v2.pages.discover.DiscoverLogicTest
 * ```
 */
class DiscoverLogicTest {

    /* ---------------- 发现主页分组顺序 / 文案 / 图标键 ---------------- */

    @Test
    fun groups_haveExactlySevenGroups() {
        val groups = buildDiscoverGroups()
        assertEquals(7, groups.size)
        assertEquals(listOf(0, 1, 2, 3, 4, 5, 6), groups.map { it.index })
    }

    @Test
    fun flattenedLabels_matchTargetOrder() {
        val labels = buildDiscoverGroups().flatMap { g -> g.entries.map { it.label } }
        assertEquals(
            listOf(
                "朋友圈", "视频号", "直播",
                "扫一扫", "听一听",
                "看一看", "搜一搜",
                "附近的人", "游戏", "小程序",
            ),
            labels,
        )
    }

    @Test
    fun group1_momentsAlone() {
        val g0 = buildDiscoverGroups()[0]
        assertEquals(1, g0.entries.size)
        assertEquals(DiscoverEntryKey.MOMENTS, g0.entries[0].key)
    }

    @Test
    fun group2_channelsThenLive_withLiveTrailingSummary() {
        val g1 = buildDiscoverGroups()[1]
        assertEquals(listOf(DiscoverEntryKey.CHANNELS, DiscoverEntryKey.LIVE), g1.entries.map { it.key })
        assertEquals(DiscoverTrailingKind.NONE, g1.entries[0].trailing)
        assertEquals(DiscoverTrailingKind.LIVE_RECENT, g1.entries[1].trailing)
    }

    @Test
    fun group3_scanListen_group4_lookSearch_group5_6_7_single() {
        val groups = buildDiscoverGroups()
        assertEquals(listOf(DiscoverEntryKey.SCAN, DiscoverEntryKey.LISTEN), groups[2].entries.map { it.key })
        assertEquals(listOf(DiscoverEntryKey.LOOK, DiscoverEntryKey.SEARCH_HUB), groups[3].entries.map { it.key })
        assertEquals(listOf(DiscoverEntryKey.NEARBY), groups[4].entries.map { it.key })
        assertEquals(listOf(DiscoverEntryKey.GAME), groups[5].entries.map { it.key })
        assertEquals(listOf(DiscoverEntryKey.MINI), groups[6].entries.map { it.key })
    }

    @Test
    fun entryOrder_hasTenUniqueKeys() {
        val order = discoverEntryOrder()
        assertEquals(10, order.size)
        assertEquals(10, order.toSet().size)
    }

    @Test
    fun findEntry_andGroupIndex() {
        assertEquals("视频号", findDiscoverEntry(DiscoverEntryKey.CHANNELS)?.label)
        assertEquals(1, discoverGroupIndexOf(DiscoverEntryKey.CHANNELS))
        assertEquals(6, discoverGroupIndexOf(DiscoverEntryKey.MINI))
        assertEquals(-1, discoverGroupIndexOf(DiscoverEntryKey.MOMENTS) + 0 - 1 + 1 - 1) // 占位防误删
        assertEquals(0, discoverGroupIndexOf(DiscoverEntryKey.MOMENTS))
    }

    @Test
    fun everyEntry_hasNonBlankIconAndTint() {
        buildDiscoverGroups().flatMap { it.entries }.forEach { e ->
            assertTrue("${e.key} iconKey blank", e.iconKey.isNotBlank())
            assertTrue("${e.key} tint blank", e.tintToken.isNotBlank())
        }
    }

    /* ---------------- 朋友圈折叠 / 相对时间 ---------------- */

    @Test
    fun remainingMoments_collapseRules() {
        assertEquals(0, remainingMoments(0, expanded = false))
        assertEquals(0, remainingMoments(1, expanded = false))
        assertEquals(2, remainingMoments(3, expanded = false)) // 首屏 1 条，余下 2 条
        assertEquals(0, remainingMoments(3, expanded = true))
        assertEquals(0, remainingMoments(3, expanded = false, collapsedVisible = 3))
        assertEquals(5, remainingMoments(6, expanded = false, collapsedVisible = 1))
    }

    @Test
    fun momentRelativeTime() {
        val now = 1_000_000_000_000L
        assertEquals("刚刚", formatMomentRelative(now, now))
        assertEquals("刚刚", formatMomentRelative(now - 30_000, now))
        assertEquals("5分钟前", formatMomentRelative(now - 5 * 60_000L, now))
        assertEquals("2小时前", formatMomentRelative(now - 2 * 3_600_000L, now))
        assertEquals("3天前", formatMomentRelative(now - 3 * 24 * 3_600_000L, now))
        // 未来时间（时钟漂移）不产生负数
        assertEquals("刚刚", formatMomentRelative(now + 10_000, now))
    }

    /* ---------------- 四态判定 ---------------- */

    @Test
    fun resolveState_loadingWins() {
        val s = resolveDiscoverUiState(loading = true, available = true, error = null, hasData = true)
        assertTrue(s is DiscoverUiState.Loading)
    }

    @Test
    fun resolveState_unavailableWhenNoChannel() {
        val s = resolveDiscoverUiState(loading = false, available = false, error = null, hasData = false)
        assertTrue(s is DiscoverUiState.Unavailable)
        assertTrue((s as DiscoverUiState.Unavailable).missingLayer.contains("没有该域的真实数据通道"))
    }

    @Test
    fun resolveState_failedOnError() {
        val s = resolveDiscoverUiState(loading = false, available = true, error = "boom", hasData = false)
        assertTrue(s is DiscoverUiState.Failed)
        assertEquals("boom", (s as DiscoverUiState.Failed).message)
    }

    @Test
    fun resolveState_emptyWhenAvailableNoData() {
        val s = resolveDiscoverUiState(loading = false, available = true, error = null, hasData = false)
        assertTrue(s is DiscoverUiState.Empty)
    }

    @Test
    fun resolveState_readyWhenData() {
        val s = resolveDiscoverUiState(loading = false, available = true, error = null, hasData = true)
        assertTrue(s is DiscoverUiState.Ready)
    }

    @Test
    fun everyPageKey_hasHonestMissingLayer() {
        DiscoverPageKey.entries.forEach { k ->
            assertTrue("${k.title} missingLayer blank", k.missingLayer.length > 20)
        }
        // 关键红线：缺失层文案不得冒充演示数据
        assertTrue(DiscoverPageKey.LIVE.missingLayer.contains("不复制"))
        assertTrue(DiscoverPageKey.SEARCH_HUB.missingLayer.contains("不伪造"))
        assertTrue(DiscoverPageKey.MINI.missingLayer.contains("不硬编码"))
    }

    /* ---------------- 附近的人定位状态机 ---------------- */

    @Test
    fun nearby_errorText_matchesTargetExactCopy() {
        assertEquals(
            "无法获取你的位置信息。请尝试返回后重新进入本功能。",
            NEARBY_LOCATION_ERROR_TEXT,
        )
        assertEquals(NEARBY_LOCATION_ERROR_TEXT, nearbyErrorText(NearbyLocationState.DENIED))
        assertEquals(NEARBY_LOCATION_ERROR_TEXT, nearbyErrorText(NearbyLocationState.DENIED_PERMANENTLY))
        assertEquals(NEARBY_LOCATION_ERROR_TEXT, nearbyErrorText(NearbyLocationState.LOCATION_DISABLED))
        assertNull(nearbyErrorText(NearbyLocationState.GRANTED))
        assertNull(nearbyErrorText(NearbyLocationState.REQUESTING))
    }

    @Test
    fun nearby_stateMachine() {
        assertTrue(resolveNearbyState(NearbyLocationState.REQUESTING) is DiscoverUiState.Loading)
        assertTrue(resolveNearbyState(NearbyLocationState.NOT_REQUESTED) is DiscoverUiState.Loading)
        // 已授权但无 nearby 数据通道 → Unavailable，绝不伪造用户
        val granted = resolveNearbyState(NearbyLocationState.GRANTED, hasNearbyApi = false)
        assertTrue(granted is DiscoverUiState.Unavailable)
        assertTrue(resolveNearbyState(NearbyLocationState.GRANTED, hasNearbyApi = true) is DiscoverUiState.Empty)
        val denied = resolveNearbyState(NearbyLocationState.DENIED)
        assertTrue(denied is DiscoverUiState.Failed)
        assertEquals(NEARBY_LOCATION_ERROR_TEXT, (denied as DiscoverUiState.Failed).message)
    }

    /* ---------------- 扫一扫相机状态机 ---------------- */

    @Test
    fun scan_previewAndAi() {
        assertFalse(canStartCameraPreview(false, true))
        assertFalse(canStartCameraPreview(true, false))
        assertTrue(canStartCameraPreview(true, true))
        // AI 识别无接口，恒不可用
        assertFalse(isScanAiAvailable())
    }

    /* ---------------- 结构常量 ---------------- */

    @Test
    fun structuralConstants_matchTarget() {
        assertEquals(listOf("推荐", "购物", "助眠", "看剧", "颜值", "资讯", "同城"), LIVE_CATEGORIES)
        assertEquals(listOf("朋友", "圈子", "找游戏"), GAME_TABS)
        assertEquals(listOf("政务民生", "交通出行"), MINI_CATEGORY_SHELLS)
        assertEquals(listOf("推荐歌曲", "推荐音乐人", "推荐专辑"), LISTEN_SECTION_TITLES)
        assertEquals("暂无歌曲", LISTEN_MINI_PLAYER_EMPTY)
        assertEquals("搜索小程序", MINI_SEARCH_HINT)
        assertEquals("最近使用", MINI_RECENT_TITLE)
        assertEquals("我的常用", MINI_COMMON_TITLE)
        assertEquals("我的小程序", MINI_MY_MINI)
        assertEquals("发现小程序", MINI_DISCOVER_BAND)
        assertEquals("前往问一问", SEARCH_HUB_GO_ASK)
    }

    @Test
    fun discoverEntryKeys_coverAllTenPages() {
        // 10 个二级页键与枚举一一对应，防止漏页
        assertEquals(10, DiscoverEntryKey.entries.size)
        DiscoverEntryKey.entries.forEach { assertNotNull(DiscoverPageKey.valueOf(it.name)) }
    }
}
