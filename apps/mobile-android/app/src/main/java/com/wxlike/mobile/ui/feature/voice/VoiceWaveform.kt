package com.wxlike.mobile.ui.feature.voice

import kotlin.math.roundToInt

/**
 * 语音波形：把录音过程中轮询到的真实 `MediaRecorder.maxAmplitude` 采样
 * （0..32767，PCM 16-bit 满量程）降采样成**恰好 40 格、每格 0..100** 的整数。
 *
 * 纯 Kotlin、不依赖 android.*，可在 JVM 单测里真跑。**不使用随机数**：
 * 每一格都来自对应时间桶内的真实振幅峰值（peak），安静段自然为低值，
 * 不会伪造均匀波形。
 */
object VoiceWaveform {
    const val BARS: Int = 40
    const val MAX_BAR: Int = 100

    /** MediaRecorder.maxAmplitude 的满量程参考（16-bit PCM）。 */
    const val FULL_SCALE: Int = 32767

    /**
     * 把任意长度的振幅采样列表重采样为 [BARS] 格。
     *
     * 做法：把输入按时间均分成 [BARS] 个桶，每桶取最大振幅（峰值），
     * 再按满量程线性映射到 0..100。输入为空时返回 40 个 0（录音尚未采到样）。
     * 输出长度恒为 40，与服务端 `waveform` 校验（长度 40、取值 0..100）一致。
     */
    fun fromSamples(samples: List<Int>): List<Int> {
        if (samples.isEmpty()) return List(BARS) { 0 }
        val n = samples.size
        val out = ArrayList<Int>(BARS)
        for (bar in 0 until BARS) {
            val start = (bar.toLong() * n / BARS).toInt()
            val end = ((bar + 1).toLong() * n / BARS).toInt().coerceAtLeast(start + 1)
            var peak = 0
            for (i in start until minOf(end, n)) {
                val a = samples[i]
                if (a > peak) peak = a
            }
            out.add(scale(peak))
        }
        return out
    }

    /** 单个振幅（0..[FULL_SCALE]）映射成 0..100 的波形格；越界输入夹紧。 */
    fun scale(amplitude: Int): Int {
        val clamped = amplitude.coerceIn(0, FULL_SCALE)
        return (clamped.toDouble() / FULL_SCALE * MAX_BAR).roundToInt().coerceIn(0, MAX_BAR)
    }

    /** 校验服务端/FFI 回传的波形：恰好 40 格且每格 0..100。 */
    fun isValid(waveform: List<Int>): Boolean =
        waveform.size == BARS && waveform.all { it in 0..MAX_BAR }
}
