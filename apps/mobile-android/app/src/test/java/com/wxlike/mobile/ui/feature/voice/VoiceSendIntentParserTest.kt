package com.wxlike.mobile.ui.feature.voice

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * [VoiceSendIntentParser] 纯 JVM 单测：发送意图字段校验，口径与服务端
 * validate_voice_send / FFI send_voice 对齐（时长 1..60000ms，波形恰好 40 格 0..100）。
 * 注意：Android UI 层最短录音 1s（1000ms），比服务端 HTTP 边界（1ms）更严格。
 */
class VoiceSendIntentParserTest {

    private val validWave = List(40) { it * 2 }

    @Test fun validMap_parsesOk() {
        val r = VoiceSendIntentParser.parseMap(
            mapOf(
                "conv" to "c1",
                "media_id" to "m1",
                "duration_ms" to 3000L,
                "waveform" to validWave,
            ),
        )
        assertTrue(r is VoiceIntentParse.Ok)
        val intent = (r as VoiceIntentParse.Ok).intent
        assertEquals("c1", intent.conv)
        assertEquals("m1", intent.mediaId)
        assertEquals(3000L, intent.durationMs)
        assertEquals(40, intent.waveform.size)
    }

    @Test fun missingOrBlankConv_rejected() {
        assertEquals("CONV_REQUIRED", VoiceSendIntentParser.parse(null, "m", 1000L, validWave).let {
            (it as VoiceIntentParse.Invalid).reason
        })
        assertEquals("CONV_REQUIRED", VoiceSendIntentParser.parse("  ", "m", 1000L, validWave).let {
            (it as VoiceIntentParse.Invalid).reason
        })
    }

    @Test fun missingMediaId_rejected() {
        assertEquals("MEDIA_ID_REQUIRED", VoiceSendIntentParser.parse("c", "", 1000L, validWave).let {
            (it as VoiceIntentParse.Invalid).reason
        })
    }

    @Test fun durationMissingOrNonNumeric_rejected() {
        assertEquals("DURATION_REQUIRED", VoiceSendIntentParser.parse("c", "m", null, validWave).let {
            (it as VoiceIntentParse.Invalid).reason
        })
        assertEquals("DURATION_REQUIRED", VoiceSendIntentParser.parse("c", "m", "abc", validWave).let {
            (it as VoiceIntentParse.Invalid).reason
        })
    }

    @Test fun durationOutOfRange_rejected() {
        val zero = VoiceSendIntentParser.parse("c", "m", 0L, validWave)
        assertTrue(zero is VoiceIntentParse.Invalid && zero.reason.startsWith("DURATION_OUT_OF_RANGE"))
        val tooLong = VoiceSendIntentParser.parse("c", "m", 60_001L, validWave)
        assertTrue(tooLong is VoiceIntentParse.Invalid && tooLong.reason.startsWith("DURATION_OUT_OF_RANGE"))
        // Android UI 最短 1s：999ms 被客户端意图层拒绝；1000ms 与 60000ms 放行。
        assertTrue(VoiceSendIntentParser.parse("c", "m", 999L, validWave) is VoiceIntentParse.Invalid)
        assertTrue(VoiceSendIntentParser.parse("c", "m", 1000L, validWave) is VoiceIntentParse.Ok)
        assertTrue(VoiceSendIntentParser.parse("c", "m", 60_000L, validWave) is VoiceIntentParse.Ok)
    }

    @Test fun stringDurationParsed() {
        val r = VoiceSendIntentParser.parse("c", "m", "4200", validWave)
        assertTrue(r is VoiceIntentParse.Ok)
        assertEquals(4200L, (r as VoiceIntentParse.Ok).intent.durationMs)
    }

    @Test fun waveformMissing_rejected() {
        assertEquals("WAVEFORM_REQUIRED", VoiceSendIntentParser.parse("c", "m", 1000L, null).let {
            (it as VoiceIntentParse.Invalid).reason
        })
    }

    @Test fun waveformWrongLength_rejected() {
        val r = VoiceSendIntentParser.parse("c", "m", 1000L, List(39) { 0 })
        assertTrue(r is VoiceIntentParse.Invalid && r.reason == "WAVEFORM_LENGTH:39")
    }

    @Test fun waveformOutOfRange_rejected() {
        assertTrue(VoiceSendIntentParser.parse("c", "m", 1000L, List(40) { 101 }) is VoiceIntentParse.Invalid)
        assertTrue(VoiceSendIntentParser.parse("c", "m", 1000L, List(40) { -1 }) is VoiceIntentParse.Invalid)
    }

    @Test fun intArrayAndLongArrayAccepted() {
        assertTrue(VoiceSendIntentParser.parse("c", "m", 1000L, IntArray(40) { 50 }) is VoiceIntentParse.Ok)
        assertTrue(VoiceSendIntentParser.parse("c", "m", 1000L, LongArray(40) { 50L }) is VoiceIntentParse.Ok)
    }
}
