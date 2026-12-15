package com.wxlike.mobile.ui.v2.pages.search

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import com.wxlike.mobile.data.BuiltInEmoji
import com.wxlike.mobile.data.CoreRepository
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/**
 * 搜索页 StateHolder（D4/D7：一个 Screen 一个 ViewModel + 一个 UiState）。
 *
 * 边界（D6）：本类位于 `ui` 层，**不 import uniffi.wxlike_ffi.***；
 * 仅依赖 data 层 [CoreRepository]，FFI 返回类型通过局部推断接收并立即映射为 [SearchUiState] 内的 UiModel。
 *
 * 职责：最近搜索读写/去重/清空（纯逻辑在 [RecentSearchHistory]）、
 * 聊天记录检索（CoreRepository.searchMessages）、会话/联系人本地过滤、失败重试、联系人→单聊解析。
 */
class SearchViewModel(
    private val recentStore: RecentSearchStore,
) : ViewModel() {

    /** 由 Composable 在仓库就绪后注入；核心未连接时为 null，submit 走明确 Failed 而非假成功。 */
    var repository: CoreRepository? = null

    private val _uiState = MutableStateFlow<SearchUiState>(SearchUiState.Idle)
    val uiState: StateFlow<SearchUiState> = _uiState.asStateFlow()

    private val _recent = MutableStateFlow<List<String>>(recentStore.load())
    val recent: StateFlow<List<String>> = _recent.asStateFlow()

    private var lastQuery: String = ""

    fun submit(rawQuery: String) {
        val q = rawQuery.trim()
        if (q.isEmpty()) return
        lastQuery = q

        // 最近搜索：trim / 去重 / 置顶 / 上限 / 持久化（纯逻辑，可 JUnit）。
        val updated = RecentSearchHistory.add(_recent.value, q)
        _recent.value = updated
        recentStore.save(updated)

        val repo = repository
        if (repo == null) {
            _uiState.value = SearchUiState.Failed(
                message = "核心未就绪：请先在 WxLike 登录并打开核心后再搜索。",
                query = q,
            )
            return
        }

        _uiState.value = SearchUiState.Loading
        viewModelScope.launch {
            val outcome = runCatching {
                // 聊天记录由服务端全文检索；会话/联系人拉全量后在本地按关键字过滤（D12：简单读取不加 UseCase）。
                val messages = repo.searchMessages(q, 50L)
                val conversationList = repo.conversations()
                val friends = repo.friends()

                val messageRows = messages.map { m ->
                    SearchMessageRow(
                        msgId = m.msgId,
                        // 全局搜索结果是纯文本行：token 统一降级为 [表情]，不得原样泄漏。
                        title = BuiltInEmoji.sanitizeTokens(m.text).ifBlank { "[${m.kind}]" },
                        subtitle = "会话 ${m.conv} · ${formatSearchTime(m.sentAtMs)}",
                        conv = m.conv,
                    )
                }

                val convItems = conversationList.conversations.map { c ->
                    SearchableItem(
                        id = c.conv,
                        title = c.title.ifBlank { c.conv },
                        subtitle = if (c.members > 2L || c.kind.contains("group", ignoreCase = true)) {
                            "群聊 · ${c.members} 人"
                        } else {
                            "单聊"
                        },
                    )
                }
                val friendItems = friends.map { f ->
                    SearchableItem(
                        id = f.friendId,
                        title = f.remark.ifBlank { f.nickname }.ifBlank { f.friendId },
                        subtitle = f.signature.ifBlank { "联系人" },
                    )
                }

                val convHits = SearchResultFilter.filterItems(convItems, q)
                val friendHits = SearchResultFilter.filterItems(friendItems, q)

                SearchResults(
                    messages = messageRows,
                    conversations = convHits.map { SearchConvRow(it.id, it.title, it.subtitle) },
                    friends = friendHits.map { SearchFriendRow(it.id, it.title, it.subtitle) },
                )
            }
            outcome
                .onSuccess { _uiState.value = SearchUiState.Ready(it, q) }
                .onFailure { _uiState.value = SearchUiState.Failed(it.message ?: it.toString(), q) }
        }
    }

    fun retry() {
        if (lastQuery.isNotBlank()) submit(lastQuery)
    }

    fun clearRecent() {
        _recent.value = RecentSearchHistory.clear()
        recentStore.clear()
    }

    /**
     * 联系人结果点击：先经 CoreRepository.directConvId 解析单聊 convId（单一 id 种类），
     * 再由页面导航到 WxPage.CHAT；解析失败给明确提示，不伪造会话。
     */
    fun openFriendConversation(friendId: String, onReady: (String) -> Unit, onMissing: () -> Unit) {
        val repo = repository ?: run { onMissing(); return }
        viewModelScope.launch {
            val cid = runCatching { repo.directConvId(friendId) }.getOrNull()
            if (!cid.isNullOrBlank()) onReady(cid) else onMissing()
        }
    }

    class Factory(private val recentStore: RecentSearchStore) : ViewModelProvider.Factory {
        @Suppress("UNCHECKED_CAST")
        override fun <T : ViewModel> create(modelClass: Class<T>): T =
            SearchViewModel(recentStore) as T
    }
}

/** 消息时间戳 → MM-dd HH:mm；<=0 视为无时间，返回空串。 */
internal fun formatSearchTime(epochMs: Long): String =
    if (epochMs <= 0L) {
        ""
    } else {
        java.text.SimpleDateFormat("MM-dd HH:mm", java.util.Locale.getDefault())
            .format(java.util.Date(epochMs))
    }
