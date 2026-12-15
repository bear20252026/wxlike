package com.wxlike.mobile.ui.v2.pages.search

/**
 * 搜索页 UiState（D7：一页一 UiState）。
 *
 * 四态对应：
 *  - [Idle]：尚未发起搜索（展示最近搜索 / 不可用说明 / 页面设置）；
 *  - [Loading]：搜索进行中；
 *  - [Ready]：搜索成功，结果分聊天记录 / 会话 / 联系人三组（均为本地 UiModel，不暴露 FFI 类型）；
 *  - [Failed]：搜索失败，可重试（核心未就绪也走此态并给出明确原因）。
 *
 * 另有“公众号 / 文章搜索”能力缺失的 Unavailable 说明，由页面常驻卡片表达（无该分类、不造假结果）。
 */
data class SearchMessageRow(
    val msgId: String,
    val title: String,
    val subtitle: String,
    val conv: String,
)

data class SearchConvRow(
    val conv: String,
    val title: String,
    val subtitle: String,
)

data class SearchFriendRow(
    val friendId: String,
    val title: String,
    val subtitle: String,
)

data class SearchResults(
    val messages: List<SearchMessageRow> = emptyList(),
    val conversations: List<SearchConvRow> = emptyList(),
    val friends: List<SearchFriendRow> = emptyList(),
)

sealed interface SearchUiState {
    /** 空闲：未提交搜索，展示最近搜索与能力说明。 */
    data object Idle : SearchUiState

    /** 加载中。 */
    data object Loading : SearchUiState

    /** 成功：分组结果。 */
    data class Ready(val results: SearchResults, val query: String) : SearchUiState

    /** 失败：含可重试的原始 query 与明确原因。 */
    data class Failed(val message: String, val query: String) : SearchUiState
}
