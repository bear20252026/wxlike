package com.wxlike.mobile.ui.v2.domain.common

/**
 * 核心 5 链路共用的「仓库加载状态机」（纯 Kotlin，无 Android/FFI 依赖，JVM 单测可直接覆盖）。
 *
 * 统一四态（对应验收口径 Loading/Empty/Error/Content）：
 *  - [RepositoryLoadState.Loading]：首次加载 / 重试中；
 *  - [RepositoryLoadState.Empty]：加载成功但列表为空（诚实空态，不是错误）；
 *  - [RepositoryLoadState.Content]：加载成功且有数据；
 *  - [RepositoryLoadState.Error]：失败，携带**真实错误码**与可重试标记（禁止假 toast 吞错）。
 *
 * 事件由各屏的 LaunchedEffect/StateHolder 在协程里调用真实 Repository 后派发：
 * [RepositoryLoadEvent.LoadStarted] / [RetryRequested] → Loading；
 * [RepositoryLoadEvent.LoadSucceeded] → Empty/Content；
 * [RepositoryLoadEvent.LoadFailed] → Error。
 *
 * 各链路（会话列表/单聊/通讯录/群聊/我）用各自的领域条目类型实例化本状态机，
 * 并在 `app/src/test/.../ui/v2/domain/` 下有对应迁移测试（成功/失败/重试/空）。
 */
sealed interface RepositoryLoadState<out T> {
    data object Loading : RepositoryLoadState<Nothing>
    data object Empty : RepositoryLoadState<Nothing>
    data class Content<T>(val items: List<T>) : RepositoryLoadState<T>
    data class Error(
        val code: String,
        val message: String,
        val retriable: Boolean = true,
    ) : RepositoryLoadState<Nothing>
}

sealed interface RepositoryLoadEvent<out T> {
    data object LoadStarted : RepositoryLoadEvent<Nothing>
    data class LoadSucceeded<T>(val items: List<T>) : RepositoryLoadEvent<T>
    data class LoadFailed(
        val code: String,
        val message: String,
        val retriable: Boolean = true,
    ) : RepositoryLoadEvent<Nothing>
    data object RetryRequested : RepositoryLoadEvent<Nothing>
}

/** 纯 reducer：给定当前状态与事件，返回下一状态；不持有协程、不碰 Repository。 */
object RepositoryLoadMachine {

    fun <T> initial(): RepositoryLoadState<T> = RepositoryLoadState.Loading

    fun <T> reduce(
        state: RepositoryLoadState<T>,
        event: RepositoryLoadEvent<T>,
    ): RepositoryLoadState<T> = when (event) {
        is RepositoryLoadEvent.LoadStarted,
        RepositoryLoadEvent.RetryRequested -> RepositoryLoadState.Loading

        is RepositoryLoadEvent.LoadSucceeded ->
            if (event.items.isEmpty()) {
                RepositoryLoadState.Empty
            } else {
                RepositoryLoadState.Content(event.items)
            }

        is RepositoryLoadEvent.LoadFailed ->
            RepositoryLoadState.Error(
                code = event.code,
                message = event.message,
                retriable = event.retriable,
            )
    }
}
