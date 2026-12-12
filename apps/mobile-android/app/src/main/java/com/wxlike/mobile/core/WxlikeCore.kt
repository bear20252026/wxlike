package com.wxlike.mobile.core

import uniffi.wxlike_ffi.FfiFriend
import uniffi.wxlike_ffi.FfiFriendRequest
import uniffi.wxlike_ffi.FfiMediaBlob
import uniffi.wxlike_ffi.FfiProfile
import uniffi.wxlike_ffi.FfiMediaUploadResult
import uniffi.wxlike_ffi.FfiMediaUploadSession
import uniffi.wxlike_ffi.FfiMediaUploadStatus
import uniffi.wxlike_ffi.FfiQrDecision
import uniffi.wxlike_ffi.FfiQrExchangeResult
import uniffi.wxlike_ffi.FfiQrPoll
import uniffi.wxlike_ffi.FfiQrScanResult
import uniffi.wxlike_ffi.FfiQrTicket
import uniffi.wxlike_ffi.FfiSmsChallenge
import uniffi.wxlike_ffi.FfiUploadPartAck
import uniffi.wxlike_ffi.FlushReport
import uniffi.wxlike_ffi.LiveInfo
import uniffi.wxlike_ffi.LiveState
import uniffi.wxlike_ffi.MessagePage
import uniffi.wxlike_ffi.OutboxSummary
import uniffi.wxlike_ffi.SendOutcome
import uniffi.wxlike_ffi.SessionInfo
import uniffi.wxlike_ffi.ConversationList
import uniffi.wxlike_ffi.UnreadState
import uniffi.wxlike_ffi.WxlikeClient
import uniffi.wxlike_ffi.WxlikeException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext

/**
 * WxlikeClient 的 Kotlin 封装（**类型化 MVP 动作层**，契约 ffi-binding.md §2.3/§6）。
 *
 * 覆盖：凭据/会话、连接、会话与消息读、发送与 outbox、媒体分片上传/下载、
 * 短信登录、扫码登录、推送 token。所有 FFI 方法都是同步阻塞（HTTP 全局 10s 超时），
 * 这里统一 `withContext(Dispatchers.IO)` 调用；[WxlikeException] 统一映射为 [CoreFailure]。
 *
 * 存储：`WxlikeClient(base, dbPath)` 的 dbPath 是**单个 SQLite 文件**（outbox+缓存同库不同表），
 * 与 CoreHandle 的 `data_dir/client.db` 目录形态相互独立，**不得指向同一文件/目录**。
 */
class WxlikeCore private constructor(private val client: WxlikeClient) : AutoCloseable {

    private val _liveState = MutableStateFlow<LiveState?>(null)
    /** 最近一次 liveInfo/connect 读到的权威连接态；null 表示尚未刷新。 */
    val liveState: StateFlow<LiveState?> = _liveState.asStateFlow()

    private suspend fun <T> run(block: () -> T): T = withContext(Dispatchers.IO) {
        try {
            block()
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }

    // ------------------------------------------------------------ 凭据 / 会话

    suspend fun session(): SessionInfo = run { client.session() }

    suspend fun login(name: String, password: String): SessionInfo =
        run { client.login(name, password) }

    suspend fun register(name: String, password: String): SessionInfo =
        run { client.register(name, password) }

    suspend fun logout() = run { client.logout() }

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

    suspend fun friendRequestCreate(toUserId: String, message: String): FfiFriendRequest =
        run { client.friendRequestCreate(toUserId, message) }

    suspend fun friendRequestAccept(reqId: String) = run { client.friendRequestAccept(reqId) }

    suspend fun friendRequestDecline(reqId: String) = run { client.friendRequestDecline(reqId) }

    suspend fun profile(userId: String): FfiProfile = run { client.profile(userId) }

    suspend fun me(): FfiProfile = run { client.me() }

    suspend fun updateProfile(
        name: String?, avatar: String?, signature: String?,
    ): FfiProfile = run { client.updateProfile(name, avatar, signature) }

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

    suspend fun outboxStatus(): OutboxSummary = run { client.outboxStatus() }

    suspend fun flushOutbox(): FlushReport = run { client.flushOutbox() }

    suspend fun retryOutbox(taskId: String): OutboxSummary = run { client.retryOutbox(taskId) }

    suspend fun dropOutbox(taskId: String): Boolean = run { client.dropOutbox(taskId) }

    // ------------------------------------------------------------ 媒体

    suspend fun mediaUploadBegin(
        purpose: String, name: String, size: Long, mime: String, digest: String,
    ): FfiMediaUploadSession = run { client.mediaUploadBegin(purpose, name, size, mime, digest) }

    suspend fun mediaUploadPart(
        uploadId: String, offset: Long, bytes: ByteArray, digest: String,
    ): FfiUploadPartAck = run { client.mediaUploadPart(uploadId, offset, bytes, digest) }

    suspend fun mediaUploadComplete(uploadId: String, digest: String): FfiMediaUploadResult =
        run { client.mediaUploadComplete(uploadId, digest) }

    suspend fun mediaUploadStatus(uploadId: String): FfiMediaUploadStatus =
        run { client.mediaUploadStatus(uploadId) }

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
    }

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
    }

    override fun close() {
        runCatching { client.close() }
    }

    companion object {
        /** 打开 WxlikeClient；dbPath 必须是独立 SQLite 文件路径（非 CoreHandle 的 data_dir）。 */
        fun open(baseUrl: String, dbPath: String): WxlikeCore = try {
            WxlikeClient(baseUrl, dbPath).let { WxlikeCore(it) }
        } catch (e: WxlikeException) {
            throw CoreFailure.from(e)
        }
    }
}
