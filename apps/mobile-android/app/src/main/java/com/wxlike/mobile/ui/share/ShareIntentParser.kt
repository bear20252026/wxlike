package com.wxlike.mobile.ui.share

/**
 * 系统分享 intent 的**纯 JVM 解析层**（不依赖任何 `android.*` 类型）。
 *
 * 为什么单独抽出来：`Intent`/`ClipData`/`ContentResolver` 只能在真机/Instrumentation
 * 环境跑，而分享入口的分支判定（文本 / 单图 / 多图 / 空内容 / 非图片 MIME / 未知 action）
 * 全部可以用字符串与列表表达，放在这里即可用 JUnit4 在 `testDebugUnitTest` 下覆盖，
 * 不依赖真机或 Robolectric。
 *
 * 边界（与 AndroidManifest 的 intent-filter 严格一致，不得在 Manifest 注册
 * application 通配类型或全类型通配）：
 *  - ACTION_SEND + text/plain         → [ShareParseResult.TextContent]
 *  - ACTION_SEND + image 通配子类型    → [ShareParseResult.ImageContent]（单图）
 *  - ACTION_SEND_MULTIPLE + image 通配 → [ShareParseResult.ImageContent]（多图，按顺序去重）
 *  - 其它 MIME（PDF/zip 等通用文件）    → [ShareParseResult.UnsupportedKind]（BLOCKED）
 *
 * 注意：本解析器只看 intent 声明的 `type` 与 extras；真正的 `content://` MIME、
 * 大小校验与 cache 复制在 Android 层 [ShareImagePreparer] 完成。
 */
object ShareIntentParser {

    const val ACTION_SEND = "android.intent.action.SEND"
    const val ACTION_SEND_MULTIPLE = "android.intent.action.SEND_MULTIPLE"

    /**
     * 解析一次分享 intent。
     *
     * @param input 由 Activity 从 `Intent` 抽取的纯数据（见 [ShareIntentInput]）。
     */
    fun parse(input: ShareIntentInput): ShareParseResult {
        val action = input.action?.trim()?.takeIf { it.isNotEmpty() }
        val type = input.type?.trim()?.lowercase()?.takeIf { it.isNotEmpty() }

        val isText = type?.startsWith("text/") == true
        val isImage = type?.startsWith("image/") == true

        return when (action) {
            ACTION_SEND -> parseSend(input, type, isText, isImage)
            ACTION_SEND_MULTIPLE -> parseSendMultiple(input, type, isImage)
            else -> ShareParseResult.UnsupportedKind(
                "不支持的分享 action=$action；当前仅注册 ACTION_SEND / ACTION_SEND_MULTIPLE",
            )
        }
    }

    private fun parseSend(
        input: ShareIntentInput,
        type: String?,
        isText: Boolean,
        isImage: Boolean,
    ): ShareParseResult {
        if (isText) {
            // 文本优先 EXTRA_TEXT；部分分享方把文本放进 ClipData.Item.text。
            val text = firstNonBlank(input.extraText, input.clipText)
            return if (text == null) {
                ShareParseResult.Empty
            } else {
                // 仅去掉首尾空白；正文内部换行、URL 原样保留，不做链接卡片伪造。
                ShareParseResult.TextContent(text.trim())
            }
        }

        if (isImage) {
            val uri = firstNonBlank(
                input.streamUri,
                input.clipItems.firstOrNull { !it.uriString.isNullOrBlank() }?.uriString,
            )
            return if (uri == null) {
                ShareParseResult.Empty
            } else {
                ShareParseResult.ImageContent(listOf(uri))
            }
        }

        // 没有声明 type 但带了文本：防御性按文本处理（Manifest 已限定 text/plain，正常不会走到）。
        if (type == null) {
            val text = firstNonBlank(input.extraText, input.clipText)
            return if (text != null) ShareParseResult.TextContent(text.trim()) else ShareParseResult.Empty
        }

        // 非 text/image：通用文件（PDF/zip 等）。当前 msg.send 仅支持 text/image，
        // 注册 application/* 会变成假入口，故这里明确 BLOCKED，而不是伪装成文本/图片。
        return ShareParseResult.UnsupportedKind(
            "暂不支持分享该类型（type=$type）：通用文件消息需要服务端 msg.send 增加 file kind、" +
                "落库/同步、FFI 与气泡渲染（BLOCKED）；当前仅支持 text/plain 与 image/*。",
        )
    }

    private fun parseSendMultiple(
        input: ShareIntentInput,
        type: String?,
        isImage: Boolean,
    ): ShareParseResult {
        if (!isImage) {
            return ShareParseResult.UnsupportedKind(
                "多图分享仅支持 image/*（type=$type）；通用文件/多文件待服务端 file kind（BLOCKED）。",
            )
        }

        // EXTRA_STREAM 在 SEND_MULTIPLE 下是 ArrayList<Uri>，Activity 已把它并入 clipItems；
        // 这里同时兼容 streamUri 单值与 clipItems，按出现顺序去重、丢弃空串。
        val uris = LinkedHashSet<String>()
        input.streamUri?.trim()?.takeIf { it.isNotEmpty() }?.let { uris.add(it) }
        input.clipItems.forEach { item ->
            item.uriString?.trim()?.takeIf { it.isNotEmpty() }?.let { uris.add(it) }
        }

        return if (uris.isEmpty()) {
            ShareParseResult.Empty
        } else {
            ShareParseResult.ImageContent(uris.toList())
        }
    }

    private fun firstNonBlank(vararg values: String?): String? =
        values.firstOrNull { !it.isNullOrBlank() }
}

/**
 * 从 `Intent` 抽取的纯数据输入（Activity 负责 Android 类型转换，解析器不碰 Android）。
 *
 * @param action `Intent.getAction()`
 * @param type `Intent.getType()`（MIME，可能为 null）
 * @param extraText `Intent.EXTRA_TEXT`
 * @param streamUri `Intent.EXTRA_STREAM` 单图时的字符串形式（SEND 单图）
 * @param clipItems `Intent.getClipData()` 中各项的 uri 与 MIME（多图/部分单图走这里）
 * @param clipText ClipData 第一项的文本（部分文本分享不带 EXTRA_TEXT）
 */
data class ShareIntentInput(
    val action: String?,
    val type: String?,
    val extraText: String? = null,
    val streamUri: String? = null,
    val clipItems: List<ShareClipItem> = emptyList(),
    val clipText: String? = null,
)

/** ClipData 单项的纯数据投影。 */
data class ShareClipItem(
    val uriString: String?,
    val mimeType: String?,
)

/** 解析结果：文本 / 图片列表 / 空内容 / 不支持的类型。 */
sealed interface ShareParseResult {
    /** 文本或链接；[text] 原样保留 URL，UI 不伪造链接预览卡片。 */
    data class TextContent(val text: String) : ShareParseResult

    /** 一张或多张图片的 content/file URI 字符串，按分享顺序排列。 */
    data class ImageContent(val uris: List<String>) : ShareParseResult

    /** intent 存在但没有可发送内容（如空 EXTRA_TEXT、无 URI）。 */
    data object Empty : ShareParseResult

    /** 命中当前不支持的 MIME/action（通用文件等），UI 必须明确提示 BLOCKED。 */
    data class UnsupportedKind(val detail: String) : ShareParseResult
}
