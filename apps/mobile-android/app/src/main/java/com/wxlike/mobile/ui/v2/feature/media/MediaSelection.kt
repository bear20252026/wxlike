package com.wxlike.mobile.ui.v2.feature.media

/**
 * 媒体选择纯逻辑（可 JUnit4 + kotlinc 独立运行）：多选上限、选中圆圈状态、
 * 原图开关、发送可用性。不依赖 android.* / androidx。
 */

enum class MediaKind { IMAGE, VIDEO }

/** 网格中的一个媒体项（uri 为平台 Photo Picker 返回的内容 URI 字符串）。 */
data class MediaPickItem(
    val id: String,
    val uri: String,
    val kind: MediaKind = MediaKind.IMAGE,
    val widthPx: Int = 0,
    val heightPx: Int = 0,
)

/** 选择配置：数量上限与是否允许“原图”。 */
data class MediaPickerConfig(
    val maxSelect: Int = DEFAULT_MAX_SELECT,
    val allowOriginal: Boolean = true,
) {
    init {
        require(maxSelect in 1..MAX_LIMIT) { "maxSelect 必须在 1..$MAX_LIMIT" }
    }

    companion object {
        const val DEFAULT_MAX_SELECT = 9
        const val MAX_LIMIT = 99
    }
}

/** 选择状态：有序选中 id 列表 + 原图开关。 */
data class MediaSelectionState(
    val selectedIds: List<String> = emptyList(),
    val original: Boolean = false,
) {
    val count: Int get() = selectedIds.size
    val canSend: Boolean get() = selectedIds.isNotEmpty()
}

/** 切换结果：[accepted]=是否生效；[reason] 在上限拒绝时给出提示。 */
data class ToggleResult(val state: MediaSelectionState, val accepted: Boolean, val reason: String? = null)

object MediaSelectionLogic {

    /** 点击网格项：已选→取消；未选→加入，超过 [MediaPickerConfig.maxSelect] 拒绝（不替换、不溢出）。 */
    fun toggle(
        state: MediaSelectionState,
        itemId: String,
        config: MediaPickerConfig,
    ): ToggleResult {
        val current = state.selectedIds
        return if (itemId in current) {
            ToggleResult(state.copy(selectedIds = current - itemId), accepted = true)
        } else {
            if (current.size >= config.maxSelect) {
                ToggleResult(
                    state,
                    accepted = false,
                    reason = "最多选择 ${config.maxSelect} 个媒体",
                )
            } else {
                ToggleResult(state.copy(selectedIds = current + itemId), accepted = true)
            }
        }
    }

    /** 原图开关：配置不允许时强制 false（真实行为，不是只改 UI）。 */
    fun setOriginal(state: MediaSelectionState, enabled: Boolean, config: MediaPickerConfig): MediaSelectionState {
        val next = if (config.allowOriginal) enabled else false
        return state.copy(original = next)
    }

    /** 发送载荷：选中的 uri 有序列表 + 原图标记；空选择返回 null（禁止空发送）。 */
    fun buildSendPayload(
        state: MediaSelectionState,
        items: List<MediaPickItem>,
    ): MediaSendPayload? {
        if (!state.canSend) return null
        val byId = items.associateBy { it.id }
        val uris = state.selectedIds.mapNotNull { byId[it]?.uri }
        if (uris.isEmpty()) return null
        return MediaSendPayload(uris = uris, original = state.original)
    }
}

/** 发送给调用方的载荷（拍摄/选择页都不直接发送，由调用方走真实上传链路）。 */
data class MediaSendPayload(val uris: List<String>, val original: Boolean)
