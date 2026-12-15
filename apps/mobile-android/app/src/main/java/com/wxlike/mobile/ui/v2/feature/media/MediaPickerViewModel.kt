package com.wxlike.mobile.ui.v2.feature.media

import androidx.lifecycle.ViewModel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/** 顶部“图片和视频”下拉过滤。 */
enum class MediaFilter(val label: String) {
    ALL("图片和视频"),
    IMAGE("仅图片"),
    VIDEO("仅视频"),
}

/** 媒体选择页 UiState（D7：一页一 UiState；加载/空/成功/失败四态）。 */
sealed interface MediaPickerUiState {
    /** 正在调起系统 Photo Picker / 写入网格。 */
    data object Loading : MediaPickerUiState

    /** 网格有数据。 */
    data class Ready(
        val items: List<MediaPickItem>,
        val visible: List<MediaPickItem>,
        val selection: MediaSelectionState,
        val filter: MediaFilter,
    ) : MediaPickerUiState

    /** 网格为空（尚未从系统相册选择）。 */
    data object Empty : MediaPickerUiState

    /** 选择/读取失败（如 Photo Picker 不可用）。 */
    data class Failed(val message: String) : MediaPickerUiState
}

/**
 * 全屏网格多选页 StateHolder。
 *
 * 数据源：复用 `ui/v2/pages/discover/platform` 的 Photo Picker（[com.wxlike.mobile.ui.v2.pages.discover.platform.DiscoverAlbumApi]），
 * 不建第二套相册实现；系统选择结果由页面回调 [addPickedUris] 进入网格。
 * 多选上限/原图开关/发送载荷全部走纯逻辑 [MediaSelectionLogic]（可 JUnit）。
 * 本页**不直接发送**：[send] 只产出 [MediaSendPayload]，由调用方（Phase 2 聊天附件面板）走真实上传。
 */
class MediaPickerViewModel(
    val config: MediaPickerConfig = MediaPickerConfig(),
) : ViewModel() {

    private val _uiState = MutableStateFlow<MediaPickerUiState>(MediaPickerUiState.Empty)
    val uiState: StateFlow<MediaPickerUiState> = _uiState.asStateFlow()

    private val _notice = MutableStateFlow<String?>(null)
    val notice: StateFlow<String?> = _notice.asStateFlow()

    private var items: List<MediaPickItem> = emptyList()
    private var selection = MediaSelectionState()
    private var filter: MediaFilter = MediaFilter.ALL

    fun setLoading() {
        if (items.isEmpty()) _uiState.value = MediaPickerUiState.Loading
    }

    fun setFailed(message: String) {
        _uiState.value = MediaPickerUiState.Failed(message)
    }

    /** 系统 Photo Picker 回调：把选中的 uri 追加进网格（去重，不覆盖已有选择）。 */
    fun addPickedUris(uris: List<String>) {
        if (uris.isEmpty()) {
            emit() // 用户取消：回到既有状态
            return
        }
        val existing = items.map { it.uri }.toSet()
        val added = uris.filter { it.isNotBlank() && it !in existing }.map { uri ->
            MediaPickItem(id = uri, uri = uri, kind = MediaKind.IMAGE)
        }
        items = items + added
        emit()
    }

    fun setFilter(next: MediaFilter) {
        filter = next
        emit()
    }

    fun toggle(itemId: String) {
        val result = MediaSelectionLogic.toggle(selection, itemId, config)
        if (!result.accepted) {
            _notice.value = result.reason ?: "无法选择"
            return
        }
        selection = result.state
        emit()
    }

    fun setOriginal(enabled: Boolean) {
        selection = MediaSelectionLogic.setOriginal(selection, enabled, config)
        emit()
    }

    /** 产出发送载荷；空选择返回 null（页面禁用发送，不伪造发送）。 */
    fun send(): MediaSendPayload? {
        val payload = MediaSelectionLogic.buildSendPayload(selection, items)
        if (payload == null) _notice.value = "请先选择要发送的媒体"
        return payload
    }

    fun consumeNotice() {
        _notice.value = null
    }

    private fun emit() {
        val visible = when (filter) {
            MediaFilter.ALL -> items
            MediaFilter.IMAGE -> items.filter { it.kind == MediaKind.IMAGE }
            MediaFilter.VIDEO -> items.filter { it.kind == MediaKind.VIDEO }
        }
        _uiState.value = if (items.isEmpty()) {
            MediaPickerUiState.Empty
        } else {
            MediaPickerUiState.Ready(items, visible, selection, filter)
        }
    }
}
