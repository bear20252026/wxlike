package com.wxlike.mobile.di

import android.content.Context
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.core.session.AndroidKeyStoreSessionCipher
import com.wxlike.mobile.core.session.ColdStartRetrySingleFlight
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
import com.wxlike.mobile.data.call.AndroidHttpCallSignalingGateway
import com.wxlike.mobile.data.call.CallSignalingGateway
import com.wxlike.mobile.data.favorites.AndroidHttpFavoritesGateway
import com.wxlike.mobile.data.favorites.FavoritesGateway
import com.wxlike.mobile.data.session.SessionExecutor
import com.wxlike.mobile.ui.v2.runCatchingCancellable
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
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
 * 单核分工（issue #528 Batch C；contracts/mobile/ffi-binding.md §6）：
 *  - [wxlike]：WxlikeClient 类型化动作层（登录/会话/消息/媒体/outbox/连接态），
 *    是 Android 壳唯一启动的 Rust 内核与唯一 SQLite（wxlike.db）；
 *  - 不再启动 CoreHandle/CoreGateway 第二内核（client.db 与双通道 token 双写已移除）。
 *
 * 会话持久化（issue #514）：[sessionStore] 用 AndroidKeyStore AES-GCM 加密 token 落盘，
 * 冷启动经 [sessionCoordinator] 解密后由 [sessionTokenInjector] 注入 WxlikeCore 进程内内存槽；
 * 退出登录清密文、内存副本与 WxlikeClient token。
 */
class AppContainer(
    context: Context,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
) : SessionRefreshTrigger {

    private val appContext = context.applicationContext

    val config: ServerConfig = ServerConfig(appContext)

    private val appScope = CoroutineScope(SupervisorJob() + ioDispatcher)

    private val _coreState = MutableStateFlow<CoreState>(CoreState.Loading)
    val coreState: StateFlow<CoreState> = _coreState.asStateFlow()

    private val _sessionRestoreState = MutableStateFlow<SessionRestoreState>(SessionRestoreState.Restoring)
    val sessionRestoreState: StateFlow<SessionRestoreState> = _sessionRestoreState.asStateFlow()

    /** 进程内会话副本（与加密密文配对，退出时一起清）。 */
    val sessionHolder: SessionTokenHolder = SessionTokenHolder()

    /** 加密会话存储；Keystore 不可用时降级为 [UnavailableSessionStore]（不崩溃）。 */
    val sessionStore: SessionStore = buildSessionStore()

    /**
     * 通话信令网关（issue #637 Android 残留收口）：data 层 JDK 薄传输，baseUrl / IO 调度器 /
     * 令牌 / 401 续期全部由容器统一装配；UI 经 CompositionLocal 获取，不再在 Composable 内 new。
     * tokenProvider 读进程内会话副本 [sessionHolder]；refreshHandler 复用本容器实现的
     * [SessionRefreshTrigger] 统一 401 管道（[SessionRefreshCoordinator] 单飞续期），不绕过会话鉴权/续期。
     */
    val callSignalingGateway: CallSignalingGateway = AndroidHttpCallSignalingGateway(
        // 每次请求实时读取 config.baseUrl（ServerConfig 为可变 SharedPreferences 支撑的 live getter），
        // 避免构造时快照在用户改服务器地址后失效（issue #653 问题 8）。
        baseUrlProvider = { config.baseUrl },
        ioDispatcher = ioDispatcher,
        tokenProvider = { sessionHolder.token() },
        refreshHandler = { refreshGatewayAccessToken() },
    )

    /** 收藏读取网关：与通话网关共享同一 baseUrl / IO 调度器 / 会话令牌与统一 401 续期钩子。 */
    val favoritesGateway: FavoritesGateway = AndroidHttpFavoritesGateway(
        baseUrlProvider = { config.baseUrl },
        ioDispatcher = ioDispatcher,
        tokenProvider = { sessionHolder.token() },
        refreshHandler = { refreshGatewayAccessToken() },
    )

    @Volatile
    var wxlike: WxlikeCore? = null
        private set

    @Volatile
    var repository: CoreRepository? = null
        private set

    @Volatile
    private var sessionCoordinator: SessionRestoreCoordinator? = null

    @Volatile
    private var sessionRefreshCoordinator: SessionRefreshCoordinator? = null

    /**
     * 冷启动重试容器级单飞闸（审计 P1-3）：慢网连点「重试」时复用同一个在途恢复 Job，
     * 绝不并发两次 restoreSession()/refresh；Job 结束后槽位清空，失败落 Unavailable 后可再次发起。
     */
    private val retrySingleFlight = ColdStartRetrySingleFlight()

    /**
     * 单一 token 注入适配器（issue #514 P0-1；Batch C 单核收敛）：始终读当前 [wxlike]。
     * WxlikeCore（Rust WxlikeClient）是 CoreRepository 全部业务请求的真实通道，其为 null 时
     * [WxlikeTokenInjector.isReady] = false，恢复编排据此拒绝报 Restored，杜绝
     * 「界面显示已登录、业务请求却没带 token」的假恢复。
     */
    private val sessionTokenInjector: SessionTokenInjector =
        WxlikeTokenInjector(wxlikeProvider = { wxlike })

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

                // 假恢复防线（issue #514 P0-1）：WxlikeCore 为 null 时 restoreSession 经注入器
                // isReady=false 落到 Rejected("WxlikeCore 未就绪")，绝不假报 Restored。
                // SessionExecutor 构造时直接注入本容器（SessionRefreshTrigger 端口），
                // 数据层不再持有构造后回填的 @Volatile var，消除仓库↔容器回填环（issue #528 C2）。
                repository = CoreRepository(
                    client,
                    config,
                    appContext,
                    SessionExecutor(this@AppContainer),
                )
                restoreSession()
                _coreState.value = CoreState.Ready
            } catch (t: Throwable) {
                wxlike?.close()
                wxlike = null
                repository = null
                sessionCoordinator = null
                _coreState.value = CoreState.Failed(t)
                _sessionRestoreState.value = SessionRestoreState.LoggedOut
            }
        }
    }

    /**
     * 冷启动恢复：解密 Keystore 会话 → 写内存 → 注入 WxlikeCore（单核）。
     * 任何恢复异常都收敛为 [SessionRestoreState.Rejected]（降级未登录），不阻断核心就绪。
     *
     * 假恢复防线（issue #514 P0-1）：[wxlike] 为 null 时 [sessionTokenInjector] 未就绪，
     * 恢复协调器不会返回 Restored，而是 Rejected("业务核心 WxlikeCore 未就绪…")，UI 停在
     * 登录页并展示原因，绝不出现「显示已登录但所有业务请求 401」。
     */
    private suspend fun restoreSession() {
        // 恢复（含冷启动重试）一开始就置 Restoring：UI 立即切到启动加载态，避免在 Unavailable
        // 重试屏上短暂可点/闪态；WxNav 对 Restoring 渲染 SessionBootSplash，与状态机测试对齐。
        _sessionRestoreState.value = SessionRestoreState.Restoring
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
        // 取消异常必须透传：runCatching 会把 CancellationException 吞成 Rejected，
        // 导致协程取消被误判为登录失败/登出（issue #653 问题 8）。
        val outcome = runCatchingCancellable { coordinator.restore() }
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
     *
     * P1-3 修复：
     *  1. 经 [retrySingleFlight] 容器级单飞——并发连点时第二次直接复用同一个在途 Job，
     *     绝不并发两次 restoreSession()/refresh（旧实现每次新建协调器，单飞互不共享）；
     *     Job 结束后槽位清空，第一次失败落 Unavailable 后再次点击仍能重新发起。
     *  2. 实际恢复跑在容器级 [appScope]（SupervisorJob + IO，随进程存活）：屏级 scope 取消
     *     只中断对 await 的等待，不取消已在服务端消费一次性 refresh 的刷新 Job（P3-4 scope 统一）。
     */
    suspend fun retrySessionRestore() {
        retrySingleFlight.run(appScope) {
            // 解密 Keystore / 刷新网络都切到 IO，避免主线程做重活（appScope 本身已是 IO，此处显式声明）。
            withContext(Dispatchers.IO) { restoreSession() }
        }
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
        // SessionExecutor.withSessionRetry 在调用方协程（页面 LaunchedEffect / rememberCoroutineScope）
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

            is SessionRefreshOutcome.RefreshedInjectionFailed -> {
                // 服务端轮换已成功但新 access 注入核心失败：绝不映射为 Restored（否则 UI 假恢复、
                // 后续请求仍 401），也不按 Failed 落 Rejected 踢登录。与 Unavailable 一致保持当前
                // 恢复态，把结果返回给数据层（SessionRequestRetry 抛临时不可用），由 UI 提示重试。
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
     * 旁路 HTTP 网关（通话/收藏）专用 401 续期钩子：复用容器统一的
     * [refreshSessionAfterUnauthorized]（底层 [SessionRefreshCoordinator] 单飞续期），
     * 续期成功（含落盘失败但内存已更新、或核心注入失败但 holder 已更新）后返回新 access token
     * 供网关重试原请求；瞬时失败/明确拒绝返回 null，由网关按 401 明确失败，绝不伪造成功。
     */
    private suspend fun refreshGatewayAccessToken(): String? =
        when (val outcome = refreshSessionAfterUnauthorized()) {
            is SessionRefreshOutcome.Refreshed,
            is SessionRefreshOutcome.RefreshedUnpersisted,
            is SessionRefreshOutcome.RefreshedInjectionFailed,
            -> sessionHolder.token()?.takeIf { it.isNotBlank() }
            else -> null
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
     * 退出登录：清 Keystore 密文 + 内存副本 + WxlikeClient token，再走类型化核心 logout
     * （清 WxlikeClient 本地凭据/消息/队列）。成功后 UI 回登录屏。
     */
    suspend fun logoutSession() {
        sessionCoordinator?.logout()
        // 取消（页面退出/作用域取消）必须向上传播，不能被 runCatching 吞成普通失败。
        runCatchingCancellable { repository?.logout() }
        sessionHolder.clear()
        _sessionRestoreState.value = SessionRestoreState.LoggedOut
    }

    fun close() {
        wxlike?.close()
        wxlike = null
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
}

/**
 * 单一 token 注入适配器（issue #514 P0-1；Batch C 单核收敛）。
 *
 * Android 壳只启动 [WxlikeCore]（Rust WxlikeClient，单一 wxlike.db 与进程内 token 槽），
 * 不再启动 CoreGateway/CoreHandle 第二内核。
 *  - [isReady] 以 [WxlikeCore] 就绪为准：未就绪时恢复编排不得报 Restored，杜绝假恢复；
 *  - [injectToken] 同步写 Rust 内存槽，失败直接抛出让恢复收敛为 Rejected；
 *  - [clearToken] best-effort 清内存 token（退出路径不能因异常中断）。
 */
private class WxlikeTokenInjector(
    private val wxlikeProvider: () -> WxlikeCore?,
) : SessionTokenInjector {
    override fun isReady(): Boolean = wxlikeProvider() != null

    override fun injectToken(token: String) {
        val core = wxlikeProvider()
            ?: throw CoreFailure.Unexpected("WxlikeCore 未就绪，无法注入登录 token")
        // 主通道：Rust WxlikeClient 内存槽，CoreRepository 业务请求实际带 Authorization。
        core.setTokenSync(token)
    }

    override fun clearToken() {
        runCatching { wxlikeProvider()?.clearTokenSync() }
    }
}

/** 把任意 Throwable 转成用户可读文案（保留 CoreFailure 的分类）。 */
fun Throwable.toDisplayText(): String = when (this) {
    is CoreFailure -> message ?: toString()
    else -> "${javaClass.simpleName}: ${message ?: toString()}"
}
