package com.wxlike.mobile.di

import android.content.Context
import com.wxlike.mobile.core.AndroidKeyStoreCacheKeyProvider
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.CoreGateway
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.ServerConfig
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

/** 核心打开状态：UI 据此显示加载 / 失败重试 / 就绪，绝不假装核心可用。 */
sealed interface CoreState {
    data object Loading : CoreState
    data object Ready : CoreState
    data class Failed(val error: Throwable) : CoreState
}

/**
 * 轻量手工 DI 容器（不引入 Hilt，保持工程可审）。
 *
 * 双对象分工（contracts/mobile/ffi-binding.md §6）：
 *  - [wxlike]：WxlikeClient，类型化动作层（登录/会话/消息/媒体/outbox），**必需**；
 *  - [gateway]：CoreHandle，通用 dispatch + EventSink 事件层，**可选**（打开失败不阻断动作层，
 *    连接态回退到 WxlikeClient.liveInfo）。
 * 两者独立存储（见 [ServerConfig]）。
 */
class AppContainer(context: Context) {

    private val appContext = context.applicationContext

    val config: ServerConfig = ServerConfig(appContext)

    private val appScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _coreState = MutableStateFlow<CoreState>(CoreState.Loading)
    val coreState: StateFlow<CoreState> = _coreState.asStateFlow()

    @Volatile
    var wxlike: WxlikeCore? = null
        private set

    @Volatile
    var gateway: CoreGateway? = null
        private set

    @Volatile
    var repository: CoreRepository? = null
        private set

    init {
        openCore()
    }

    fun openCore() {
        appScope.launch {
            _coreState.value = CoreState.Loading
            try {
                // 1) 动作层（必需）。
                val client = WxlikeCore.open(config.baseUrl, config.wxlikeDbPath)
                wxlike = client

                // 2) 事件/通用通道层（可选；失败不阻断动作层）。
                // Q-23：必须经 AndroidKeyStore 包裹的 cache-key 注入 open_with_secrets，
                // 生产路径不落明文 secrets.tsv；provider 构造失败时 gateway 为 null。
                val gw = runCatching {
                    CoreGateway.open(
                        config.baseUrl,
                        config.dataDir,
                        AndroidKeyStoreCacheKeyProvider(appContext),
                    )
                }.getOrNull()
                gateway = gw

                repository = CoreRepository(client, gw, config, appContext)
                _coreState.value = CoreState.Ready
            } catch (t: Throwable) {
                wxlike?.close()
                gateway?.close()
                wxlike = null
                gateway = null
                repository = null
                _coreState.value = CoreState.Failed(t)
            }
        }
    }

    fun close() {
        wxlike?.close()
        gateway?.close()
        wxlike = null
        gateway = null
        repository = null
        appScope.coroutineContext[kotlinx.coroutines.Job]?.cancel()
    }
}

/** 把任意 Throwable 转成用户可读文案（保留 CoreFailure 的分类）。 */
fun Throwable.toDisplayText(): String = when (this) {
    is CoreFailure -> message ?: toString()
    else -> "${javaClass.simpleName}: ${message ?: toString()}"
}
