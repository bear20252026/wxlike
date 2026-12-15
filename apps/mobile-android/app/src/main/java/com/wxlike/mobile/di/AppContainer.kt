package com.wxlike.mobile.di

import android.content.Context
import com.wxlike.mobile.core.AndroidKeyStoreCacheKeyProvider
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.CoreGateway
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.core.session.AndroidKeyStoreSessionCipher
import com.wxlike.mobile.core.session.EncryptedSessionStore
import com.wxlike.mobile.core.session.HttpSessionRefreshGateway
import com.wxlike.mobile.core.session.SessionCredential
import com.wxlike.mobile.core.session.SessionRefreshCoordinator
import com.wxlike.mobile.core.session.SessionRefreshOutcome
import com.wxlike.mobile.core.session.SessionRestoreCoordinator
import com.wxlike.mobile.core.session.SessionRestoreOutcome
import com.wxlike.mobile.core.session.SessionSaveResult
import com.wxlike.mobile.core.session.SessionStore
import com.wxlike.mobile.core.session.SessionRefreshTrigger
import com.wxlike.mobile.core.session.SessionTokenHolder
import com.wxlike.mobile.core.session.SessionTokenInjector
import com.wxlike.mobile.core.session.SharedPreferencesSessionBlobStore
import com.wxlike.mobile.core.session.UnavailableSessionStore
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.ServerConfig
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** 核心打开状态：UI 据此显示加载 / 失败重试 / 就绪，绝不假装核心可用。 */
sealed interface CoreState {
    data object Loading : CoreState
    data object Ready : CoreState
    data class Failed(val error: Throwable) : CoreState
}

/** 冷启动会话恢复状态：UI 据此决定进登录屏还是会话列表，并在拒绝时展示原因。 */
sealed interface SessionRestoreState {
    /** 核心打开中 / 会话解密恢复中：显示启动加载，不闪登录屏。 */
    data object Restoring : SessionRestoreState
    data class Restored(val credential: SessionCredential) : SessionRestoreState
    data object LoggedOut : SessionRestoreState

    /** 密文篡改 / 密钥失效 / Keystore 不可用 / 服务端拒绝 refresh：已显式降级未登录，[reason] 必须展示上报。 */
    data class Rejected(val reason: String) : SessionRestoreState

    /**
     * 冷启动 access 过期但刷新因网络/5xx 瞬时失败：**凭证保留、未清密文、未踢登录**。
     * UI 显示「临时不可用 + 重试」，网络恢复后可再次续期；绝不能当成 LoggedOut/Rejected。
     */
    data class Unavailable(val reason: String) : SessionRestoreState
}

/**
 * 轻量手工 DI 容器（不引入 Hilt，保持工程可审）。
 *
 * 双对象分工（contracts/mobile/ffi-binding.md §6）：
 *  - [wxlike]：WxlikeClient，类型化动作层（登录/会话/消息/媒体/outbox），**必需**；
 *  - [gateway]：CoreHandle，通用 dispatch + EventSink 事件层 + token 注入，**可选**
 *    （打开失败不阻断动作层，连接态回退到 WxlikeClient.liveInfo）。
 *
 * 会话持久化（0.6.0 Task 5）：[sessionStore] 用 AndroidKeyStore AES-GCM 加密 token 落盘，
 * 冷启动经 [sessionCoordinator] 解密并注入 gateway（CoreHandle.set_token）；退出登录清密文、
 * 内存副本与核心 token。两者独立存储（见 [ServerConfig]）。
 */
class AppContainer(context: Context) : SessionRefreshTrigger {

    private val appContext = context.applicationContext

    val config: ServerConfig = ServerConfig(appContext)

    private val appScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _coreState = MutableStateFlow<CoreState>(CoreState.Loading)
    val coreState: StateFlow<CoreState> = _coreState.asStateFlow()

    private val _sessionRestoreState = MutableStateFlow<SessionRestoreState>(SessionRestoreState.Restoring)
    val sessionRestoreState: StateFlow<SessionRestoreState> = _sessionRestoreState.asStateFlow()

    /** 进程内会话副本（与加密密文配对，退出时一起清）。 */
    val sessionHolder: SessionTokenHolder = SessionTokenHolder()

    /** 加密会话存储；Keystore 不可用时降级为 [UnavailableSessionStore]（不崩溃）。 */
    val sessionStore: SessionStore = buildSessionStore()

    @Volatile
    var wxlike: WxlikeCore? = null
        private set

    @Volatile
    var gateway: CoreGateway? = null
        private set

    @Volatile
    var repository: CoreRepository? = null
        private set

    @Volatile
    private var sessionCoordinator: SessionRestoreCoordinator? = null

    @Volatile
    private var sessionRefreshCoordinator: SessionRefreshCoordinator? = null

    /**
     * 稳定的核心 token 注入适配器：始终读当前 [gateway]（重试打开成功后自动生效）。
     * gateway 为 null 时 [GatewayTokenInjector.isReady] = false，恢复编排据此拒绝报 Restored。
     */
    private val gatewayInjector: SessionTokenInjector = GatewayTokenInjector { gateway }

    init {
        openCore()
    }

    fun openCore() {
        appScope.launch {
            _coreState.value = CoreState.Loading
            _sessionRestoreState.value = SessionRestoreState.Restoring
            try {
                val client = WxlikeCore.open(config.baseUrl, config.wxlikeDbPath)
                wxlike = client

                // Q-23：必须经 AndroidKeyStore 包裹的 cache-key 注入 open_with_secrets；
                // provider 构造失败时 gateway 为 null（动作层仍可用）。
                // 缺口 B：open 失败不能被 getOrNull() 静默吞掉后仍报 Restored——这里先做
                // 有限次重试，最终仍为 null 时由 restoreSession 落到 Rejected("gateway 未就绪")。
                val gw = openGatewayWithRetry()
                gateway = gw

                repository = CoreRepository(client, gw, config, appContext)
                // 数据层运行期 401 经此触发器回调到本容器的单飞续期（修复 refreshSessionAfterUnauthorized 零调用方）。
                // 注意：launch 接收者是 CoroutineScope，必须用 this@AppContainer 指向容器本身。
                repository?.sessionRefreshTrigger = this@AppContainer
                restoreSession(gw)
                _coreState.value = CoreState.Ready
            } catch (t: Throwable) {
                wxlike?.close()
                gateway?.close()
                wxlike = null
                gateway = null
                repository = null
                sessionCoordinator = null
                _coreState.value = CoreState.Failed(t)
                _sessionRestoreState.value = SessionRestoreState.LoggedOut
            }
        }
    }

    /**
     * 打开 CoreGateway（Q-23 注入路径），失败做有限次重试，避免一次瞬时失败就让注入通道
     * 永久为 null。重试耗尽返回 null；调用方必须在恢复编排里据此拒绝报 Restored。
     */
    private suspend fun openGatewayWithRetry(): CoreGateway? {
        var lastError: Throwable? = null
        repeat(GATEWAY_OPEN_ATTEMPTS) { attempt ->
            val opened = runCatching {
                CoreGateway.open(
                    config.baseUrl,
                    config.dataDir,
                    AndroidKeyStoreCacheKeyProvider(appContext),
                )
            }.onFailure { lastError = it }.getOrNull()
            if (opened != null) return opened
            if (attempt < GATEWAY_OPEN_ATTEMPTS - 1) delay(GATEWAY_RETRY_DELAY_MS)
        }
        android.util.Log.w(
            "WxlikeAppContainer",
            "CoreGateway.open 重试 $GATEWAY_OPEN_ATTEMPTS 次仍失败，会话注入将降级：${lastError?.javaClass?.simpleName}",
        )
        return null
    }

    /**
     * 冷启动恢复：解密 Keystore 会话 → 写内存 → 注入 CoreHandle.set_token。
     * 任何恢复异常都收敛为 [SessionRestoreState.Rejected]（降级未登录），不阻断核心就绪。
     *
     * 缺口 B 防线：[gateway] 为 null 时 [gatewayInjector] 未就绪，恢复协调器不会返回
     * Restored，而是 Rejected("核心网关未就绪…")，UI 停在登录页并展示原因，绝不出现
     * 「显示已登录但所有请求 401」。
     */
    private suspend fun restoreSession(gw: CoreGateway?) {
        // 先建刷新协调器，再把它注入恢复协调器：冷启动 access 过期时先单飞刷新再注入新 access。
        val refreshCoordinator = SessionRefreshCoordinator(
            store = sessionStore,
            holder = sessionHolder,
            injector = gatewayInjector,
            gateway = HttpSessionRefreshGateway(config.baseUrl),
        )
        sessionRefreshCoordinator = refreshCoordinator
        val coordinator = SessionRestoreCoordinator(
            store = sessionStore,
            holder = sessionHolder,
            injector = gatewayInjector,
            refresh = refreshCoordinator,
        )
        sessionCoordinator = coordinator
        val outcome = runCatching { coordinator.restore() }
            .getOrElse { t -> SessionRestoreOutcome.Rejected(t.message ?: t.javaClass.simpleName) }
        _sessionRestoreState.value = when (outcome) {
            is SessionRestoreOutcome.Restored -> SessionRestoreState.Restored(outcome.credential)
            SessionRestoreOutcome.LoggedOut -> SessionRestoreState.LoggedOut
            is SessionRestoreOutcome.Rejected -> SessionRestoreState.Rejected(outcome.reason)
            is SessionRestoreOutcome.TemporarilyUnavailable ->
                SessionRestoreState.Unavailable(outcome.reason)
        }
    }

    /**
     * 冷启动「临时不可用」（网络/5xx 导致过期 access 未能刷新）后，UI 点重试时重新恢复：
     * 复用同一套协调器与单飞，网络恢复后可再次续期；全程不清密文、不踢登录。
     */
    suspend fun retrySessionRestore() {
        // UI 重试入口在主线程；解密 Keystore / 刷新网络都切到 IO，避免主线程做重活。
        withContext(Dispatchers.IO) { restoreSession(gateway) }
    }

    /**
     * 401/EXPIRED 后由数据层/UI 调用：用本地 refresh_token 静默续期（单飞，并发只刷一次）。
     * 成功：更新恢复状态为 Restored（新 access 已回灌内存/核心/加密存储）；
     * 失败：协调器已清密文/内存/核心 token，这里把状态落到 Rejected 让 UI 如实展示原因。
     */
    override suspend fun refreshSessionAfterUnauthorized(): SessionRefreshOutcome {
        val coordinator = sessionRefreshCoordinator
            ?: return SessionRefreshOutcome.Failed("会话恢复器未就绪，无法静默续期")
        return when (val outcome = coordinator.refreshAfterUnauthorized()) {
            is SessionRefreshOutcome.Refreshed,
            is SessionRefreshOutcome.RefreshedUnpersisted,
            -> {
                // Refreshed / RefreshedUnpersisted 都算续期成功：后者只是没写进加密存储，
                // 本次进程内会话可用，绝不能因此把用户踢回登录页。
                _sessionRestoreState.value = SessionRestoreState.Restored(outcome.credential)
                outcome
            }

            is SessionRefreshOutcome.Unavailable -> {
                // 网络/5xx 瞬时失败：协调器保留了密文与内存凭证，绝不能落到 Rejected 踢登录。
                // 保持当前恢复态（运行期通常已是 Restored），把原因返回给数据层/UI 提示临时不可用。
                outcome
            }

            is SessionRefreshOutcome.Failed -> {
                // 服务端明确拒绝/缺 refresh：协调器已清密文，落到 Rejected 让 UI 回登录页。
                _sessionRestoreState.value = SessionRestoreState.Rejected(outcome.reason)
                outcome
            }
        }
    }

    /**
     * 登录成功后调用：从核心取 access token + 身份字段，加密落盘并注入。
     *
     * @param refreshToken 登录回执里的 refresh_token（若 FFI/登录链路已暴露）；为空时
     *   凭证仍可恢复 access，但 access 过期后无法静默续期，会在首次 401 时如实降级重登。
     *   刷新轮换后的新 refresh 由 [SessionRefreshCoordinator] 整体覆盖落盘，不走本方法。
     * 加密失败返回 [SessionSaveResult.Failed]，调用方必须如实提示（不得假称已持久化）。
     */
    suspend fun persistSessionAfterLogin(
        refreshToken: String? = null,
        expiresAtMs: Long = 0L,
    ): SessionSaveResult {
        val client = wxlike ?: return SessionSaveResult.Failed("核心未就绪，无法保存会话")
        val coordinator = sessionCoordinator
            ?: return SessionSaveResult.Failed("会话恢复器未就绪，无法保存会话")
        val token = client.sessionToken()
            ?: return SessionSaveResult.Failed("登录成功但核心未返回 token，无法加密落盘")
        val info = client.session()
        val credential = SessionCredential.fromLogin(
            accessToken = token,
            refreshToken = refreshToken.orEmpty(),
            userId = info.userId,
            serverUrl = config.baseUrl,
            displayName = "",
            savedAtMs = System.currentTimeMillis(),
            expiresAtMs = expiresAtMs,
        )
        return coordinator.saveAfterLogin(credential)
    }

    /**
     * 退出登录：清 Keystore 密文 + 内存副本 + CoreHandle token，再走类型化核心 logout
     * （清 WxlikeClient 本地凭据/消息/队列）。成功后 UI 回登录屏。
     */
    suspend fun logoutSession() {
        sessionCoordinator?.logout()
        runCatching { repository?.logout() }
        sessionHolder.clear()
        _sessionRestoreState.value = SessionRestoreState.LoggedOut
    }

    fun close() {
        wxlike?.close()
        gateway?.close()
        wxlike = null
        gateway = null
        repository = null
        sessionCoordinator = null
        sessionRefreshCoordinator = null
        appScope.coroutineContext[kotlinx.coroutines.Job]?.cancel()
    }

    private fun buildSessionStore(): SessionStore = try {
        EncryptedSessionStore(
            cipher = AndroidKeyStoreSessionCipher(),
            blobStore = SharedPreferencesSessionBlobStore(appContext),
        )
    } catch (t: Throwable) {
        UnavailableSessionStore(
            "AndroidKeyStore 会话加密存储不可用：${t.message ?: t.javaClass.simpleName}",
        )
    }

    companion object {
        /** CoreGateway.open 重试次数（含首次）与间隔；仅在启动冷路径使用。 */
        private const val GATEWAY_OPEN_ATTEMPTS = 3
        private const val GATEWAY_RETRY_DELAY_MS = 300L
    }
}

/**
 * CoreHandle token 注入适配器：gateway 可选（null 时 inject/clear 为 no-op）。
 * [isReady] 反映 gateway 是否真正可用；为 false 时恢复编排必须拒绝报 Restored（缺口 B）。
 */
private class GatewayTokenInjector(
    private val gatewayProvider: () -> CoreGateway?,
) : SessionTokenInjector {
    override fun isReady(): Boolean = gatewayProvider() != null

    override fun injectToken(token: String) {
        gatewayProvider()?.setToken(token)
    }

    override fun clearToken() {
        gatewayProvider()?.clearToken()
    }
}

/** 把任意 Throwable 转成用户可读文案（保留 CoreFailure 的分类）。 */
fun Throwable.toDisplayText(): String = when (this) {
    is CoreFailure -> message ?: toString()
    else -> "${javaClass.simpleName}: ${message ?: toString()}"
}
