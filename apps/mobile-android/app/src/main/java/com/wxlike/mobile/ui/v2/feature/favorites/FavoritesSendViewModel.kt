package com.wxlike.mobile.ui.v2.feature.favorites

import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import com.wxlike.mobile.data.favorites.FavoriteItem
import com.wxlike.mobile.data.favorites.FavoritesGateway
import com.wxlike.mobile.ui.v2.runCatchingCancellable

/**
 * “发送收藏”页 StateHolder（D4/D7：一页一 VM + 一 UiState）。
 *
 * 数据：[FavoritesGateway] 真实读取服务端收藏（favorite.list / favorite.search）；
 * tab 分类与关键字过滤走纯逻辑 [FavoritesLogic]（可 JUnit）。
 * 四态：[FavoritesUiState.Loading] / [FavoritesUiState.Ready]（含空列表，页面区分无数据/分类无结果）/
 * [FavoritesUiState.Failed]。
 *
 * 发送：Phase 1 独立路由未接聊天附件面板，[FavoritesSendSender] 为 null 时
 * [sendSelected] 只回传明确阻塞原因，**绝不伪造已发送**；Phase 2 由聊天页注入
 * 真实 forwardMessage/msg.send 发送器。
 */
class FavoritesSendViewModel(
    private val gateway: FavoritesGateway?,
    private val sender: FavoritesSendSender? = null,
    private val conversationId: String = "",
) : ViewModel() {

    private val _uiState = MutableStateFlow<FavoritesUiState>(FavoritesUiState.Loading)
    val uiState: StateFlow<FavoritesUiState> = _uiState.asStateFlow()

    /** 发送结果提示（成功/失败），页面收集后 toast；null 表示无新结果。 */
    private val _sendNotice = MutableStateFlow<String?>(null)
    val sendNotice: StateFlow<String?> = _sendNotice.asStateFlow()

    private var cache: List<FavoriteItem> = emptyList()
    private var activeTab: FavoriteTab = FavoriteTab.RECENT
    private var query: String = ""
    private var selectedId: String? = null

    init {
        load()
    }

    /** 首次/重试：拉取收藏列表。 */
    fun load() {
        val gw = gateway ?: run {
            _uiState.value = FavoritesUiState.Failed(
                "收藏服务未连接：核心/登录未就绪，无法读取收藏。", activeTab, query,
            )
            return
        }
        _uiState.value = FavoritesUiState.Loading
        viewModelScope.launch {
            runCatchingCancellable { gw.list(50) }
                .onSuccess { items ->
                    cache = items
                    emitReady()
                }
                .onFailure { e ->
                    _uiState.value = FavoritesUiState.Failed(
                        "收藏加载失败：${e.message ?: "网络或鉴权错误"}", activeTab, query,
                    )
                }
        }
    }

    fun switchTab(tab: FavoriteTab) {
        activeTab = tab
        selectedId = null
        emitReady()
    }

    /** 输入中：在已加载缓存内即时过滤（不打网络）。 */
    fun onQueryChange(q: String) {
        query = q
        emitReady()
    }

    /** 提交搜索：走服务端 favorite.search 刷新缓存。 */
    fun submitSearch() {
        val q = query.trim()
        val gw = gateway ?: return
        if (q.isEmpty()) {
            load()
            return
        }
        _uiState.value = FavoritesUiState.Loading
        viewModelScope.launch {
            runCatchingCancellable { gw.search(q, 50) }
                .onSuccess { items ->
                    cache = items
                    emitReady()
                }
                .onFailure { e ->
                    _uiState.value = FavoritesUiState.Failed(
                        "搜索失败：${e.message ?: "网络或鉴权错误"}", activeTab, query,
                    )
                }
        }
    }

    fun select(itemId: String) {
        selectedId = FavoritesLogic.toggleSelection(selectedId, itemId)
        emitReady()
    }

    fun selectedItem(): FavoriteItem? =
        (_uiState.value as? FavoritesUiState.Ready)?.items?.firstOrNull { it.id == selectedId }

    /** 发送选中收藏；无发送器时明确阻塞，不伪造成功。 */
    fun sendSelected() {
        val item = selectedItem() ?: return
        val sender = sender
        if (sender == null) {
            _sendNotice.value = "发送收藏到会话依赖 msg.send/forwardMessage（Phase 2 接入聊天附件面板）；当前仅可浏览与选择，未发送。"
            return
        }
        viewModelScope.launch {
            val result = runCatchingCancellable { sender.sendToConversation(conversationId, item) }
            _sendNotice.value = result.fold(
                onSuccess = { "已发送收藏：${item.title}" },
                onFailure = { "发送失败：${it.message ?: "未知错误"}" },
            )
        }
    }

    fun consumeSendNotice() {
        _sendNotice.value = null
    }

    private fun emitReady() {
        val filtered = FavoritesLogic.apply(cache, activeTab, query)
        _uiState.value = FavoritesUiState.Ready(
            items = filtered,
            tab = activeTab,
            query = query,
            selectedId = selectedId,
        )
    }
}
