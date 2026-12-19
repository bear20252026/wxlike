package com.wxlike.mobile.ui.v2.feature.favorites

import com.wxlike.mobile.data.favorites.FavoriteItem
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * “发送收藏”纯逻辑（可 JUnit4 + kotlinc 独立运行）：
 * tab 分类过滤、关键字过滤、日期格式化、单选选择。
 * 不依赖 android.* / androidx。
 */
object FavoritesLogic {

    /** 按顶部 tab 过滤收藏；[FavoriteTab.RECENT] 返回全部（最近使用由服务端排序）。 */
    fun filterByTab(items: List<FavoriteItem>, tab: FavoriteTab): List<FavoriteItem> = when (tab) {
        FavoriteTab.RECENT -> items
        FavoriteTab.FILE -> items.filter { isFile(it) }
        FavoriteTab.LINK -> items.filter { isLink(it) }
        FavoriteTab.VOICE -> items.filter { isVoice(it) }
        FavoriteTab.MINI -> items.filter { isMini(it) }
    }

    /** 关键字过滤：标题 / 来源 / 发送者 / 类型任一命中（忽略大小写）。 */
    fun filterByQuery(items: List<FavoriteItem>, query: String): List<FavoriteItem> {
        val q = query.trim().lowercase(Locale.ROOT)
        if (q.isEmpty()) return items
        return items.filter {
            it.title.lowercase(Locale.ROOT).contains(q) ||
                it.source.lowercase(Locale.ROOT).contains(q) ||
                it.sender.lowercase(Locale.ROOT).contains(q) ||
                it.kind.lowercase(Locale.ROOT).contains(q)
        }
    }

    /** 先 tab 后关键字（搜索在当前 tab 结果内进行）。 */
    fun apply(items: List<FavoriteItem>, tab: FavoriteTab, query: String): List<FavoriteItem> =
        filterByQuery(filterByTab(items, tab), query)

    /** 单选：再次点击已选项取消；点击新项切换。 */
    fun toggleSelection(selectedId: String?, itemId: String): String? =
        if (selectedId == itemId) null else itemId

    /** 发送按钮可用条件：已选中一条。 */
    fun canSend(selectedId: String?): Boolean = !selectedId.isNullOrBlank()

    /** 日期 → yyyy-MM-dd；<=0 返回空串（无时间不伪造）。 */
    fun formatDate(epochMs: Long): String {
        if (epochMs <= 0L) return ""
        return SimpleDateFormat("yyyy-MM-dd", Locale.CHINA).format(Date(epochMs))
    }

    private fun isFile(it: FavoriteItem): Boolean {
        val k = it.kind.lowercase(Locale.ROOT)
        return k.contains("file") || k.contains("doc") || k.contains("pdf") ||
            k.contains("xls") || k.contains("ppt") || k.contains("archive") ||
            k.contains("zip") || it.title.lowercase(Locale.ROOT).let { t ->
                t.endsWith(".pdf") || t.endsWith(".doc") || t.endsWith(".docx") ||
                    t.endsWith(".xls") || t.endsWith(".xlsx") || t.endsWith(".ppt") ||
                    t.endsWith(".zip") || t.endsWith(".rar")
            }
    }

    private fun isLink(it: FavoriteItem): Boolean {
        val k = it.kind.lowercase(Locale.ROOT)
        return k.contains("link") || k.contains("url") || k.contains("web") ||
            it.title.trim().lowercase(Locale.ROOT).startsWith("http")
    }

    private fun isVoice(it: FavoriteItem): Boolean {
        val k = it.kind.lowercase(Locale.ROOT)
        return k.contains("voice") || k.contains("audio") || k.contains("sound")
    }

    private fun isMini(it: FavoriteItem): Boolean {
        val k = it.kind.lowercase(Locale.ROOT)
        return k.contains("mini") || k.contains("miniapp") || k.contains("app")
    }
}
