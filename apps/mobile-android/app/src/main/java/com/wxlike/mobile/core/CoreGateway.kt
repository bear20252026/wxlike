package com.wxlike.mobile.core

import uniffi.wxlike_ffi.CoreHandle
import uniffi.wxlike_ffi.EventSink
import uniffi.wxlike_ffi.WxlikeException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicBoolean

/**
 * CoreHandle 的 Kotlin 适配层（**通用 JSON 命令通道 + 事件订阅 + 生命周期**）。
 *
 * 分工（见 contracts/mobile/ffi-binding.md §6）：
 *  - 登录/短信/QR、会话与消息、媒体、outbox 等**类型化动作走 [WxlikeCore]**（WxlikeClient）；
 *  - 本类负责 CoreHandle 的 `dispatch` 通用 ActionRequest 通道、`subscribe` 事件流、
 *    `poll/cancel/pending/dispose`，以及会话恢复后的 **token 注入**（[setToken]）。
 *
 * token 注入时机（0.6.0 Task 5）：`open_with_secrets` 只读 base_url/data_dir 与注入的
 * cache-key，**不读登录 token**；冷启动从 AndroidKeyStore 解密出会话后，由
 * `SessionRestoreCoordinator` 在 [open] 成功之后调用 [setToken]（底层 `CoreHandle.set_token`
 * 已导出，见 crates/ffi/src/core_handle.rs）；退出登录调用 [clearToken]。
 *
 * 线程模型（契约 §4.1/§4.3）：
 *  - `EventSink.onEvent` 运行在 Rust 专用 `wxlike-sink` 线程（非 worker、非主线程）；
 *  - 回调内**只**把原始帧字符串塞进 [rawFrames] Channel，不做 JSON 解析、不写 State、
 *    不完成协程；解析/路由/State 写入都在 `scope(Dispatchers.IO)` 收集器里完成；
 *  - UI 侧用 `collectAsStateWithLifecycle` 在主线程观察 [events]/[frameConnection]。
 */
class CoreGateway private constructor(private val handle: CoreHandle) : AutoCloseable {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _events = MutableSharedFlow<CoreEvent>(extraBufferCapacity = 256)
    val events: SharedFlow<CoreEvent> = _events.asSharedFlow()

    /** 由 CoreHandle result/error 帧派生的连接态（权威 LiveState 以 WxlikeCore.liveInfo 为准）。 */
    private val _frameConnection = MutableStateFlow(ConnectionState.Unknown)
    val frameConnection: StateFlow<ConnectionState> = _frameConnection.asStateFlow()

    /** request_id -> 等待该帧的 deferred；dispatch 立即返回 id，帧经 sink 回来。 */
    private val pending = ConcurrentHashMap<String, CompletableDeferred<CoreEvent>>()
    private val closed = AtomicBoolean(false)

    /** sink 回调 -> IO 收集器的有界通道（满则丢最旧，与 Rust QUEUE_CAP 语义对齐）。 */
    private val rawFrames = Channel<String>(
        capacity = 256,
        onBufferOverflow = kotlinx.coroutines.channels.BufferOverflow.DROP_OLDEST,
    )

    private val sink = object : EventSink {
        override fun onEvent(eventJson: String) {
            // 仅入队：回调线程不做重活，也不切主线程写 State。
            rawFrames.trySend(eventJson)
        }
    }

    init {
        try {
            handle.subscribe(sink)
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
        scope.launch {
            for (raw in rawFrames) {
                val event = FrameDecoder.parse(raw)
                _events.tryEmit(event)
                route(event)
            }
        }
    }

    /** 把帧路由到等待者并更新帧派生连接态（在 IO 收集器线程执行）。 */
    private fun route(event: CoreEvent) {
        when (event) {
            is CoreEvent.Result -> {
                if (event.status == "ok") _frameConnection.value = ConnectionState.Online
                pending.remove(event.requestId)?.complete(event)
            }

            is CoreEvent.Error -> {
                val failure = CoreFailure.fromErrorFrame(event.code, event.message, event.retryable)
                when (failure) {
                    is CoreFailure.Offline -> _frameConnection.value = ConnectionState.Offline
                    is CoreFailure.Unauthorized -> _frameConnection.value = ConnectionState.Unauthorized
                    else -> Unit
                }
                pending.remove(event.requestId)?.complete(event)
            }

            is CoreEvent.Fatal -> {
                _frameConnection.value = ConnectionState.Offline
                pending.keys.forEach { id ->
                    pending.remove(id)?.completeExceptionally(CoreFailure.Unexpected(event.message))
                }
            }

            is CoreEvent.Overflow -> {
                // 有界队列溢出：消费者应据此重同步（重新拉列表/历史），不改变连接态。
            }

            is CoreEvent.Unknown -> Unit
        }
    }

    /**
     * 发送一条 ActionRequest 并等待与 request_id 对齐的结果帧。
     *
     * @param actionId 必须是 cmd CATALOG 中真实存在的 id（见 [CoreActions]）。
     * @param params 动作参数（JSON 对象）。
     * @param idempotencyKey 写命令必填（Session 对所有 Write 强制幂等键）；读命令可空。
     * @throws CoreFailure 核心异常 / error 帧 / 超时 / 已关闭。
     */
    suspend fun request(
        actionId: String,
        params: JSONObject = JSONObject(),
        idempotencyKey: String? = null,
        timeoutMs: Long = DEFAULT_TIMEOUT_MS,
    ): CoreEvent.Result {
        if (closed.get()) throw CoreFailure.Disposed("CoreGateway 已关闭，不能再 dispatch")

        val requestJson = buildRequestJson(actionId, params, idempotencyKey)
        val requestId = try {
            handle.dispatch(requestJson)
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }

        val deferred = CompletableDeferred<CoreEvent>()
        pending[requestId] = deferred

        if (_frameConnection.value == ConnectionState.Offline) {
            _frameConnection.value = ConnectionState.Reconnecting
        }

        val event = try {
            withTimeoutOrNull(timeoutMs) { deferred.await() }
                ?: throw CoreFailure.Timeout(requestId)
        } finally {
            pending.remove(requestId)
        }

        return when (event) {
            is CoreEvent.Result -> event
            is CoreEvent.Error ->
                throw CoreFailure.fromErrorFrame(event.code, event.message, event.retryable)
            is CoreEvent.Fatal -> throw CoreFailure.Unexpected(event.message)
            else -> throw CoreFailure.Unexpected("收到非预期帧：$event")
        }
    }

    /** 只投递不等待（返回 core 分配的 request_id）；用于取消等场景。 */
    fun dispatch(
        actionId: String,
        params: JSONObject = JSONObject(),
        idempotencyKey: String? = null,
    ): String {
        if (closed.get()) throw CoreFailure.Disposed("CoreGateway 已关闭")
        return try {
            handle.dispatch(buildRequestJson(actionId, params, idempotencyKey))
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }

    /** 取消一条在飞请求（CoreHandle.cancel）。 */
    fun cancel(requestId: String) {
        runCatching { handle.cancel(requestId) }
    }

    /**
     * 会话恢复后把登录 token 注入 CoreHandle（底层 `CoreHandle.set_token`，FFI 已导出）。
     *
     * 必须在 [open] 成功之后调用；token 来自 AndroidKeyStore 解密的壳侧会话，不来自
     * 明文 SharedPreferences。失败抛 [CoreFailure]，由恢复编排显式降级，不静默吞错。
     */
    fun setToken(token: String) {
        if (closed.get()) throw CoreFailure.Disposed("CoreGateway 已关闭，不能注入 token")
        try {
            handle.setToken(token)
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }

    /**
     * 退出登录 / 拒绝恢复时清除 CoreHandle 内存 token（底层 `CoreHandle.clear_token`）。
     *
     * 异常直接上抛，由 [SessionRestoreCoordinator.logout]/restore 的清理 `runCatching`
     * 兜底；本方法不静默吞错。核心已关闭时为幂等 no-op。
     */
    fun clearToken() {
        if (closed.get()) return
        handle.clearToken()
    }

    /** FFI 工作线程队列长度（角标/诊断用；**不是**持久 outbox 条数，outbox 走 WxlikeCore）。 */
    fun pendingJobCount(): Long = handle.pending().toLong()

    /** 兜底轮询（subscribe 为主；一般无需调用，勿在主线程阻塞 poll）。 */
    fun pollOnce(timeoutMs: ULong = 0u): String = handle.poll(timeoutMs)

    override fun close() {
        if (!closed.compareAndSet(false, true)) return
        pending.keys.forEach { id ->
            pending.remove(id)?.completeExceptionally(CoreFailure.Disposed("CoreGateway.close"))
        }
        rawFrames.close()
        scope.cancel()
        // dispose 幂等且最多阻塞 2s（Rust 侧有上限），直接同步调用，避免被 scope 取消。
        runCatching { handle.dispose() }
    }

    companion object {
        const val DEFAULT_TIMEOUT_MS = 30_000L

        /**
         * 打开核心（Q-23：**注入路径**，不再调用明文构造器 `CoreHandle.open`）。
         *
         * config JSON 对齐 `CoreHandle::open_with_secrets`：**只有** base_url 与 data_dir
         * 两个字段被读取（契约 core-config.md §2）；账号/device_id/token/timeout 写了也被忽略。
         * cache-key 由 [cacheKeyProvider] 提供（生产为 AndroidKeyStore 包裹实现），经
         * [SecretsInjection] 以 hex 注入 `open_with_secrets`，FFI 走内存 `MemSecrets`，
         * Android 生产路径不产生明文 `secrets.tsv`。
         *
         * 本壳**不保留**无注入的 `open(baseUrl, dataDir)` 重载：非 debug 构建也不允许
         * 回退到明文构造器——"只打警告"不算修复，必须在壳侧根因切断。
         */
        fun open(
            baseUrl: String,
            dataDir: String,
            cacheKeyProvider: KeyStoreProvider,
        ): CoreGateway {
            val config = JSONObject()
                .put("base_url", baseUrl)
                .put("data_dir", dataDir)
                .toString()
            val handle = try {
                SecretsInjection.openWithInjectedSecrets(config, cacheKeyProvider) { cfg, secrets ->
                    CoreHandle.openWithSecrets(cfg, secrets)
                }
            } catch (e: WxlikeException) {
                throw CoreFailure.from(e)
            } catch (e: IllegalArgumentException) {
                throw CoreFailure.Invalid(e.message ?: "cache-key 非法")
            }
            return CoreGateway(handle)
        }

        /** 构造 ActionRequest 信封；字段名对齐 wxlike_types::ActionRequest。 */
        internal fun buildRequestJson(
            actionId: String,
            params: JSONObject,
            idempotencyKey: String?,
        ): String {
            val req = JSONObject()
                .put("action_id", actionId)
                .put("params", params)
            if (!idempotencyKey.isNullOrBlank()) {
                req.put("idempotency_key", idempotencyKey)
            }
            return req.toString()
        }
    }
}
