package com.wxlike.mobile.ui.feature.voice

import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.wxlike.mobile.data.CoreRepository

/**
 * 录音弹层的页面级控制器（架构 D7）：把“是否展示录音覆盖层 + 只读/无仓库/无会话守卫”
 * 从旧聊天合集收进 voice feature 包，聊天页只保留一行回调与一行挂载（最小接线，R5）。
 *
 * 不持有任何 FFI 类型（D6）；守卫失败经 [onBlocked] 回调交回页面弹 toast，
 * 控制器自身不做假成功、不绕过只读限制。
 */
class VoiceRecorderController {
    var visible by mutableStateOf(false)
        private set

    fun open(
        repository: CoreRepository?,
        convId: String?,
        readOnly: Boolean,
        onBlocked: (String) -> Unit,
    ) {
        if (readOnly || repository == null || convId == null) {
            onBlocked("当前会话为只读，无法发送语音")
            return
        }
        visible = true
    }

    fun close() {
        visible = false
    }
}

/** 挂载录音覆盖层；conv 为空时不渲染（与原聊天页守卫一致）。 */
@Composable
fun VoiceRecorderHost(
    controller: VoiceRecorderController,
    conv: String?,
    repository: CoreRepository?,
    onSent: () -> Unit,
) {
    if (controller.visible && conv != null) {
        VoiceRecordOverlay(
            conv = conv,
            repository = repository,
            onDismiss = controller::close,
            onSent = onSent,
        )
    }
}
