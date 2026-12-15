package com.wxlike.mobile.data

/**
 * 内置表情 token 体系的**纯 JVM 逻辑层**（不依赖 android.* / androidx）。
 *
 * 生产 Android 适配（drawable 资源 id、SharedPreferences）在 [BuiltInEmoji]；
 * 本文件只放可被 kotlinc + JUnit4 直接编译运行的规则：
 *  - token 解析/降级（[parseSegments] / [sanitize]）；
 *  - 草稿 tokens → 单条 SendBody.text 的拼装与单次发送编排（[composePayload] / [sendOnce]）；
 *  - 最近使用的合并/去重/上限/持久化仓库（[EmojiRecentRepository] + [KeyValueStore]）。
 *
 * token 形态固定为 `[emoji:001]`（三位编号，1..86 对应内置 webp）。
 */
object EmojiTokenLogic {

    /** 与 [BuiltInEmoji] 资源清单一致的 token 正则（三位数字）。 */
    const val TOKEN_PATTERN: String = """\[emoji:(\d{3})]"""
    private val TOKEN_REGEX = Regex(TOKEN_PATTERN)

    /** 最近使用上限：≤24 条。 */
    const val RECENT_LIMIT: Int = 24

    /** 解析后的一段：[text] 非空表示普通文本；[emojiIndex] 非空表示已知内置表情编号。 */
    data class Segment(val text: String? = null, val emojiIndex: Int? = null)

    /**
     * 把一条消息文本拆成文字/表情段。
     *
     * 与 Android 侧 `BuiltInEmoji.parts(context, text)` 同一套规则，只是把
     * “编号 → drawable resId” 的映射以 [knownIndices] 注入，便于纯 JVM 测试：
     *  - 命中 [knownIndices] 的 token → [Segment.emojiIndex]（UI 侧据此渲染图片）；
     *  - 未知编号 token → 原样保留为 [Segment.text]，不吞内容（跨端未识别时仍可见）；
     *  - 普通文字原样成段。
     */
    fun parseSegments(text: String, knownIndices: Set<Int>): List<Segment> {
        if (text.isEmpty()) return emptyList()
        val out = ArrayList<Segment>()
        var cursor = 0
        for (match in TOKEN_REGEX.findAll(text)) {
            if (match.range.first > cursor) {
                out += Segment(text = text.substring(cursor, match.range.first))
            }
            val index = match.groupValues[1].toIntOrNull()
            if (index != null && index in knownIndices) {
                out += Segment(emojiIndex = index)
            } else {
                // 未知 token 按普通文本保留，避免吞掉跨端尚未识别的标记。
                out += Segment(text = match.value)
            }
            cursor = match.range.last + 1
        }
        if (cursor < text.length) {
            out += Segment(text = text.substring(cursor))
        }
        return out
    }

    /**
     * 无 Context 的纯文本降级：把所有 `[emoji:0xx]` 替换成可读占位 `[表情]`。
     *
     * 用于会话列表预览、引用条、搜索结果、通知、分享/转发预览等**只显示文字**的面，
     * 避免原始 token 泄漏给用户。未知编号也一并替换（这些面不渲染图片）。
     */
    fun sanitize(text: String): String = TOKEN_REGEX.replace(text) { "[表情]" }

    /**
     * 草稿表情 token 列表 + 输入框文字 → **同一条** text 消息载荷。
     *
     * 表情 token 连续拼在最前、不插分隔符，随后拼接 trim 后的文字；
     * 多个表情因此落在同一个气泡里，而不是每条表情一条消息。
     */
    fun composePayload(emojiTokens: List<String>, text: String): String {
        val prefix = emojiTokens.filter { it.isNotBlank() }.joinToString("")
        return prefix + text.trim()
    }

    /**
     * 单次发送编排（纯逻辑，便于断言“3 个表情只产生 1 次发送调用”）。
     *
     * @param sending 发送中守卫：true 时不重复发起；
     * @param sender 实际发送回调（生产侧为 `CoreRepository.sendText` / `sendTextReply`）；
     * @return 是否真的发起了一次发送（false = 被守卫或空载荷拦下）。
     */
    fun sendOnce(
        emojiTokens: List<String>,
        text: String,
        sending: Boolean,
        sender: (String) -> Unit,
    ): Boolean {
        if (sending) return false
        val payload = composePayload(emojiTokens, text)
        if (payload.isEmpty()) return false
        sender(payload)
        return true
    }

    /** 最近使用合并：本次新选在前，旧记录在后，去重，截断到 [limit] 条（最近优先）。 */
    fun mergeRecent(
        newEntries: List<String>,
        previous: List<String>,
        limit: Int = RECENT_LIMIT,
    ): List<String> =
        (newEntries + previous).filter { it.isNotBlank() }.distinct().take(limit)

    /** 解析持久化串（逗号分隔）；空串/空白 → 空列表。 */
    fun decodeRecent(raw: String?): List<String> =
        raw.orEmpty().split(',').map { it.trim() }.filter { it.isNotEmpty() }

    /** 编码为持久化串（逗号分隔）。 */
    fun encodeRecent(entries: List<String>): String = entries.joinToString(",")
}

/**
 * 最近使用的键值存储抽象。生产实现是 SharedPreferences 适配器（见 BuiltInEmoji），
 * 纯 JVM 测试用文件实现模拟“跨进程重启后仍在”。
 */
interface KeyValueStore {
    fun getString(key: String, default: String = ""): String
    fun putString(key: String, value: String)
}

/**
 * 最近使用仓库：在 [KeyValueStore] 之上实现“读旧值 → 合并去重 → 写回”，
 * 不依赖 Android，可被 JUnit 直接测试；生产侧由 SharedPreferences 支撑真持久化。
 */
class EmojiRecentRepository(
    private val store: KeyValueStore,
    private val key: String = "recent_entries",
    private val limit: Int = EmojiTokenLogic.RECENT_LIMIT,
) {
    /** 读取当前最近列表（最近优先）。 */
    fun loadEntries(): List<String> =
        EmojiTokenLogic.decodeRecent(store.getString(key, ""))

    /** 记录一次点选（可一次多个，按传入顺序视为最新在前）；返回写回后的完整列表。 */
    fun record(newEntries: List<String>): List<String> {
        if (newEntries.isEmpty()) return loadEntries()
        val merged = EmojiTokenLogic.mergeRecent(newEntries, loadEntries(), limit)
        store.putString(key, EmojiTokenLogic.encodeRecent(merged))
        return merged
    }
}
