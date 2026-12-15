package com.wxlike.mobile.ui.feature.voice

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * [VoiceWaveform] 纯 JVM 单测：真实振幅采样 → 恰好 40 格 0..100。
 * 不依赖 android.*，可用 kotlinc + JUnit4 独立真跑（见报告命令）。
 */
class VoiceWaveformTest {

    @Test fun emptySamples_yields40Zeros() {
        val bars = VoiceWaveform.fromSamples(emptyList())
        assertEquals(40, bars.size)
        assertTrue(bars.all { it == 0 })
    }

    @Test fun alwaysExactly40Bars_forAnyInputLength() {
        listOf(1, 2, 39, 40, 41, 100, 1000).forEach { n ->
            val samples = List(n) { (it % 32767).coerceAtLeast(0) }
            assertEquals("n=$n", 40, VoiceWaveform.fromSamples(samples).size)
        }
    }

    @Test fun allBarsWithin0To100() {
        val samples = List(500) { (it * 7919) % 32768 }
        val bars = VoiceWaveform.fromSamples(samples)
        assertTrue(bars.all { it in 0..100 })
    }

    @Test fun peakSampleMapsToFullBar() {
        // 第一个时间桶内放满量程峰值，其余为 0：第 0 格必须是 100（峰值归一化，非随机）。
        val samples = listOf(32767) + List(399) { 0 }
        val bars = VoiceWaveform.fromSamples(samples)
        assertEquals(100, bars.first())
        assertTrue(bars.drop(1).all { it == 0 })
    }

    @Test fun deterministic_sameInputSameOutput() {
        val samples = List(120) { (it * 104729) % 32768 }
        assertEquals(VoiceWaveform.fromSamples(samples), VoiceWaveform.fromSamples(samples))
    }

    @Test fun scaleClampsOutOfRange() {
        assertEquals(0, VoiceWaveform.scale(-1))
        assertEquals(0, VoiceWaveform.scale(0))
        assertEquals(100, VoiceWaveform.scale(32767))
        assertEquals(100, VoiceWaveform.scale(65535))
    }

    @Test fun isValidChecksLengthAndRange() {
        assertTrue(VoiceWaveform.isValid(List(40) { 0 }))
        assertTrue(VoiceWaveform.isValid(List(40) { 100 }))
        assertEquals(false, VoiceWaveform.isValid(List(39) { 0 }))
        assertEquals(false, VoiceWaveform.isValid(List(40) { 101 }))
        assertEquals(false, VoiceWaveform.isValid(List(40) { -1 }))
    }
}
