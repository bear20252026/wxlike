package com.wxlike.mobile.ui.v2.feature.media

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** 多选上限 / 选中圆圈 / 原图开关 / 发送载荷 的纯 JVM 单测。 */
class MediaSelectionLogicTest {

    private val config = MediaPickerConfig(maxSelect = 9, allowOriginal = true)
    private val items = (1..12).map { MediaPickItem(id = "m$it", uri = "content://m/$it") }

    @Test
    fun toggle_adds_until_cap_then_rejects() {
        var state = MediaSelectionState()
        repeat(9) { i ->
            val r = MediaSelectionLogic.toggle(state, "m${i + 1}", config)
            assertTrue(r.accepted)
            state = r.state
        }
        assertEquals(9, state.count)

        // 第 10 个被上限拒绝，不溢出、不替换
        val overflow = MediaSelectionLogic.toggle(state, "m10", config)
        assertFalse(overflow.accepted)
        assertEquals(9, overflow.state.count)
        assertTrue(overflow.reason!!.contains("9"))

        // 取消一个后可再选
        val remove = MediaSelectionLogic.toggle(state, "m1", config)
        assertTrue(remove.accepted)
        assertEquals(8, remove.state.count)
        val add = MediaSelectionLogic.toggle(remove.state, "m10", config)
        assertTrue(add.accepted)
        assertEquals(9, add.state.count)
    }

    @Test
    fun toggle_deselects_selected() {
        var state = MediaSelectionState(selectedIds = listOf("m1"))
        val r = MediaSelectionLogic.toggle(state, "m1", config)
        assertTrue(r.accepted)
        assertTrue(r.state.selectedIds.isEmpty())
    }

    @Test
    fun original_switch_respects_config() {
        var state = MediaSelectionState()
        state = MediaSelectionLogic.setOriginal(state, true, config)
        assertTrue(state.original)

        val noOriginal = MediaPickerConfig(maxSelect = 9, allowOriginal = false)
        state = MediaSelectionLogic.setOriginal(state, true, noOriginal)
        assertFalse(state.original)
    }

    @Test
    fun send_payload_requires_selection_and_preserves_order_and_original() {
        assertNull(MediaSelectionLogic.buildSendPayload(MediaSelectionState(), items))

        val state = MediaSelectionState(selectedIds = listOf("m3", "m1"), original = true)
        val payload = MediaSelectionLogic.buildSendPayload(state, items)!!
        assertEquals(listOf("content://m/3", "content://m/1"), payload.uris)
        assertTrue(payload.original)
    }

    @Test(expected = IllegalArgumentException::class)
    fun config_rejects_out_of_range_max() {
        MediaPickerConfig(maxSelect = 0)
    }
}
