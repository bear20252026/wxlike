package com.wxlike.mobile.data

import android.content.Context
import android.content.SharedPreferences
import androidx.annotation.DrawableRes
import com.wxlike.mobile.R

/**
 * 本地内置表情包。
 *
 * 资源清单在 `res/values/builtin_emoji.xml`，图片在 `res/drawable-nodpi/emoji_builtin_###.webp`。
 *
 * 消息里的存储形态是短标记 `[emoji:001]`，而不是图片消息：
 * - 多个表情可以拼进同一条 text 消息，服务端仍按普通文本落库/同步；
 * - Android 气泡把标记渲染成内置图片，视觉上就是一串表情；
 * - 不依赖 `sticker.*`、不依赖网络下载，也不需要为每个表情上传一份媒体。
 *
 * 追加表情只需要放 drawable + 在资源清单追加一行；短标记的编号由资源名后缀决定。
 *
 * 纯 JVM 可测的规则（解析/降级/发送拼装/最近合并）在 [EmojiTokenLogic]；
 * 本对象只负责 Android 资源 id 映射与 SharedPreferences 持久化适配。
 */
object BuiltInEmoji {

    private const val PREFS = "wxlike_builtin_emoji"
    private const val KEY_RECENT = "recent_entries"
    private const val RECENT_LIMIT = 24

    /** 一段消息文本：普通文字或一个内置表情资源。 */
    data class Part(val text: String? = null, @DrawableRes val resId: Int = 0)

    /** 按资源清单顺序返回全部内置表情 drawable id。 */
    fun items(context: Context): List<Int> {
        val typed = context.resources.obtainTypedArray(R.array.builtin_emoji_drawables)
        return try {
            buildList(typed.length()) {
                for (i in 0 until typed.length()) {
                    val id = typed.getResourceId(i, 0)
                    if (id != 0) add(id)
                }
            }
        } finally {
            typed.recycle()
        }
    }

    fun label(context: Context, @DrawableRes resId: Int): String {
        val index = indexOf(context, resId)
        return if (index != null) "内置表情 $index" else "内置表情"
    }

    /** 资源名 `emoji_builtin_001` → 1。 */
    fun indexOf(context: Context, @DrawableRes resId: Int): Int? {
        val entry = runCatching { context.resources.getResourceEntryName(resId) }.getOrDefault("")
        return entry.substringAfterLast('_').toIntOrNull()
    }

    /** 生成消息里的短标记；不是内置资源时返回空串，调用方不得发送空标记。 */
    fun token(context: Context, @DrawableRes resId: Int): String {
        val index = indexOf(context, resId) ?: return ""
        return "[emoji:%03d]".format(index)
    }

    /** 把一条消息拆成文字/表情段；未知标记按普通文字保留，避免吞内容。 */
    fun parts(context: Context, text: String): List<Part> {
        if (text.isEmpty()) return emptyList()
        val byIndex = items(context).mapNotNull { id ->
            indexOf(context, id)?.let { it to id }
        }.toMap()
        return EmojiTokenLogic.parseSegments(text, byIndex.keys).map { segment ->
            when {
                segment.text != null -> Part(text = segment.text)
                segment.emojiIndex != null -> Part(resId = byIndex[segment.emojiIndex] ?: 0)
                else -> Part()
            }
        }.filter { it.text != null || it.resId != 0 }
    }

    /** 消息列表、引用条、搜索结果等只显示文字的地方，把标记降级成可读占位。 */
    fun displayText(context: Context, text: String): String = EmojiTokenLogic.sanitize(text)

    /** 不依赖 Context 的纯文本降级（ViewModel/通知等无 Context 面使用）。 */
    fun sanitizeTokens(text: String): String = EmojiTokenLogic.sanitize(text)

    /** 节庆/物件类内置表情（079 起），用于面板分栏；不改动全部表情的顺序。 */
    fun festive(context: Context): List<Int> =
        items(context).filter { (indexOf(context, it) ?: 0) >= 79 }

    /** 最近使用：按最近一次点选倒序，最多 24 个；跨进程重启保留（SharedPreferences）。 */
    fun recent(context: Context): List<Int> {
        val byEntry = items(context).associateBy { entryName(context, it) }
        val saved = EmojiTokenLogic.decodeRecent(prefs(context).getString(KEY_RECENT, ""))
        return saved.mapNotNull { byEntry[it] }.distinct()
    }

    /** 点选即记入最近使用；同一表情去重后移到最前。 */
    fun recordRecent(context: Context, resIds: List<Int>) {
        if (resIds.isEmpty()) return
        val names = resIds.map { entryName(context, it) }.filter { it.isNotBlank() }
        if (names.isEmpty()) return
        recentRepository(context).record(names)
    }

    private fun entryName(context: Context, @DrawableRes resId: Int): String =
        runCatching { context.resources.getResourceEntryName(resId) }.getOrDefault("")

    private fun prefs(context: Context): SharedPreferences =
        context.applicationContext.getSharedPreferences(PREFS, Context.MODE_PRIVATE)

    /** 生产持久化仓库：SharedPreferences 适配器，合并/去重/上限规则在 [EmojiRecentRepository]。 */
    private fun recentRepository(context: Context): EmojiRecentRepository =
        EmojiRecentRepository(SharedPrefsKeyValueStore(prefs(context)), KEY_RECENT, RECENT_LIMIT)

    private class SharedPrefsKeyValueStore(private val prefs: SharedPreferences) : KeyValueStore {
        override fun getString(key: String, default: String): String =
            prefs.getString(key, default) ?: default

        override fun putString(key: String, value: String) {
            prefs.edit().putString(key, value).apply()
        }
    }
}
