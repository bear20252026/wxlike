package com.wxlike.mobile.di

import android.content.Context
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.core.session.AndroidKeystoreSecretStore
import com.wxlike.mobile.core.session.ColdStartRetrySingleFlight
import com.wxlike.mobile.core.session.SessionCredential
import com.wxlike.mobile.core.session.SessionRefreshOutcome
import com.wxlike.mobile.core.session.SessionRefreshTrigger
import com.wxlike.mobile.core.session.SessionSaveResult
import com.wxlike.mobile.core.session.SessionTokenHolder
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
    /** 核心打开中 / 会话恢复中：显示启动加载，不闪登录屏。 */
    data object Restoring : SessionRestoreState
    data class Restored(val credential: SessionCredential) : SessionRestoreState
    data object LoggedOut : SessionRestoreState

    /** 密钥损坏 / 服务端拒绝 refresh：已显式降级未登录，[reason] 必须展示上报。 */
    data class Rejected(val reason: String) : SessionRestoreState

    /**
     * 冷启动 access 过期但刷新因网络/5xx 瞬时失败：**凭证保留、未清密钥、未踢登录**。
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
 * 会话持久化（B3 收口）：壳侧不再持有第二份加密存储/回退/迁移逻辑。凭证的读写时机、
 * 格式与轮换全部由 Rust 会话状态机经 `Secrets` seam 驱动：[AndroidKeystoreSecretStore]
 * 是唯一的 `SecretStore` 回调实现；冷启动 `restore_session`、登录/续期成功自动覆盖、
 * 登出/被拒自动删除，壳侧只维护进程内内存副本 [sessionHolder] 并读取持久化错误如实展示。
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

    /** 进程内会话副本（与 Rust 内存槽配对，退出时一起清）。 */
    val sessionHolder: SessionTokenHolder = SessionTokenHolder()

    /** FCM/后续推送 provider 交来的设备 token；登录后补注册，成功才移除。 */
    private val pendingPushTokens = java.util.concurrent.ConcurrentHashMap<String, String>()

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

    /**
     * 冷启动重试容器级单飞闸（审计 P1-3）：慢网连点「重试」时复用同一个在途恢复 Job，
     * 绝不并发两次 restoreSession()/refresh；Job 结束后槽位清空，失败落 Unavailable 后可再次发起。
     */
    private val retrySingleFlight = ColdStartRetrySingleFlight()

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
                _coreState.value = CoreState.Failed(t)
                _sessionRestoreState.value = SessionRestoreState.LoggedOut
            }
        }
    }

    /**
     * 冷启动恢复：Rust `Secrets` seam 从注入的 [AndroidKeystoreSecretStore] 校验/恢复完整
     * 会话（access/refresh/expires/user_id/server），成功后写内存副本并注入 WxlikeCore。
     * 任何恢复异常都收敛为 [SessionRestoreState.Rejected]（降级未登录），不阻断核心就绪。
     */
    private suspend fun restoreSession() {
        // 恢复（含冷启动重试）一开始就置 Restoring：UI 立即切到启动加载态，避免在 Unavailable
        // 重试屏上短暂可点/闪态；WxNav 对 Restoring 渲染 SessionBootSplash，与状态机测试对齐。
        _sessionRestoreState.value = SessionRestoreState.Restoring

        val restored = runCatchingCancellable {
            wxlike?.restoreSessionFromSecretsSync() ?: false
        }.getOrElse { t ->
            _sessionRestoreState.value = SessionRestoreState.Rejected(
                t.message ?: t.javaClass.simpleName,
            )
            return
        }
        if (!restored) {
            sessionHolder.clear()
            _sessionRestoreState.value = SessionRestoreState.LoggedOut
            return
        }

        val client = wxlike
        if (client == null) {
            _sessionRestoreState.value = SessionRestoreState.Rejected("业务核心未就绪，登录态暂无法注入")
            return
        }
        val info = client.session()
        val token = client.sessionToken().orEmpty()
        val credential = SessionCredential(
            token = token,
            userId = info.userId,
            serverUrl = config.baseUrl,
            savedAtMs = System.currentTimeMillis(),
            refreshToken = client.sessionRefreshToken().orEmpty(),
            expiresAtMs = client.sessionExpiresAt() ?: 0L,
        )
        if (!credential.isValid()) {
            // Rust 已报告恢复成功却没有完整凭证：按拒绝恢复处理，不进入会话列表。
            client.clearTokenSync()
            sessionHolder.clear()
            _sessionRestoreState.value = SessionRestoreState.Rejected(
                "系统密钥恢复的会话缺少必要凭证",
            )
            return
        }
        sessionHolder.set(credential)
        _sessionRestoreState.value = SessionRestoreState.Restored(credential)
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
     * 复用同一套单飞，网络恢复后可再次续期；全程不清密钥、不踢登录。
     *
     * P1-3 修复：
     *  1. 经 [retrySingleFlight] 容器级单飞——并发连点时第二次直接复用同一个在途 Job，
     *     绝不并发两次 restoreSession()/refresh；Job 结束后槽位清空，第一次失败落 Unavailable
     *     后再次点击仍能重新发起。
     *  2. 实际恢复跑在容器级 [appScope]（SupervisorJob + IO，随进程存活）：屏级 scope 取消
     *     只中断对 await 的等待，不取消已在服务端消费一次性 refresh 的刷新 Job（P3-4 scope 统一）。
     */
    suspend fun retrySessionRestore() {
        retrySingleFlight.run(appScope) {
            withContext(Dispatchers.IO) { restoreSession() }
        }
    }

    /**
     * 401/EXPIRED 后由数据层/UI 调用：经 FFI `refresh_session()` 静默续期（单飞/轮换状态机在
     * Rust `client-core::refresh_kernel`，并发只刷一次）。
     * 成功：新 access/refresh/expires 已在 FFI 内存并由 Rust 状态机自动覆盖密钥；
     * 服务端明确拒绝：Rust 已清密钥/内存并把状态落到 Rejected；瞬时失败：保留凭证返回 Unavailable。
     *
     * 容器级 appScope.async 保留（issue #514 P1-1）：页面退出/作用域取消只中断对 await 的
     * 等待，不取消已在服务端消费一次性 refresh_token 的刷新 Job，避免轮换票丢失、整条刷新链断掉。
     */
    override suspend fun refreshSessionAfterUnauthorized(): SessionRefreshOutcome {
        val deferred = appScope.async { doRefreshSession() }
        return deferred.await()
    }

    private suspend fun doRefreshSession(): SessionRefreshOutcome {
        val client = wxlike
            ?: return SessionRefreshOutcome.Failed("会话核心未就绪，无法静默续期")
        // 冷启动过期路径：FFI 内存可能只有 access（setTokenSync 注入），先把内存副本里的
        // 完整旧凭证注入 FFI，保证 refresh_session() 持有 refresh_token（issue #685）。
        ensureFfiRestoredCredentials(client)
        val result = try {
            client.refreshSession()
        } catch (t: Throwable) {
            if (t is kotlinx.coroutines.CancellationException) throw t
            // 异常也要收敛为失败/降级，绝不能伪成功；瞬时异常按可重试处理，保留密钥/内存凭证。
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
     * 冷启动恢复完整凭证到 FFI：若 FFI 内存尚无 refresh_token，则从内存副本取旧凭证，
     * 经 set_session_credentials 一次写齐 access/refresh/expires。
     * 已持有 refresh（登录后/上次刷新后）时不重复注入，避免无谓 epoch+1 中止在途刷新。
     */
    private suspend fun ensureFfiRestoredCredentials(client: WxlikeCore) {
        val ffiRefresh = runCatching { client.sessionRefreshToken() }.getOrNull()
        if (!ffiRefresh.isNullOrBlank()) return
        val stored = sessionHolder.get() ?: return
        val refresh = stored.refreshToken.takeIf { it.isNotBlank() } ?: return
        val expires = stored.expiresAtMs.takeIf { it > 0L }
        client.setSessionCredentialsSync(stored.token, refresh, expires)
    }

    /**
     * FFI 刷新成功：读回新三槽 → 覆盖内存副本 → 状态落 Restored。落盘由 Rust 状态机自动
     * 完成；Rust 记录了持久化错误时如实映射为 RefreshedUnpersisted（本次进程内会话可用，
     * 重启后需重新登录），不踢回登录页。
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
        val updated = (base ?: SessionCredential(
            token = access,
            userId = "",
            serverUrl = config.baseUrl,
        )).copy(
            token = access,
            refreshToken = refresh,
            savedAtMs = System.currentTimeMillis(),
            expiresAtMs = if (expires > 0L) expires else base?.expiresAtMs ?: 0L,
        )
        sessionHolder.set(updated)
        _sessionRestoreState.value = SessionRestoreState.Restored(updated)
        val persistError = runCatching { client.sessionPersistenceError() }.getOrNull()
        return if (persistError == null) {
            SessionRefreshOutcome.Refreshed(updated)
        } else {
            SessionRefreshOutcome.RefreshedUnpersisted(
                updated,
                "新登录态加密落盘失败：$persistError；本次使用不受影响，重启后需要重新登录",
            )
        }
    }

    /**
     * 服务端明确拒绝（refresh 重放吊销/过期/缺 refresh）：Rust 已在 logout_required 时清空
     * 内存三槽并删除密钥；这里清内存副本，状态落 Rejected，返回 Failed 让数据层停止重试。
     */
    private suspend fun handleLogoutRequired(result: SessionRefreshResult): SessionRefreshOutcome {
        val reason = result.error.ifBlank { "登录态已失效，请重新登录" }
        sessionHolder.clear()
        _sessionRestoreState.value = SessionRestoreState.Rejected(reason)
        return SessionRefreshOutcome.Failed(reason)
    }

    /**
     * 登录成功后调用：从核心取 access token + 身份字段刷新内存副本。
     *
     * 凭证落盘由 Rust `Secrets` seam 自动完成（Login 变更在 gate 内覆盖写入 OS 密钥）；
     * 这里读取 Rust 记录的持久化错误：失败返回 [SessionSaveResult.Failed]，调用方必须如实
     * 提示（不得假称已持久化）。
     */
    suspend fun persistSessionAfterLogin(
        refreshToken: String? = null,
        expiresAtMs: Long = 0L,
    ): SessionSaveResult {
        val client = wxlike ?: return SessionSaveResult.Failed("核心未就绪，无法保存会话")
        val token = client.sessionToken()
            ?: return SessionSaveResult.Failed("登录成功但核心未返回 token，无法加密落盘")
        val info = client.session()
        val credential = SessionCredential(
            token = token,
            userId = info.userId,
            serverUrl = config.baseUrl,
            savedAtMs = System.currentTimeMillis(),
            refreshToken = client.sessionRefreshToken() ?: refreshToken.orEmpty(),
            expiresAtMs = client.sessionExpiresAt() ?: expiresAtMs,
        )
        val persistError = runCatching { client.sessionPersistenceError() }.getOrNull()
        if (persistError != null) {
            return SessionSaveResult.Failed("会话加密落盘失败：$persistError")
        }
        sessionHolder.set(credential)
        _sessionRestoreState.value = SessionRestoreState.Restored(credential)
        registerPendingPushTokensIfSignedIn()
        return SessionSaveResult.Saved
    }

    /**
     * 退出登录：清内存副本 + WxlikeClient token，再走类型化核心 logout
     * （Rust 在同一临界区内清本地凭据/消息/队列并删除 OS 密钥）。成功后 UI 回登录屏。
     */
    suspend fun logoutSession() {
        // 取消（页面退出/作用域取消）必须向上传播，不能被 runCatching 吞成普通失败。
        runCatchingCancellable { repository?.logout() }
        sessionHolder.clear()
        _sessionRestoreState.value = SessionRestoreState.LoggedOut
    }

    fun close() {
        wxlike?.close()
        wxlike = null
        repository = null
        appScope.coroutineContext[kotlinx.coroutines.Job]?.cancel()
    }
}

/** 把任意 Throwable 转成用户可读文案（保留 CoreFailure 的分类）。 */
fun Throwable.toDisplayText(): String = when (this) {
    is CoreFailure -> message ?: toString()
    else -> "${javaClass.simpleName}: ${message ?: toString()}"
}
