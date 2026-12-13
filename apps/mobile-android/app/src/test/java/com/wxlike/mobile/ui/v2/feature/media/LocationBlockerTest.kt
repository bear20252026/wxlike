package com.wxlike.mobile.ui.v2.feature.media

import org.junit.Assert.assertTrue
import org.junit.Test

/** 位置阻塞说明必须写清缺失的后端/渲染工作，且绝不允许空串（防止假发送）。 */
class LocationBlockerTest {

    @Test
    fun send_location_reason_lists_required_work_and_no_fake_success() {
        val reason = LocationBlocker.sendLocationBlockReason()
        assertTrue(reason.contains("msg.send"))
        assertTrue(reason.contains("location"))
        assertTrue(reason.contains("落库"))
        assertTrue(reason.contains("气泡"))
        assertTrue(reason.contains("不会伪造"))
    }

    @Test
    fun realtime_and_permission_reasons_non_blank() {
        assertTrue(LocationBlocker.realtimeLocationBlockReason().contains("实时位置"))
        assertTrue(LocationBlocker.permissionDeniedReason().contains("定位权限"))
    }
}
