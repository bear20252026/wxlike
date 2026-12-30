package com.wxlike.mobile.di

import android.content.Context
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.core.session.AndroidKeyStoreSessionCipher
import com.wxlike.mobile.core.session.ColdStartRetrySingleFlight
import com.wxlike.mobile.core.session.AndroidKeystoreSecretStore
import com.wxlike.mobile.core.session.EncryptedSessionStore
import com.wxlike.mobile.core.session.SessionCredential
import com.wxlike.mobile.core.session.SessionRefreshOutcome
import com.wxlike.mobile.core.session.SessionRestoreCoordinator
import com.wxlike.mobile.core.session.SessionRestoreOutcome
import com.wxlike.mobile.core.session.SessionRestoreResult
import com.wxlike.mobile.core.session.SessionSaveResult
import com.wxlike.mobile.core.session.SessionStore
import com.wxlike.mobile.core.session.SessionRefreshTrigger
import com.wxlike.mobile.core.session.SessionTokenHolder
import com.wxlike.mobile.core.session.SessionTokenInjector
import com.wxlike.mobile.core.session.SharedPreferencesSessionBlobStore
import com.wxlike.mobile.core.session.UnavailableSessionStore
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.ServerConfig
import com.wxlike.mobile.data.call.CallSignalingGateway
import com.wxlike.mobile.data.call.FfiCallSignalingGateway
import com.wxlike.mobile.data.favorites.FavoritesGateway
import com.wxlike.mobile.data.favorites.FfiFavoritesGateway
import com.wxlike.mobile.data.session.SessionExecutor
import com.wxlike.mobile.ui.v2.runCatchingCancellable
import uniffi.wxlike_ffi.SessionRefreshResult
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

    /** FCM/后续推送 provider 交来的设备 token；登录后补注册，成功才移除。 */
    private val pendingPushTokens = java.util.concurrent.ConcurrentHashMap<String, String>()

    /** 加密会话存储；Keystore 不可用时降级为 [UnavailableSessionStore]（不崩溃）。 */
    val sessionStore: SessionStore = buildSessionStore()

    /**
     * 运行期 401 重试执行器（issue #528 Batch C2；issue #685 复用同一管道给旁路网关）。
     * 构造注入本容器实现的 [SessionRefreshTrigger]：首次 Unauthorized → FFI `refresh_session()`
     * 单飞续期 → 成功后重试原请求恰好一次。CoreRepository 与通话/收藏 FFI 适配器共用，
     * 不另造第二套刷新。
     */
    private val sessionExecutor: SessionExecutor = SessionExecutor(this@AppContainer)

    /**
     * 通话信令网关（issue #637 收口；issue #685 下线 Kotlin HTTP 胶水）：
     * FFI 薄适配 [FfiCallSignalingGateway]，传输/鉴权/错误分类走 Rust WxlikeClient，
     * 401 经 [sessionExecutor] → 本容器统一 FFI 刷新 → 重试一次；UI 经 CompositionLocal 获取。
     */
    val callSignalingGateway: CallSignalingGateway = FfiCallSignalingGateway(
        wxlikeProvider = { wxlike },
        sessionExecutor = sessionExecutor,
    )

    /** 收藏读取网关：FFI 薄适配 [FfiFavoritesGateway]，与通话网关共用同一 401 重试管道。 */
    val favoritesGateway: FavoritesGateway = FfiFavoritesGateway(
        wxlikeProvider = { wxlike },
        sessionExecutor = sessionExecutor,
    )

    @Volatile
    var wxlike: WxlikeCore? = null
        private set

    @Volatile
    var repository: CoreRepository? = null
        private set

    @Volatile
    private var sessionCoordinator: SessionRestoreCoordinator? = null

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
                val osSecretStore = runCatching { AndroidKeystoreSecretStore(appContext) }.getOrNull()
                val client = WxlikeCore.open(config.baseUrl, config.wxlikeDbPath, osSecretStore)
                wxlike = client

                // 假恢复防线（issue #514 P0-1）：WxlikeCore 为 null 时 restoreSession 经注入器
                // isReady=false 落到 Rejected("WxlikeCore 未就绪")，绝不假报 Restored。
                // SessionExecutor 构造时直接注入本容器（SessionRefreshTrigger 端口），
                // 数据层不再持有构造后回填的 @Volatile var，消除仓库↔容器回填环（issue #528 C2）。
                // 仓库与通话/收藏 FFI 适配器共用同一个 sessionExecutor（同一 401 刷新管道）。
                repository = CoreRepository(
                    client,
                    config,
                    appContext,
                    sessionExecutor,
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
        // 1) 优先走 Rust `Secrets` seam：状态机从注入的 AndroidKeystoreSecretStore 校验/恢复
        //    完整会话（access/refresh/expires/user_id/server），损坏或服务端不一致时已删除
        //    条目并抛错，绝不静默降级成假登录。
        val fromSecrets = runCatchingCancellable {
            wxlike?.restoreSessionFromSecretsSync() ?: false
        }.getOrElse { t ->
            _sessionRestoreState.value = SessionRestoreState.Rejected(
                t.message ?: t.javaClass.simpleName
            )
            return
        }
        if (fromSecrets) {
            val client = wxlike
            val info = client?.session()
            val token = client?.sessionToken().orEmpty()
            val credential = SessionCredential(
                token = token,
                userId = info?.userId.orEmpty(),
                serverUrl = config.baseUrl,
                savedAtMs = System.currentTimeMillis(),
                refreshToken = client?.sessionRefreshToken().orEmpty(),
                expiresAtMs = client?.sessionExpiresAt() ?: 0L,
            )
            if (credential.isValid()) {
                sessionHolder.set(credential)
                _sessionRestoreState.value = SessionRestoreState.Restored(credential)
                registerPendingPushTokensIfSignedIn()
                return
            }
            // Rust 已报告恢复成功却没有完整凭证：按拒绝恢复处理，不进入会话列表。
            wxlike?.clearTokenSync()
            _sessionRestoreState.value = SessionRestoreState.Rejected(
                "系统密钥恢复的会话缺少必要凭证"
            )
            return
        }
        // 2) 兼容旧壳：只有新 OS 密钥存储没有条目时才读旧 `EncryptedSessionStore`，恢复成功后
        //    立即经 `persistSessionNow()` 迁入 Rust `Secrets` seam 并清掉旧密文。
        // 恢复协调器只依赖刷新端口：冷启动 access 过期时回调本容器的统一 FFI 刷新
        // （refreshSessionAfterUnauthorized → WxlikeCore.refreshSession → /api/sessions/refresh），
        // 不再依赖已删除的 Kotlin SessionRefreshCoordinator/HTTP 网关（issue #685）。
        val coordinator = SessionRestoreCoordinator(
            store = sessionStore,
            holder = sessionHolder,
            injector = sessionTokenInjector,
            refresh = { refreshSessionAfterUnauthorized() },
        )
        sessionCoordinator = coordinator
        // 取消异常必须透传：runCatching 会把 CancellationException 吞成 Rejected，
        // 导致协程取消被误判为登录失败/登出（issue #653 问题 8）。
        val outcome = runCatchingCancellable { coordinator.restore() }
            .getOrElse { t -> SessionRestoreOutcome.Rejected(t.message ?: t.javaClass.simpleName) }
        _sessionRestoreState.value = when (outcome) {
            is SessionRestoreOutcome.Restored -> {
                val migrated = runCatchingCancellable {
                    wxlike?.persistSessionNow() ?: false
                }.getOrDefault(false)
                if (migrated) {
                    runCatching { sessionStore.clear() }
                }
                SessionRestoreState.Restored(outcome.credential)
            }
            SessionRestoreOutcome.LoggedOut -> SessionRestoreState.LoggedOut
            is SessionRestoreOutcome.Rejected -> SessionRestoreState.Rejected(outcome.reason)
            is SessionRestoreOutcome.TemporarilyUnavailable ->
                SessionRestoreState.Unavailable(outcome.reason)
        }
        registerPendingPushTokensIfSignedIn()
    }

    /**
     * 推送 provider（FCM/APNs）拿到新 token 时调用：先记住，登录态恢复/登录成功后
     * 经 Rust `registerPushToken` 写 `POST /api/devices`；网络失败保留待下次触发。
     */
    fun submitPushToken(platform: String, token: String) {
        val trimmed = token.trim()
        if (trimmed.isEmpty()) return
        pendingPushTokens[platform] = trimmed
        appScope.launch { registerPendingPushTokensIfSignedIn() }
    }

    private suspend fun registerPendingPushTokensIfSignedIn() {
        if (_sessionRestoreState.value !is SessionRestoreState.Restored) return
        val repo = repository ?: return
        if (pendingPushTokens.isEmpty()) return
        for ((platform, token) in pendingPushTokens.toMap()) {
            val ok = runCatchingCancellable { repo.registerPushToken(platform, token) }.isSuccess
            if (ok) pendingPushTokens.remove(platform, token)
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
     * 401/EXPIRED 后由数据层/UI 调用：经 FFI `refresh_session()` 静默续期（单飞/轮换状态机在
     * Rust `client-core::refresh_kernel`，并发只刷一次）。
     * 成功：新 access/refresh/expires 已在 FFI 内存，这里读回并整体覆盖加密存储；
     * 服务端明确拒绝：清密文/内存并把状态落到 Rejected；瞬时失败：保留凭证返回 Unavailable。
     *
     * 容器级 appScope.async 保留（issue #514 P1-1）：页面退出/作用域取消只中断对 await 的等待，
     * 不取消已在服务端消费一次性 refresh_token 的刷新 Job，避免轮换票丢失、整条刷新链断掉。
     */
    override suspend fun refreshSessionAfterUnauthorized(): SessionRefreshOutcome {
        val deferred = appScope.async { doRefreshSession() }
        return deferred.await()
    }

    private suspend fun doRefreshSession(): SessionRefreshOutcome {
        val client = wxlike
            ?: return SessionRefreshOutcome.Failed("会话核心未就绪，无法静默续期")
        // 冷启动过期路径：FFI 内存可能只有 access（setTokenSync 注入），先把 holder/加密存储里的
        // 完整旧凭证注入 FFI，保证 refresh_session() 持有 refresh_token（issue #685）。
        ensureFfiRestoredCredentials(client)
        val result = try {
            client.refreshSession()
        } catch (t: Throwable) {
            if (t is kotlinx.coroutines.CancellationException) throw t
            // 异常也要收敛为失败/降级，绝不能伪成功；瞬时异常按可重试处理，保留密文/内存凭证。
            return SessionRefreshOutcome.Unavailable(
                "静默续期异常：${t.message ?: t.javaClass.simpleName}",
            )
        }
        return when {
            result.refreshed -> handleRefreshed(client, result)
            result.logoutRequired -> handleLogoutRequired(result)
            result.retryable ->
                SessionRefreshOutcome.Unavailable(result.error.ifBlank { "刷新暂时不可用，凭证已保留" })
            else -> SessionRefreshOutcome.Failed(result.error.ifBlank { "刷新失败" })
        }
    }

    /**
     * 冷启动恢复完整凭证到 FFI：若 FFI 内存尚无 refresh_token，则从 holder（优先）或加密存储
     * 取旧凭证，经 set_session_credentials 一次写齐 access/refresh/expires。
     * 已持有 refresh（登录后/上次刷新后）时不重复注入，避免无谓 epoch+1 中止在途刷新。
     */
    private suspend fun ensureFfiRestoredCredentials(client: WxlikeCore) {
        val ffiRefresh = runCatching { client.sessionRefreshToken() }.getOrNull()
        if (!ffiRefresh.isNullOrBlank()) return
        val stored = sessionHolder.get()
            ?: (sessionStore.load() as? SessionRestoreResult.Restored)?.credential
        val refresh = stored?.refreshToken?.takeIf { it.isNotBlank() } ?: return
        val expires = stored.expiresAtMs.takeIf { it > 0L }
        client.setSessionCredentialsSync(stored.token, refresh, expires)
    }

    /**
     * FFI 刷新成功：读回新三槽 → 构造新凭证 → 整体覆盖加密存储（失败重试一次）；
     * 两次落盘均失败则清旧密文（旧 refresh 已被消费，留着会撞重放吊销）、更新 holder，
     * 返回 RefreshedUnpersisted（本次进程内会话可用，绝不踢回登录页）。
     */
    private suspend fun handleRefreshed(
        client: WxlikeCore,
        result: SessionRefreshResult,
    ): SessionRefreshOutcome {
        val access = runCatching { client.sessionToken() }.getOrNull()?.takeIf { it.isNotBlank() }
        val refresh = runCatching { client.sessionRefreshToken() }.getOrNull()?.takeIf { it.isNotBlank() }
        val expires = runCatching { client.sessionExpiresAt() }.getOrNull() ?: 0L
        if (access == null || refresh == null) {
            // FFI 报告 refreshed 但读不到新令牌：不伪成功，按瞬时不可用处理（服务端可能已轮换）。
            return SessionRefreshOutcome.Unavailable(
                result.error.ifBlank { "刷新成功但读取新凭证失败" },
            )
        }
        val base = sessionHolder.get()
            ?: (sessionStore.load() as? SessionRestoreResult.Restored)?.credential
        val updated = (base ?: SessionCredential(
            token = access,
            userId = "",
            serverUrl = config.baseUrl,
        )).withRefreshedTokens(
            newAccessToken = access,
            newRefreshToken = refresh,
            nowMs = System.currentTimeMillis(),
            newExpiresAtMs = expires,
        )
        if (sessionStore.save(updated) is SessionSaveResult.Saved) {
            sessionHolder.set(updated)
            _sessionRestoreState.value = SessionRestoreState.Restored(updated)
            return SessionRefreshOutcome.Refreshed(updated)
        }
        // 首次落盘失败：按旧语义重试一次（Keystore/Blob 偶发 IO）。
        if (sessionStore.save(updated) is SessionSaveResult.Saved) {
            sessionHolder.set(updated)
            _sessionRestoreState.value = SessionRestoreState.Restored(updated)
            return SessionRefreshOutcome.Refreshed(updated)
        }
        // 两次落盘失败：清旧密文（best-effort），holder 更新为新凭证，本次进程可用。
        runCatching { sessionStore.clear() }
        sessionHolder.set(updated)
        _sessionRestoreState.value = SessionRestoreState.Restored(updated)
        return SessionRefreshOutcome.RefreshedUnpersisted(
            updated,
            "新登录态加密落盘失败，已清除旧密文：本次使用不受影响，重启后需要重新登录",
        )
    }

    /**
     * 服务端明确拒绝（refresh 重放吊销/过期/缺 refresh）：FFI 已在 logout_required 时清空
     * 内存三槽；这里清加密密文与 holder，状态落 Rejected，返回 Failed 让数据层停止重试。
     */
    private suspend fun handleLogoutRequired(result: SessionRefreshResult): SessionRefreshOutcome {
        val reason = result.error.ifBlank { "登录态已失效，请重新登录" }
        runCatching { sessionStore.clear() }
        sessionHolder.clear()
        _sessionRestoreState.value = SessionRestoreState.Rejected(reason)
        return SessionRefreshOutcome.Failed(reason)
    }

    /**
     * 登录成功后调用：从核心取 access token + 身份字段，加密落盘并注入。
     *
     * @param refreshToken 登录回执里的 refresh_token（若 FFI/登录链路已暴露）；为空时
     *   凭证仍可恢复 access，但 access 过期后无法静默续期，会在首次 401 时如实降级重登。
     *   刷新轮换后的新 refresh 由 [refreshSessionAfterUnauthorized]（FFI refresh_session）
     *   整体覆盖落盘，不走本方法。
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
        val saved = coordinator.saveAfterLogin(credential)
        if (saved is SessionSaveResult.Saved) {
            registerPendingPushTokensIfSignedIn()
        }
        return saved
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

    /**
     * 完整凭证注入（issue #685）：冷启动从 Keystore 解密恢复后，一次写齐
     * access/refresh/expires 三 FFI 内存槽（set_session_credentials），
     * 使冷启动 access 过期时 refresh_session() 真正持有 refresh_token。
     */
    override fun injectCredential(credential: SessionCredential) {
        val core = wxlikeProvider()
            ?: throw CoreFailure.Unexpected("WxlikeCore 未就绪，无法注入登录凭证")
        core.setSessionCredentialsSync(
            accessToken = credential.token,
            refreshToken = credential.refreshToken.takeIf { it.isNotBlank() },
            expiresAtMs = credential.expiresAtMs.takeIf { it > 0L },
        )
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
