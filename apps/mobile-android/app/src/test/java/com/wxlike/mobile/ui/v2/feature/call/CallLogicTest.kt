package com.wxlike.mobile.ui.v2.feature.call

import com.wxlike.mobile.data.call.CallKind
import com.wxlike.mobile.data.call.CallSessionDto
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/** 通话状态机 / 时长格式化 / 大小框互换 / 摄像头翻转 / 画面退化 的纯 JVM 单测。 */
class CallLogicTest {

    @Test
    fun duration_formats_mmss_and_hmmss() {
        assertEquals("00:00", formatCallDuration(0L))
        assertEquals("00:00", formatCallDuration(-5L))
        assertEquals("01:05", formatCallDuration(65_000L))
        assertEquals("10:00", formatCallDuration(600_000L))
        assertEquals("1:01:01", formatCallDuration(3_661_000L))
    }

    @Test
    fun phase_machine_allows_legal_transitions_and_rejects_illegal() {
        // 振铃 → 接听 → 通话中
        assertEquals(CallPhase.ACTIVE, CallPhaseMachine.next(CallPhase.RINGING, CallEvent.ACCEPT))
        // 振铃期不允许锁定（非法状态不出现）
        assertNull(CallPhaseMachine.next(CallPhase.RINGING, CallEvent.LOCK))
        // 通话中 → 锁定加人 → 解锁回通话中
        assertEquals(CallPhase.ACTIVE_LOCKED, CallPhaseMachine.next(CallPhase.ACTIVE, CallEvent.LOCK))
        assertEquals(CallPhase.ACTIVE, CallPhaseMachine.next(CallPhase.ACTIVE_LOCKED, CallEvent.UNLOCK))
        // 锁定态也可挂断
        assertEquals(CallPhase.ENDED, CallPhaseMachine.next(CallPhase.ACTIVE_LOCKED, CallEvent.HANGUP))
        // 通话中挂断
        assertEquals(CallPhase.ENDED, CallPhaseMachine.next(CallPhase.ACTIVE, CallEvent.HANGUP))
        // 振铃期挂断（主叫取消/被叫拒绝）
        assertEquals(CallPhase.ENDED, CallPhaseMachine.next(CallPhase.RINGING, CallEvent.HANGUP))
        assertEquals(CallPhase.ENDED, CallPhaseMachine.next(CallPhase.RINGING, CallEvent.DECLINE))
        // 终态不再转移
        assertNull(CallPhaseMachine.next(CallPhase.ENDED, CallEvent.ACCEPT))
        assertNull(CallPhaseMachine.next(CallPhase.UNAVAILABLE, CallEvent.HANGUP))
    }

    @Test
    fun session_state_maps_to_phase() {
        assertEquals(CallPhase.RINGING, CallPhaseMachine.fromSession(CallSessionDto.STATE_RINGING))
        assertEquals(CallPhase.ACTIVE, CallPhaseMachine.fromSession(CallSessionDto.STATE_ACCEPTED))
        assertEquals(CallPhase.ACTIVE_LOCKED, CallPhaseMachine.fromSession(CallSessionDto.STATE_ACCEPTED, locked = true))
        assertEquals(CallPhase.ENDED, CallPhaseMachine.fromSession(CallSessionDto.STATE_DECLINED))
        assertEquals(CallPhase.ENDED, CallPhaseMachine.fromSession(CallSessionDto.STATE_CANCELED))
    }

    @Test
    fun video_swap_is_content_exchange_not_camera_flip() {
        // 默认小框=自己
        assertTrue(CallVideoLayout.defaultSmallIsSelf())
        // 点击交换内容：smallIsSelf 翻转
        var smallIsSelf = CallVideoLayout.defaultSmallIsSelf()
        smallIsSelf = CallVideoLayout.swapContent(smallIsSelf)
        assertEquals(false, smallIsSelf)
        smallIsSelf = CallVideoLayout.swapContent(smallIsSelf)
        assertEquals(true, smallIsSelf)

        // 翻转摄像头是独立动作：只改 frontFacing，不改变大小框内容归属
        var frontFacing = false
        val beforeSwap = smallIsSelf
        frontFacing = CallVideoLayout.flipCamera(frontFacing)
        assertEquals(true, frontFacing)
        assertEquals(beforeSwap, smallIsSelf)
        frontFacing = CallVideoLayout.flipCamera(frontFacing)
        assertEquals(false, frontFacing)
        assertEquals(beforeSwap, smallIsSelf)
    }

    @Test
    fun area_mode_voice_only_avatar_video_swap_and_degrade() {
        // 语音：任何摄像头状态都只有头像，不出现视频框
        assertEquals(
            CallVideoAreaMode.VOICE_AVATAR_ONLY,
            CallVideoLayout.areaMode(CallKind.AUDIO, cameraOn = true, cameraPermissionGranted = true),
        )
        // 视频且可用：大小框互换
        assertEquals(
            CallVideoAreaMode.VIDEO_SWAP,
            CallVideoLayout.areaMode(CallKind.VIDEO, cameraOn = true, cameraPermissionGranted = true),
        )
        // 视频但摄像头关闭 → 头像占位（不黑屏/不造假视频）
        assertEquals(
            CallVideoAreaMode.AVATAR_PLACEHOLDER,
            CallVideoLayout.areaMode(CallKind.VIDEO, cameraOn = false, cameraPermissionGranted = true),
        )
        // 视频但无权限 → 头像占位
        assertEquals(
            CallVideoAreaMode.AVATAR_PLACEHOLDER,
            CallVideoLayout.areaMode(CallKind.VIDEO, cameraOn = true, cameraPermissionGranted = false),
        )
    }
}
