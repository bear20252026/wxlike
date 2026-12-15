package com.wxlike.mobile.ui.feature.voice

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * [VoiceRecordStateMachine] 纯 JVM 单测：按住/上滑取消/松开发送/最短 1s/60s 自动停/
 * 中断/权限拒绝/重置全分支。状态机不碰 MediaRecorder，故可在无真机环境真跑。
 */
class VoiceRecordStateMachineTest {

    @Test fun startsOnlyFromIdle() {
        val sm = VoiceRecordStateMachine()
        assertEquals(VoiceRecordPhase.IDLE, sm.phase)
        assertTrue(sm.start())
        assertEquals(VoiceRecordPhase.RECORDING, sm.phase)
        assertFalse(sm.start()) // 录音中重复 start 无效
    }

    @Test fun slideUpArmsCancel_andSlideBackDisarms() {
        val sm = VoiceRecordStateMachine()
        sm.start()
        sm.onSlide(-121f)
        assertEquals(VoiceRecordPhase.CANCEL_ARMED, sm.phase)
        assertTrue(sm.cancelArmed)
        sm.onSlide(-10f)
        assertEquals(VoiceRecordPhase.RECORDING, sm.phase)
        assertFalse(sm.cancelArmed)
    }

    @Test fun releaseWhileCancelArmed_returnsCancel() {
        val sm = VoiceRecordStateMachine()
        sm.start()
        sm.onSlide(-200f)
        assertEquals(VoiceRelease.Cancel, sm.release())
        assertEquals(VoiceRecordPhase.CANCELED, sm.phase)
    }

    @Test fun releaseTooShort_returnsTooShort() {
        val sm = VoiceRecordStateMachine()
        sm.start()
        sm.tick(500L) // 不足 1s
        assertEquals(VoiceRelease.TooShort, sm.release())
        assertEquals(VoiceRecordPhase.TOO_SHORT, sm.phase)
    }

    @Test fun releaseValidDuration_returnsSend() {
        val sm = VoiceRecordStateMachine()
        sm.start()
        sm.tick(3200L)
        assertEquals(VoiceRelease.Send, sm.release())
        assertEquals(VoiceRecordPhase.FINISHING, sm.phase)
    }

    @Test fun tickAt60s_autoFinishes() {
        val sm = VoiceRecordStateMachine()
        sm.start()
        assertFalse(sm.tick(59_999L))
        assertTrue(sm.tick(60_000L))
        assertEquals(VoiceRecordPhase.FINISHING, sm.phase)
    }

    @Test fun interruptDuringRecording_cancelsAndClearsArmed() {
        val sm = VoiceRecordStateMachine()
        sm.start()
        sm.onSlide(-200f)
        sm.interrupt()
        assertEquals(VoiceRecordPhase.CANCELED, sm.phase)
        assertFalse(sm.cancelArmed)
        assertFalse(sm.isActive)
    }

    @Test fun interruptWhenIdle_isNoOp() {
        val sm = VoiceRecordStateMachine()
        sm.interrupt()
        assertEquals(VoiceRecordPhase.IDLE, sm.phase)
    }

    @Test fun permissionDenied_thenReset() {
        val sm = VoiceRecordStateMachine()
        sm.permissionDenied()
        assertEquals(VoiceRecordPhase.FAILED, sm.phase)
        sm.reset()
        assertEquals(VoiceRecordPhase.IDLE, sm.phase)
        assertEquals(0L, sm.durationMs)
    }

    @Test fun releaseInIdle_returnsIgnore() {
        val sm = VoiceRecordStateMachine()
        assertEquals(VoiceRelease.Ignore, sm.release())
    }
}
