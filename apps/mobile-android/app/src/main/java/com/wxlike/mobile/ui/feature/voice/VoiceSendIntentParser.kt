package com.wxlike.mobile.ui.feature.voice

/**
 * 语音发送意图（录音结果 → 上传/发送层）的纯解析与校验。
 *
 * 不依赖 android.*：UI 层把 Intent extras / FFI 参数 / 测试 Map 统一成
 * `Map<String, Any?>` 后交给这里，单测可直接覆盖"缺字段/越界时长/非法波形"。
 * 校验口径与服务端 `history::validate_voice_send`、FFI `send_voice` 一致：
 * 时长 1..=60000ms，波形恰好 40 格、每格 0..=100。
 */
data class VoiceSendIntent(
    val conv: String,
    val mediaId: String,
    val durationMs: Long,
    val waveform: List<Int>,
)

sealed class VoiceIntentParse {
    data class Ok(val intent: VoiceSendIntent) : VoiceIntentParse()
    data class Invalid(val reason: String) : VoiceIntentParse()
}

object VoiceSendIntentParser {
    const val MIN_DURATION_MS: Long = 1_000L
    const val MAX_DURATION_MS: Long = 60_000L
    const val WAVEFORM_BARS: Int = 40

    fun parse(
        conv: String?,
        mediaId: String?,
        durationMs: Any?,
        waveform: Any?,
    ): VoiceIntentParse {
        val c = conv?.trim().orEmpty()
        if (c.isEmpty()) return VoiceIntentParse.Invalid("CONV_REQUIRED")
        val mid = mediaId?.trim().orEmpty()
        if (mid.isEmpty()) return VoiceIntentParse.Invalid("MEDIA_ID_REQUIRED")

        val duration = when (durationMs) {
            is Number -> durationMs.toLong()
            is String -> durationMs.trim().toLongOrNull()
            else -> null
        }
        if (duration == null) return VoiceIntentParse.Invalid("DURATION_REQUIRED")
        if (duration !in MIN_DURATION_MS..MAX_DURATION_MS) {
            return VoiceIntentParse.Invalid("DURATION_OUT_OF_RANGE:$duration")
        }

        val bars = when (waveform) {
            is List<*> -> waveform.mapNotNull { (it as? Number)?.toInt() }
            is IntArray -> waveform.toList()
            is LongArray -> waveform.map { it.toInt() }
            else -> null
        }
        if (bars == null) return VoiceIntentParse.Invalid("WAVEFORM_REQUIRED")
        if (bars.size != WAVEFORM_BARS) {
            return VoiceIntentParse.Invalid("WAVEFORM_LENGTH:${bars.size}")
        }
        if (bars.any { it !in 0..100 }) {
            return VoiceIntentParse.Invalid("WAVEFORM_VALUE")
        }
        return VoiceIntentParse.Ok(VoiceSendIntent(c, mid, duration, bars))
    }

    /** 从 Map（模拟 Intent extras / FFI params）解析。 */
    fun parseMap(extras: Map<String, Any?>): VoiceIntentParse =
        parse(
            conv = extras["conv"] as? String,
            mediaId = extras["media_id"] as? String,
            durationMs = extras["duration_ms"],
            waveform = extras["waveform"],
        )
}
