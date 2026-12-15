package com.wxlike.mobile.ui.v2.pages.search

/**
 * 搜索页纯逻辑层（无 Android / Compose / FFI 依赖，便于 JUnit4 单测）。
 *
 * 包含：
 *  - [RecentSearchHistory]：最近搜索的写入去重、置顶、容量上限、展开截断、清空；
 *  - [SearchResultFilter]：对会话/联系人本地列表按关键字过滤（聊天记录由服务端 searchMessages 检索）；
 *  - [RecentSearchCodec]：SharedPreferences 字符串持久化的保序编解码（分隔符而非 getStringSet，保证顺序）。
 */
object RecentSearchHistory {

    const val MAX_RECENT = 20
    const val COLLAPSED_COUNT = 6

    /** 写入一条搜索词：trim、忽略空串、大小写不敏感去重、最新置顶、超过上限截断。 */
    fun add(current: List<String>, query: String): List<String> {
        val q = query.trim()
        if (q.isEmpty()) return current
        val key = q.lowercase()
        val rest = current.filterNot { it.trim().lowercase() == key }
        return (listOf(q) + rest).take(MAX_RECENT)
    }

    /** 清空最近搜索。 */
    fun clear(): List<String> = emptyList()

    /** 展开/收起时展示的条数：收起只显示前 [COLLAPSED_COUNT] 条，展开显示全部。 */
    fun visible(all: List<String>, expanded: Boolean, collapsedCount: Int = COLLAPSED_COUNT): List<String> =
        if (expanded) all else all.take(collapsedCount)
}

/** 通用可搜索条目（UiModel，不依赖 FFI 类型）。 */
data class SearchableItem(
    val id: String,
    val title: String,
    val subtitle: String = "",
)

object SearchResultFilter {

    /** 对本地会话/联系人列表做大小写不敏感的标题/副标题包含匹配；空关键字返回空列表。 */
    fun filterItems(items: List<SearchableItem>, query: String): List<SearchableItem> {
        val q = query.trim().lowercase()
        if (q.isEmpty()) return emptyList()
        return items.filter { item ->
            item.title.lowercase().contains(q) || item.subtitle.lowercase().contains(q)
        }
    }
}

object RecentSearchCodec {

    // 使用不可见控制字符分隔，避免与用户输入的换行/逗号冲突；列表顺序即存储顺序。
    private const val SEPARATOR = '\u0001'

    fun encode(list: List<String>): String =
        list.joinToString(separator = SEPARATOR.toString()) { it.trim() }

    fun decode(raw: String?): List<String> =
        raw?.split(SEPARATOR)
            ?.map { it.trim() }
            ?.filter { it.isNotEmpty() }
            ?: emptyList()
}
