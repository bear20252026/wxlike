package com.wxlike.mobile.core

import uniffi.wxlike_ffi.ChatMessage
import uniffi.wxlike_ffi.EventSink
import uniffi.wxlike_ffi.FavoriteMessageArgs
import uniffi.wxlike_ffi.FfiCallIceInfo
import uniffi.wxlike_ffi.FfiCallSession
import uniffi.wxlike_ffi.FfiFavoriteRecord
import uniffi.wxlike_ffi.FfiFavoriteResult
import uniffi.wxlike_ffi.FfiForwardResult
import uniffi.wxlike_ffi.FfiFriend
import uniffi.wxlike_ffi.FfiFriendRequest
import uniffi.wxlike_ffi.FfiFriendTarget
import uniffi.wxlike_ffi.FfiGroupCreated
import uniffi.wxlike_ffi.FfiGroupInfo
import uniffi.wxlike_ffi.FfiLiveKitToken
import uniffi.wxlike_ffi.FfiMediaBlob
import uniffi.wxlike_ffi.FfiProfile
import uniffi.wxlike_ffi.FfiRedPacket
import uniffi.wxlike_ffi.FfiRedPacketClaim
import uniffi.wxlike_ffi.FfiRedPacketDetail
import uniffi.wxlike_ffi.FfiStatementPage
import uniffi.wxlike_ffi.FfiTransfer
import uniffi.wxlike_ffi.FfiTransferDraft
import uniffi.wxlike_ffi.FfiWalletBalance
import uniffi.wxlike_ffi.FfiMediaUploadResult
import uniffi.wxlike_ffi.FfiMediaUploadSession
import uniffi.wxlike_ffi.FfiMediaUploadStatus
import uniffi.wxlike_ffi.FfiQrDecision
import uniffi.wxlike_ffi.FfiQrExchangeResult
import uniffi.wxlike_ffi.FfiQrPoll
import uniffi.wxlike_ffi.FfiQrScanResult
import uniffi.wxlike_ffi.FfiQrTicket
import uniffi.wxlike_ffi.FfiRecallResult
import uniffi.wxlike_ffi.FfiSmsChallenge
import uniffi.wxlike_ffi.FfiUploadPartAck
import uniffi.wxlike_ffi.FfiUploadProgress
import uniffi.wxlike_ffi.FlushReport
import uniffi.wxlike_ffi.LiveInfo
import uniffi.wxlike_ffi.LiveState
import uniffi.wxlike_ffi.MessagePage
import uniffi.wxlike_ffi.OutboxSummary
import uniffi.wxlike_ffi.SendOutcome
import uniffi.wxlike_ffi.SessionInfo
import uniffi.wxlike_ffi.SecretStore
import uniffi.wxlike_ffi.SessionRefreshResult
import uniffi.wxlike_ffi.newWxlikeClientWithSecrets
import uniffi.wxlike_ffi.ConversationList
import uniffi.wxlike_ffi.UnreadState
import uniffi.wxlike_ffi.WxlikeClient
import uniffi.wxlike_ffi.WxlikeException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.launch
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import org.json.JSONObject

/**
 * WxlikeClient 的 Kotlin 封装（**类型化 MVP 动作层**，契约 ffi-binding.md §2.3/§6）。
 *
 * 覆盖：凭据/会话、连接、会话与消息读、发送与 outbox、媒体分片上传/下载、
 * 短信登录、扫码登录、推送 token。所有 FFI 方法都是同步阻塞（HTTP 全局 10s 超时），
 * 这里统一 `withContext(Dispatchers.IO)` 调用；[WxlikeException] 统一映射为 [CoreFailure]。
 *
 * 存储：`WxlikeClient(base, dbPath)` 的 dbPath 是 Android 壳唯一的 **SQLite 文件**
 * （消息/会话/outbox/缓存同库不同表）；issue #528 Batch C 单核收敛后不再启动第二内核，
 * 也不存在第二份 client.db。token 不落该库（由 AndroidKeyStore 加密保存）。
 */
class WxlikeCore private constructor(private val client: WxlikeClient) : AutoCloseable {

    private val _liveState = MutableStateFlow<LiveState?>(null)
    /** 最近一次 liveInfo/connect 或实时事件派生的权威连接态；null 表示尚未刷新。 */
    val liveState: StateFlow<LiveState?> = _liveState.asStateFlow()

    private val _realtimeEvents = MutableSharedFlow<String>(extraBufferCapacity = 64)
    /** WxlikeClient 实时事件 JSON（kind = realtime.connected/message/disconnected/reconnecting/rejected）。 */
    val realtimeEvents: SharedFlow<String> = _realtimeEvents.asSharedFlow()

    private val realtimeScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    /** EventSink 回调只做非阻塞入队；解析/状态更新在 realtimeScope 收集器完成。 */
    private val rawRealtime = Channel<String>(
        capacity = 64,
        onBufferOverflow = BufferOverflow.DROP_OLDEST,
    )
    private val realtimeSink = object : EventSink {
        override fun onEvent(eventJson: String) {
            rawRealtime.trySend(eventJson)
        }
    }

    init {
        try {
            client.subscribeEvents(realtimeSink)
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
        realtimeScope.launch {
            for (raw in rawRealtime) {
                handleRealtimeEvent(raw)
            }
        }
    }

    private fun handleRealtimeEvent(raw: String) {
        _realtimeEvents.tryEmit(raw)
        val json = runCatching { JSONObject(raw) }.getOrNull() ?: return
        when (json.optString("kind")) {
            "realtime.connected" -> _liveState.value = LiveState.ONLINE
            "realtime.disconnected" -> _liveState.value = LiveState.OFFLINE
            "realtime.rejected" -> {
                val reason = json.optString("reason").lowercase()
                _liveState.value = if (reason.contains("unauth")) {
                    LiveState.SIGNED_OUT
                } else {
                    LiveState.OFFLINE
                }
            }
            else -> Unit
        }
    }

    /** 启动实时长连接（protocol v3 WS）；未登录时静默跳过。失败抛 CoreFailure。 */
    fun startRealtimeSync() {
        if (client.sessionToken().isNullOrBlank()) return
        try {
            client.startRealtime()
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }

    /** 登录/恢复凭证后 best-effort 起实时连接；失败以 realtime.error 事件暴露，不回滚登录。 */
    private fun startRealtimeQuietly() {
        try {
            startRealtimeSync()
        } catch (e: CoreFailure) {
            rawRealtime.trySend(
                JSONObject()
                    .put("kind", "realtime.error")
                    .put("reason", e.message ?: e.javaClass.simpleName)
                    .toString(),
            )
        }
    }

    private suspend fun <T> run(block: () -> T): T = withContext(Dispatchers.IO) {
        try {
            block()
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }

    // ------------------------------------------------------------ 凭据 / 会话

    suspend fun session(): SessionInfo = run { client.session() }

    /**
     * 只读读取核心内存中的登录 token（0.6.0 Task 5 会话持久化）。
     * 登录成功后由 AppContainer 取此 token 经 AndroidKeyStore 加密落盘；未登录返回 null。
     */
    suspend fun sessionToken(): String? = run { client.sessionToken() }

    /**
     * 只读读取登录回执写入 Rust 本地 meta 的 refresh_token（0.6.1 登录永久持久化）。
     * 短信/密码登录成功后由 AppContainer 取它与 access 一并加密落盘；服务端未签发时返回 null。
     */
    suspend fun sessionRefreshToken(): String? = run { client.sessionRefreshToken() }

    /**
     * 只读读取登录回执写入 Rust 本地 meta 的 access 过期时间（毫秒时间戳）。
     * 短信 verify / QR 兑换会回传 expires_at；密码 auth_reply 当前不回传，返回 null。
     * 登录成功后由 AppContainer 随凭证加密落盘，供冷启动过期判定。
     */
    suspend fun sessionExpiresAt(): Long? = run { client.sessionExpiresAt() }

    /**
     * 权威静默续期（issue #685：替代旧 Android 侧重复 HTTP 刷新胶水）。
     * FFI `refresh_session` 走 `POST /api/sessions/refresh`，单飞/轮换状态机在
     * `client-core::refresh_kernel`；成功后新 access/refresh/expires 已写入 FFI 进程内存，
     * 调用方再经 [sessionToken]/[sessionRefreshToken]/[sessionExpiresAt] 读取并加密落盘。
     * 返回字段不含令牌；`refreshed/retryable/logout_required/error` 由容器据此收敛。
     */
    suspend fun refreshSession(): SessionRefreshResult = run { client.refreshSession() }

    /**
     * 同步注入内存 access token（供 [com.wxlike.mobile.core.session.SessionTokenInjector]
     * 适配器在协程内调用）。FFI `set_token` 仅写进程内内存槽、无网络/磁盘 IO，
     * 可在调用线程直接执行；失败抛 [CoreFailure]。issue #514 P0-1：这是 CoreRepository
     * 全部业务请求实际携带 `Authorization: Bearer` 的主通道（旧实现只注入 Kotlin gateway，
     * 业务请求走 WxlikeClient，导致 token 断链）。
     */
    fun setTokenSync(token: String) {
        try {
            client.setToken(token)
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
        startRealtimeQuietly()
    }

    /**
     * 冷启动从 AndroidKeyStore 解密恢复**完整凭证**（access + refresh + expires）。
     * FFI `set_session_credentials` 经统一会话状态机一次写齐三内存槽（不置在线、不动 my_id），
     * 使冷启动 access 过期时 [refreshSession] 真正持有 refresh_token。
     * 仅写进程内存、不落 SQLite；[refreshToken]/[expiresAtMs] 可为 null（旧密文缺字段）。
     */
    fun setSessionCredentialsSync(
        accessToken: String,
        refreshToken: String?,
        expiresAtMs: Long?,
    ) {
        try {
            client.setSessionCredentials(accessToken, refreshToken, expiresAtMs)
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
        startRealtimeQuietly()
    }

    /**
     * 冷启动从注入的 OS 密钥端口（Android Keystore 回调）恢复完整会话。
     * 返回 true 表示已校验并写入内存/本地身份 meta；false 表示没有保存的会话；
     * 损坏条目会抛 [CoreFailure]（Rust 已删除坏条目）。
     */
    fun restoreSessionFromSecretsSync(): Boolean {
        try {
            return client.restoreSession()
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }

    /**
     * 旧壳兼容迁移：把当前内存会话立即写入注入的 OS 密钥端口（Rust `Secrets` seam）。
     * 主路径登录/刷新由 Rust 状态机自动持久化；仅旧 `EncryptedSessionStore` 回退恢复成功后
     * 调一次，把历史凭证迁入新存储。
     */
    fun persistSessionNow(): Boolean {
        try {
            client.persistSessionNow()
            return true
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }

    /** 最近一次 OS 密钥写入/删除失败原因（成功后清空）；无失败返回 null。 */
    fun sessionPersistenceError(): String? = try {
        client.sessionPersistenceError()
    } catch (e: WxlikeException) {
        throw CoreFailure.from(e)
    }

    /** 同步清除内存 access token（退出登录 / 续期被拒降级）；FFI 侧不落盘。 */
    fun clearTokenSync() {
        try {
            client.clearToken()
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }

    suspend fun login(name: String, password: String): SessionInfo =
        run { client.login(name, password) }.also { startRealtimeQuietly() }

    suspend fun register(name: String, password: String): SessionInfo =
        run { client.register(name, password) }.also { startRealtimeQuietly() }

    suspend fun logout() {
        runCatching { client.stopRealtime() }
        run { client.logout() }
        _liveState.value = LiveState.SIGNED_OUT
    }

    suspend fun registerPushToken(platform: String, token: String) =
        run { client.registerPushToken(platform, token) }

    // ------------------------------------------------------------ 连接

    suspend fun connect(): LiveInfo = run {
        val info = client.connect()
        _liveState.value = info.state
        info
    }

    suspend fun disconnect() = run { client.disconnect() }

    suspend fun liveInfo(): LiveInfo = run {
        val info = client.liveInfo()
        _liveState.value = info.state
        info
    }

    // ------------------------------------------------------------ 好友 / 资料

    suspend fun friends(): List<FfiFriend> = run { client.friends() }

    suspend fun friendRequestsIncoming(): List<FfiFriendRequest> = run { client.friendRequestsIncoming() }

    suspend fun friendRequestsOutgoing(): List<FfiFriendRequest> = run { client.friendRequestsOutgoing() }

    /**
     * 发起好友请求。[toUserId] 为服务端 16 位 hex user_id（旧语义），映射到 FFI 新枚举
     * [FfiFriendTarget.UserId]（Rust 侧对应 `to_user_id`）；FFI 另支持 Handle/Phone 变体，
     * 本封装当前只暴露 user_id 通道（与 CoreRepository.createFriendRequest 约定一致）。
     */
    suspend fun friendRequestCreate(toUserId: String, message: String): FfiFriendRequest =
        run { client.friendRequestCreate(FfiFriendTarget.UserId(toUserId), message) }

    // ------------------------------------------------------------ 群管理

    suspend fun groupCreate(
        name: String,
        memberIds: List<String>,
        idempotencyKey: String,
    ): FfiGroupCreated = run { client.groupCreate(name, memberIds, idempotencyKey) }

    suspend fun groupRename(groupId: String, name: String): FfiGroupInfo =
        run { client.groupRename(groupId, name) }

    suspend fun groupInfo(groupId: String): FfiGroupInfo = run { client.groupInfo(groupId) }

    suspend fun friendRequestAccept(reqId: String) = run { client.friendRequestAccept(reqId) }

    suspend fun friendRequestDecline(reqId: String) = run { client.friendRequestDecline(reqId) }

    suspend fun profile(userId: String): FfiProfile = run { client.profile(userId) }

    suspend fun me(): FfiProfile = run { client.me() }

    /**
     * 更新本人资料。gender/region/phone 为 FFI 新增字段（Rust `update_profile`）：
     * 传 `null` 表示本次不修改该字段（Rust `None`，请求体省略该键）；传 `""` 表示显式清空。
     * 当前 UI（ProfileEditPage）只编辑 name/signature，故这三项默认 null（不提交），
     * 不伪造性别/地区/手机号；phone 非空时服务端做归一化与格式校验（非法返回 422）。
     */
    suspend fun updateProfile(
        name: String?, avatar: String?, signature: String?,
        gender: String? = null, region: String? = null, phone: String? = null,
    ): FfiProfile = run {
        client.updateProfile(name, avatar, signature, gender, region, phone)
    }

    fun directConvId(otherUserId: String): String = client.directConvId(otherUserId)

    // ------------------------------------------------------------ 会话 / 消息读

    suspend fun conversations(): ConversationList = run { client.conversations() }

    suspend fun history(conv: String, beforeSeq: Long, limit: Long): MessagePage =
        run { client.history(conv, beforeSeq, limit) }

    suspend fun unread(conv: String): UnreadState = run { client.unread(conv) }

    suspend fun markRead(conv: String, uptoSeq: Long): UnreadState =
        run { client.markRead(conv, uptoSeq) }

    // ------------------------------------------------------------ 发送 / outbox

    suspend fun sendText(conv: String, text: String): SendOutcome =
        run { client.sendText(conv, text) }

    suspend fun sendImage(conv: String, mediaId: String, text: String, idempotencyKey: String): SendOutcome =
        run { client.sendImage(conv, mediaId, text, idempotencyKey) }

    /**
     * 发送语音消息：mediaId 来自 purpose=voice 上传完成；durationMs 1..=60000；
     * waveform 恰好 40 个 0..=100。与图片/文本共用 Rust 持久 outbox 与幂等键。
     */
    suspend fun sendVoice(
        conv: String,
        mediaId: String,
        durationMs: Long,
        waveform: List<Long>,
        idempotencyKey: String,
    ): SendOutcome = run {
        client.sendVoice(conv, mediaId, durationMs, waveform, idempotencyKey)
    }

    /** 回复消息：quoteOf 为被引消息 hex id；幂等键由调用方生成，重试复用。 */
    suspend fun sendTextReply(
        conv: String,
        text: String,
        quoteOf: String,
        idempotencyKey: String,
    ): SendOutcome = run { client.sendTextReply(conv, text, quoteOf, idempotencyKey) }

    /** 转发消息到目标会话（服务端在目标会话落一条转发消息）。 */
    suspend fun forwardMessage(
        fromConv: String,
        toConv: String,
        msgId: String,
        idempotencyKey: String,
    ): FfiForwardResult = run { client.forwardMessage(fromConv, toConv, msgId, idempotencyKey) }

    /** 撤回本人消息（UI 须先弹确认；服务端强制作者鉴权与时间窗）。 */
    suspend fun recallMessage(conv: String, msgId: String): FfiRecallResult =
        run { client.recallMessage(conv, msgId) }

    /** 收藏一条聊天消息（收藏域 /api/v1/favorites/actions/favorite.message.add）。 */
    suspend fun favoriteMessage(
        sourceConv: String,
        sourceMsgId: String,
        kind: String,
        text: String,
        mediaId: String,
        sender: String,
        sentAtMs: Long,
        snapshotLabel: String,
    ): FfiFavoriteResult = run {
        // FFI 导出面已收敛为 FavoriteMessageArgs Record（clippy 参数上限）；
        // 本层对外仍保持 8 标量签名，CoreRepository 等上层无需改动。
        client.favoriteMessage(
            FavoriteMessageArgs(
                sourceConv = sourceConv,
                sourceMsgId = sourceMsgId,
                kind = kind,
                text = text,
                mediaId = mediaId,
                sender = sender,
                sentAtMs = sentAtMs,
                snapshotLabel = snapshotLabel,
            ),
        )
    }

    /** 全局消息搜索；会话内过滤由 Repository/UI 按 convId 做。 */
    suspend fun searchMessages(q: String, limit: Long): List<ChatMessage> =
        run { client.searchMessages(q, limit) }

    suspend fun outboxStatus(): OutboxSummary = run { client.outboxStatus() }

    suspend fun flushOutbox(): FlushReport = run { client.flushOutbox() }

    suspend fun retryOutbox(taskId: String): OutboxSummary = run { client.retryOutbox(taskId) }

    suspend fun dropOutbox(taskId: String): Boolean = run { client.dropOutbox(taskId) }

    // ------------------------------------------------------------ 通话信令 / 收藏读取
    // issue #685：旧 AndroidHttpCallSignalingGateway / AndroidHttpFavoritesGateway 的
    // JDK HTTP 胶水已下线，统一由 Rust FFI 承载（self.http 自动带 access token、classify 分类）。
    // 401 由 Kotlin 适配器经 SessionExecutor 捕获 CoreFailure.Unauthorized → refreshSession → 重试一次。

    /** 主叫发起通话：POST /api/call/invite；[convId] 为空时 FFI 省略 conv_id。 */
    suspend fun callInvite(
        calleeId: String,
        kind: String,
        convId: String?,
    ): FfiCallSession = run { client.callInvite(calleeId, kind, convId) }

    /** 被叫接听：POST /api/call/{id}/accept。 */
    suspend fun callAccept(callId: String): FfiCallSession = run { client.callAccept(callId) }

    /** 被叫拒绝：POST /api/call/{id}/decline。 */
    suspend fun callDecline(callId: String): FfiCallSession = run { client.callDecline(callId) }

    /** 任一方挂断：POST /api/call/{id}/hangup。 */
    suspend fun callHangup(callId: String): FfiCallSession = run { client.callHangup(callId) }

    /** ICE/TURN 探测：GET /api/call/ice（幂等读）。 */
    suspend fun callIce(): FfiCallIceInfo = run { client.callIce() }

    /** LiveKit 入房凭证：POST /api/call/{conv}/livekit-token；token 不落盘。 */
    suspend fun callLivekitToken(convId: String, deviceId: String): FfiLiveKitToken =
        run { client.callLivekitToken(convId, deviceId) }

    /** 收藏列表：POST /api/v1/favorites/actions/favorite.list。 */
    suspend fun favoriteList(limit: Long): List<FfiFavoriteRecord> =
        run { client.favoriteList(limit) }

    /** 收藏搜索：POST /api/v1/favorites/actions/favorite.search。 */
    suspend fun favoriteSearch(query: String, limit: Long): List<FfiFavoriteRecord> =
        run { client.favoriteSearch(query, limit) }

    // ------------------------------------------------------------ 媒体

    suspend fun mediaUploadBegin(
        purpose: String, name: String, size: Long, mime: String, digest: String,
    ): FfiMediaUploadSession = run { client.mediaUploadBegin(purpose, name, size, mime, digest) }

    suspend fun mediaUploadPart(
        uploadId: String, offset: Long, bytes: ByteArray, digest: String,
    ): FfiUploadPartAck = run { client.mediaUploadPart(uploadId, offset, bytes, digest) }

    suspend fun mediaUploadComplete(uploadId: String, digest: String): FfiMediaUploadResult =
        run { client.mediaUploadComplete(uploadId, digest) }

    /** 发起语音上传会话（purpose=voice，随附时长/波形，服务端按 voice 规则校验）。 */
    suspend fun mediaUploadBeginVoice(
        name: String,
        size: Long,
        mime: String,
        digest: String,
        durationMs: Long,
        waveform: List<Long>,
    ): FfiMediaUploadSession = run {
        client.mediaUploadBeginVoice(name, size, mime, digest, durationMs, waveform)
    }

    /** 完成语音上传（随附时长/波形复核），返回真实 media_id。 */
    suspend fun mediaUploadCompleteVoice(
        uploadId: String,
        digest: String,
        durationMs: Long,
        waveform: List<Long>,
    ): FfiMediaUploadResult = run {
        client.mediaUploadCompleteVoice(uploadId, digest, durationMs, waveform)
    }

    suspend fun mediaUploadStatus(uploadId: String): FfiMediaUploadStatus =
        run { client.mediaUploadStatus(uploadId) }

    /** 真实分片上传进度（服务端确认偏移 / 声明大小），不做本地估算。 */
    suspend fun mediaUploadProgress(uploadId: String): FfiUploadProgress =
        run { client.mediaUploadProgress(uploadId) }

    suspend fun mediaBlobGet(mediaId: String, thumb: Boolean): FfiMediaBlob =
        run { client.mediaBlobGet(mediaId, thumb) }

    // ------------------------------------------------------------ 短信登录

    suspend fun identityLoginChallenge(
        phone: String, purpose: String, deviceId: String, defaultCc: String,
    ): FfiSmsChallenge = run { client.identityLoginChallenge(phone, purpose, deviceId, defaultCc) }

    suspend fun identityLoginVerify(
        challengeId: String, code: String, consentsJson: String, idempotencyKey: String,
    ): SessionInfo = run {
        client.identityLoginVerify(challengeId, code, consentsJson, idempotencyKey)
    }.also { startRealtimeQuietly() }

    suspend fun identityLoginResend(
        challengeId: String, phone: String, purpose: String, deviceId: String, defaultCc: String,
    ): FfiSmsChallenge = run {
        client.identityLoginResend(challengeId, phone, purpose, deviceId, defaultCc)
    }

    // ------------------------------------------------------------ 扫码登录

    suspend fun qrLoginCreate(deviceId: String, platform: String, label: String): FfiQrTicket =
        run { client.qrLoginCreate(deviceId, platform, label) }

    suspend fun qrLoginBind(
        qrId: String, secret: String, verifier: String,
        deviceId: String, platform: String, label: String,
    ): FfiQrDecision = run {
        client.qrLoginBind(qrId, secret, verifier, deviceId, platform, label)
    }

    suspend fun qrLoginScan(secret: String): FfiQrScanResult = run { client.qrLoginScan(secret) }

    suspend fun qrLoginApprove(qrId: String): FfiQrDecision = run { client.qrLoginApprove(qrId) }

    suspend fun qrLoginReject(qrId: String): FfiQrDecision = run { client.qrLoginReject(qrId) }

    suspend fun qrLoginPoll(qrId: String, verifier: String): FfiQrPoll =
        run { client.qrLoginPoll(qrId, verifier) }

    suspend fun qrLoginExchange(
        qrId: String, verifier: String, deviceId: String, platform: String, userAgent: String,
    ): FfiQrExchangeResult = run {
        client.qrLoginExchange(qrId, verifier, deviceId, platform, userAgent)
    }.also { startRealtimeQuietly() }

    // ------------------------------------------------------------ 资金（commerce actions）
    // 金额一律字符串最小单位（分）；错误统一为 CoreFailure.Commerce（code 可分支）。

    /** 钱包余额（total/available/locked，字符串分）。 */
    suspend fun walletBalance(): FfiWalletBalance = run { client.walletBalance() }

    /** 流水分页；before 为上一页 nextCursor，首页传空串。 */
    suspend fun walletStatement(before: String, limit: Long): FfiStatementPage =
        run { client.walletStatement(before, limit) }

    /** 转账预演：返回带确认令牌的草稿（无副作用）。 */
    suspend fun transferPrepare(
        toUserId: String, amountCents: String, note: String,
    ): FfiTransferDraft = run { client.transferPrepare(toUserId, amountCents, note) }

    /** 确认页创建转账；draft 必须是 prepare 原草稿，幂等键重试复用。 */
    suspend fun transferCreate(
        draft: FfiTransferDraft, confirmationToken: String, idempotencyKey: String,
    ): FfiTransfer = run { client.transferCreate(draft, confirmationToken, idempotencyKey) }

    suspend fun transferAccept(id: String): FfiTransfer = run { client.transferAccept(id) }

    suspend fun transferReject(id: String): FfiTransfer = run { client.transferReject(id) }

    suspend fun transferGet(id: String): FfiTransfer = run { client.transferGet(id) }

    /** 发红包（总金额分、个数、祝福语、封面 id；封面当前服务端不存储）。 */
    suspend fun redPacketCreate(
        convId: String, amountCents: String, count: Long, blessing: String, coverId: String,
    ): FfiRedPacket = run { client.redPacketCreate(convId, amountCents, count, blessing, coverId) }

    suspend fun redPacketGet(id: String): FfiRedPacketDetail = run { client.redPacketGet(id) }

    /** 领取红包；领取金额只取服务端返回。 */
    suspend fun redPacketClaim(id: String): FfiRedPacketClaim = run { client.redPacketClaim(id) }

    override fun close() {
        runCatching { client.stopRealtime() }
        realtimeScope.cancel()
        runCatching { client.close() }
    }

    companion object {
        /** 打开 WxlikeClient；dbPath 是 Android 壳唯一的 SQLite 文件路径。
         * 传入 [secretStore] 时由 Rust 会话状态机经 `Secrets` 端口自动持久化/恢复凭证。
         */
        fun open(
            baseUrl: String,
            dbPath: String,
            secretStore: SecretStore? = null,
        ): WxlikeCore = try {
            val client = if (secretStore != null) {
                newWxlikeClientWithSecrets(baseUrl, dbPath, secretStore)
            } else {
                WxlikeClient(baseUrl, dbPath)
            }
            WxlikeCore(client)
        } catch (e: CoreFailure) {
            throw e
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }
}
