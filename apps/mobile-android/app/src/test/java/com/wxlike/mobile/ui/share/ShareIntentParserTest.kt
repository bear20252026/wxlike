package com.wxlike.mobile.ui.share

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * [ShareIntentParser] 的纯 JVM 单元测试（不依赖 Android 框架/真机）。
 *
 * 运行（装有 JDK17 + Android SDK35 的机器）：
 * ```
 * cd apps/mobile-android
 * JAVA_HOME=/home/user/toolchains/jdk17 \
 * ANDROID_HOME=/home/user/toolchains/android-sdk \
 * /home/user/toolchains/gradle-8.11.1/bin/gradle :app:testDebugUnitTest \
 *   --tests "com.wxlike.mobile.ui.share.ShareIntentParserTest"
 * ```
 */
class ShareIntentParserTest {

    private fun send(type: String?, text: String? = null, stream: String? = null,
                     clips: List<ShareClipItem> = emptyList(), clipText: String? = null) =
        ShareIntentInput(
            action = ShareIntentParser.ACTION_SEND,
            type = type,
            extraText = text,
            streamUri = stream,
            clipItems = clips,
            clipText = clipText,
        )

    private fun sendMultiple(type: String?, stream: String? = null,
                             clips: List<ShareClipItem> = emptyList()) =
        ShareIntentInput(
            action = ShareIntentParser.ACTION_SEND_MULTIPLE,
            type = type,
            streamUri = stream,
            clipItems = clips,
        )

    // ---- 文本 / 链接 -------------------------------------------------------

    @Test
    fun send_textPlain_extraText_returnsText() {
        val r = ShareIntentParser.parse(send("text/plain", text = "你好，WxLike"))
        assertTrue(r is ShareParseResult.TextContent)
        assertEquals("你好，WxLike", (r as ShareParseResult.TextContent).text)
    }

    @Test
    fun send_textPlain_urlIsPreservedVerbatim() {
        val url = "看看这个 https://example.com/a?b=1&c=2 ，别丢参数"
        val r = ShareIntentParser.parse(send("text/plain", text = url))
        assertEquals(url, (r as ShareParseResult.TextContent).text)
    }

    @Test
    fun send_textPlain_blankExtraText_fallsBackToClipText() {
        val r = ShareIntentParser.parse(
            send("text/plain", text = "   ", clipText = "来自 ClipData 的文本"),
        )
        assertEquals("来自 ClipData 的文本", (r as ShareParseResult.TextContent).text)
    }

    @Test
    fun send_textPlain_emptyContent_returnsEmpty() {
        val r = ShareIntentParser.parse(send("text/plain", text = "  "))
        assertTrue(r is ShareParseResult.Empty)
    }

    @Test
    fun send_textTypeCaseInsensitive() {
        val r = ShareIntentParser.parse(send("TEXT/PLAIN", text = "x"))
        assertTrue(r is ShareParseResult.TextContent)
    }

    // ---- 单图 --------------------------------------------------------------

    @Test
    fun send_imageWildcard_streamUri_returnsSingleImage() {
        val r = ShareIntentParser.parse(send("image/*", stream = "content://media/1"))
        assertTrue(r is ShareParseResult.ImageContent)
        assertEquals(listOf("content://media/1"), (r as ShareParseResult.ImageContent).uris)
    }

    @Test
    fun send_imageJpeg_onlyClipItem_returnsImage() {
        val r = ShareIntentParser.parse(
            send("image/jpeg", clips = listOf(ShareClipItem("content://media/2", "image/jpeg"))),
        )
        assertEquals(listOf("content://media/2"), (r as ShareParseResult.ImageContent).uris)
    }

    @Test
    fun send_imageWildcard_missingUri_returnsEmpty() {
        val r = ShareIntentParser.parse(send("image/*"))
        assertTrue(r is ShareParseResult.Empty)
    }

    // ---- 多图 --------------------------------------------------------------

    @Test
    fun sendMultiple_imageWildcard_clipItems_preservesOrderAndDedupes() {
        val r = ShareIntentParser.parse(
            sendMultiple(
                "image/*",
                clips = listOf(
                    ShareClipItem("content://media/a", "image/jpeg"),
                    ShareClipItem("content://media/b", "image/png"),
                    ShareClipItem("content://media/a", "image/jpeg"), // 重复去重
                    ShareClipItem(null, "image/jpeg"),                 // 空 URI 丢弃
                ),
            ),
        )
        assertTrue(r is ShareParseResult.ImageContent)
        assertEquals(listOf("content://media/a", "content://media/b"),
            (r as ShareParseResult.ImageContent).uris)
    }

    @Test
    fun sendMultiple_imageWildcard_streamAndClips_merged() {
        val r = ShareIntentParser.parse(
            sendMultiple(
                "image/*",
                stream = "content://media/0",
                clips = listOf(ShareClipItem("content://media/1", "image/jpeg")),
            ),
        )
        assertEquals(listOf("content://media/0", "content://media/1"),
            (r as ShareParseResult.ImageContent).uris)
    }

    @Test
    fun sendMultiple_imageWildcard_empty_returnsEmpty() {
        val r = ShareIntentParser.parse(sendMultiple("image/*"))
        assertTrue(r is ShareParseResult.Empty)
    }

    @Test
    fun sendMultiple_nonImage_unsupported() {
        val r = ShareIntentParser.parse(sendMultiple("application/pdf",
            clips = listOf(ShareClipItem("content://file/1", "application/pdf"))))
        assertTrue(r is ShareParseResult.UnsupportedKind)
        assertTrue((r as ShareParseResult.UnsupportedKind).detail.contains("file kind"))
    }

    // ---- 非图片 / 未知 action（BLOCKED，不造假入口） ------------------------

    @Test
    fun send_applicationPdf_unsupportedBlocked() {
        val r = ShareIntentParser.parse(
            send("application/pdf", stream = "content://file/a.pdf"),
        )
        assertTrue(r is ShareParseResult.UnsupportedKind)
        val detail = (r as ShareParseResult.UnsupportedKind).detail
        assertTrue(detail.contains("file kind") || detail.contains("BLOCKED"))
    }

    @Test
    fun send_wildcardWildcard_unsupported() {
        val r = ShareIntentParser.parse(send("*/*", stream = "content://x"))
        assertTrue(r is ShareParseResult.UnsupportedKind)
    }

    @Test
    fun send_unknownAction_unsupported() {
        val r = ShareIntentParser.parse(
            ShareIntentInput(action = "android.intent.action.VIEW", type = "text/plain",
                extraText = "x"),
        )
        assertTrue(r is ShareParseResult.UnsupportedKind)
    }

    @Test
    fun send_nullTypeWithText_fallsBackToText() {
        val r = ShareIntentParser.parse(send(null, text = "无 type 的文本"))
        assertTrue(r is ShareParseResult.TextContent)
    }

    @Test
    fun send_nullTypeNoContent_returnsEmpty() {
        val r = ShareIntentParser.parse(send(null))
        assertTrue(r is ShareParseResult.Empty)
    }
}
