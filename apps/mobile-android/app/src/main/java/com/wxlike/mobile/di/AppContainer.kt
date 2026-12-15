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
import kotlinx.coroutines.async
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
 * 会话持久化（0.6.0 Task 5；issue #514 P0-1 起双通道）：[sessionStore] 用 AndroidKeyStore
 * AES-GCM 加密 token 落盘，冷启动经 [sessionCoordinator] 解密后由 [sessionTokenInjector] 同时
 * 注入 WxlikeCore（业务请求主通道）与 gateway（辅助通道）；退出登录清密文、内存副本与两路 token。
 * 两者独立存储（见 [ServerConfig]）。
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
     * 稳定的双通道 token 注入适配器（issue #514 P0-1）：始终读当前 [wxlike] 与 [gateway]。
     * WxlikeCore（Rust WxlikeClient）是 CoreRepository 全部业务请求的真实通道，其为 null 时
     * [DualChannelTokenInjector.isReady] = false，恢复编排据此拒绝报 Restored，杜绝
     * 「界面显示已登录、业务请求却没带 token」的假恢复；gateway 为可选辅助通道，best-effort。
     */
    private val sessionTokenInjector: SessionTokenInjector =
        DualChannelTokenInjector(wxlikeProvider = { wxlike }, gatewayProvider = { gateway })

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
                // provider 构造失败时 gateway 为 null（动作层仍可用，仅辅助通道降级）。
                // 假恢复防线（P0-1）：gateway 打开失败不影响 WxlikeCore 主通道；WxlikeCore 为 null
                // 时 restoreSession 经注入器 isReady=false 落到 Rejected("WxlikeCore 未就绪")。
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
     * 冷启动恢复：解密 Keystore 会话 → 写内存 → 双通道注入（WxlikeCore + CoreGateway）。
     * 任何恢复异常都收敛为 [SessionRestoreState.Rejected]（降级未登录），不阻断核心就绪。
     *
     * 假恢复防线（issue #514 P0-1）：[wxlike] 为 null 时 [sessionTokenInjector] 未就绪，
     * 恢复协调器不会返回 Restored，而是 Rejected("业务核心 WxlikeCore 未就绪…")，UI 停在
     * 登录页并展示原因，绝不出现「显示已登录但所有业务请求 401」。
     */
    private suspend fun restoreSession(gw: CoreGateway?) {
        // 先建刷新协调器，再把它注入恢复协调器：冷启动 access 过期时先单飞刷新再注入新 access。
        val refreshCoordinator = SessionRefreshCoordinator(
            store = sessionStore,
            holder = sessionHolder,
            injector = sessionTokenInjector,
            gateway = HttpSessionRefreshGateway(config.baseUrl),
        )
        sessionRefreshCoordinator = refreshCoordinator
        val coordinator = SessionRestoreCoordinator(
            store = sessionStore,
            holder = sessionHolder,
            injector = sessionTokenInjector,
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
        // issue #514 P1-1（核对结论：原实现未挂容器级 scope）：401 重试由
        // CoreRepository.withSessionRetry 在调用方协程（页面 LaunchedEffect / rememberCoroutineScope）
        // 里触发，coordinator 本身不启动独立 scope。页面退出会取消该作用域，若 /api/auth/refresh
        // 已在服务端消费一次性 refresh_token 却被中断，轮换出的新票丢失、整条刷新链断掉。
        // 这里把单次刷新放进容器级 appScope（SupervisorJob + IO，随进程存活）：调用方取消只中断
        // 对 deferred.await() 的等待，不取消 appScope 里的刷新 Job；single-flight 仍由
        // SessionRefreshCoordinator 的 Mutex + inFlight Deferred 保证。
        val deferred = appScope.async { coordinator.refreshAfterUnauthorized() }
        val outcome = deferred.await()
        return when (outcome) {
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
 * 双通道 token 注入适配器（issue #514 P0-1）。
 *
 * 旧实现只注入 Kotlin [CoreGateway]（`gatewayProvider()?.setToken`），但 CoreRepository 的
 * 全部业务请求实际走 [WxlikeCore]（Rust `WxlikeClient`），导致 gateway 一路注入成功、
 * 业务请求却不带 token 的断链。现在：
 *  - 主通道 [WxlikeCore]：[isReady] 以它为准（未就绪时恢复编排不得报 Restored，杜绝假恢复）；
 *    [injectToken] 同步写 Rust 内存槽，失败直接抛出让恢复收敛为 Rejected。
 *  - 辅助通道 [CoreGateway]：可选事件/网关通道，best-effort 注入，失败不阻断主通道。
 *  - [clearToken] 两路都清，且各自 best-effort（退出路径不能因一路异常而中断）。
 */
private class DualChannelTokenInjector(
    private val wxlikeProvider: () -> WxlikeCore?,
    private val gatewayProvider: () -> CoreGateway?,
) : SessionTokenInjector {
    override fun isReady(): Boolean = wxlikeProvider() != null

    override fun injectToken(token: String) {
        val core = wxlikeProvider()
            ?: throw CoreFailure.Unexpected("WxlikeCore 未就绪，无法注入登录 token")
        // 主通道：Rust WxlikeClient 内存槽，CoreRepository 业务请求实际带 Authorization。
        core.setTokenSync(token)
        // 辅助通道：Kotlin gateway，可选；注入失败不影响主通道恢复。
        runCatching { gatewayProvider()?.setToken(token) }
    }

    override fun clearToken() {
        runCatching { wxlikeProvider()?.clearTokenSync() }
        runCatching { gatewayProvider()?.clearToken() }
    }
}

/** 把任意 Throwable 转成用户可读文案（保留 CoreFailure 的分类）。 */
fun Throwable.toDisplayText(): String = when (this) {
    is CoreFailure -> message ?: toString()
    else -> "${javaClass.simpleName}: ${message ?: toString()}"
}
