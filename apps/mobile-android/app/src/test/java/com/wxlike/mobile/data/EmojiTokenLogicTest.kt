package com.wxlike.mobile.data

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 「3 个表情 = 1 条绿气泡」纯逻辑链路测试。
 *
 * 覆盖验收红线：草稿 tokens → 单个 SendBody.text（连续 token）→
 * [EmojiTokenLogic.parseSegments] 解析出 3 个 emoji 段；且发送编排只调用一次 sender。
 * 不依赖 Android/Compose，可用 kotlinc + JUnit4 直接跑（见报告命令）。
 */
class EmojiTokenLogicTest {

    @Test
    fun composePayload_threeEmojiTokens_areContinuousPrefixWithoutSeparator() {
        val payload = EmojiTokenLogic.composePayload(
            listOf("[emoji:001]", "[emoji:002]", "[emoji:003]"),
            "",
        )
        assertEquals("[emoji:001][emoji:002][emoji:003]", payload)
        // 表情连续在前，不插空格/逗号/换行，保证服务端按一条 text 落库。
        assertTrue(payload.startsWith("[emoji:001][emoji:002][emoji:003]"))
    }

    @Test
    fun composePayload_emojiThenText_mergesIntoSingleText() {
        val payload = EmojiTokenLogic.composePayload(
            listOf("[emoji:001]", "[emoji:003]"),
            "  你好  ",
        )
        assertEquals("[emoji:001][emoji:003]你好", payload)
    }

    @Test
    fun parseSegments_threeEmojiPayload_yieldsThreeEmojiSegments() {
        val payload = "[emoji:001][emoji:002][emoji:003]"
        val segments = EmojiTokenLogic.parseSegments(payload, knownIndices = setOf(1, 2, 3))

        val emojiSegments = segments.filter { it.emojiIndex != null }
        assertEquals(3, emojiSegments.size)
        assertEquals(listOf(1, 2, 3), emojiSegments.mapNotNull { it.emojiIndex })
        // 三个表情之间没有残留文本段（连续 token）。
        assertTrue(segments.none { it.text != null })
    }

    @Test
    fun parseSegments_mixedTextAndEmoji_keepsTextSegments() {
        val segments = EmojiTokenLogic.parseSegments(
            "你好[emoji:001]呀[emoji:086]",
            knownIndices = setOf(1, 86),
        )
        assertEquals(
            listOf("你好", 1, "呀", 86),
            segments.map { it.text ?: it.emojiIndex },
        )
    }

    @Test
    fun parseSegments_unknownToken_isPreservedAsLiteralText() {
        // 未知编号（跨端未识别）按普通文本保留，不吞内容。
        val segments = EmojiTokenLogic.parseSegments("[emoji:999]", knownIndices = setOf(1))
        assertEquals(1, segments.size)
        assertEquals("[emoji:999]", segments.single().text)
    }

    @Test
    fun sanitize_replacesAllTokensWithReadablePlaceholder() {
        assertEquals("[表情]你好[表情]", EmojiTokenLogic.sanitize("[emoji:001]你好[emoji:086]"))
        // 未知编号也替换：纯文本面不允许原始 token 泄漏。
        assertEquals("[表情]", EmojiTokenLogic.sanitize("[emoji:999]"))
        assertEquals("普通文本无 token", EmojiTokenLogic.sanitize("普通文本无 token"))
    }

    @Test
    fun sendOnce_threeEmoji_invokesSenderExactlyOnceWithSinglePayload() {
        val sent = mutableListOf<String>()
        val called = EmojiTokenLogic.sendOnce(
            emojiTokens = listOf("[emoji:001]", "[emoji:002]", "[emoji:003]"),
            text = "",
            sending = false,
            sender = { sent.add(it) },
        )

        assertTrue(called)
        assertEquals(1, sent.size) // 只产生 1 次发送调用 = 1 个气泡
        assertEquals("[emoji:001][emoji:002][emoji:003]", sent.single())
    }

    @Test
    fun sendOnce_whileSending_doesNotInvokeSender() {
        var calls = 0
        val called = EmojiTokenLogic.sendOnce(
            listOf("[emoji:001]"),
            "",
            sending = true,
            sender = { calls++ },
        )
        assertFalse(called)
        assertEquals(0, calls)
    }

    @Test
    fun sendOnce_emptyPayload_doesNotInvokeSender() {
        var calls = 0
        val called = EmojiTokenLogic.sendOnce(
            listOf("  "),
            "   ",
            sending = false,
            sender = { calls++ },
        )
        assertFalse(called)
        assertEquals(0, calls)
    }
}
