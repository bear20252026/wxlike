package com.wxlike.mobile.data

import android.content.Context
import android.net.Uri
import com.wxlike.mobile.core.ConnectionState
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.CoreGateway
import com.wxlike.mobile.core.WxlikeCore
import uniffi.wxlike_ffi.ConversationList
import uniffi.wxlike_ffi.FfiFriend
import uniffi.wxlike_ffi.FfiFriendRequest
import uniffi.wxlike_ffi.FfiMediaBlob
import uniffi.wxlike_ffi.FfiProfile
import uniffi.wxlike_ffi.FfiQrExchangeResult
import uniffi.wxlike_ffi.FfiQrPoll
import uniffi.wxlike_ffi.FfiQrTicket
import uniffi.wxlike_ffi.FfiSmsChallenge
import uniffi.wxlike_ffi.FlushReport
import uniffi.wxlike_ffi.LiveInfo
import uniffi.wxlike_ffi.LiveState
import uniffi.wxlike_ffi.MessagePage
import uniffi.wxlike_ffi.OutboxSummary
import uniffi.wxlike_ffi.SendOutcome
import uniffi.wxlike_ffi.SessionInfo
import uniffi.wxlike_ffi.UnreadState
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.util.UUID

/**
 * 面向 UI 的数据仓库。
 *
 * 动作全部走 [WxlikeCore]（WxlikeClient 类型化 FFI，真实 HTTP/outbox/缓存）；
 * [gateway]（CoreHandle）仅用于通用事件流与诊断（pending 工作队列长度），可为 null。
 * 不维护第二套发送队列：发送状态/outbox 真相都在 Rust WxlikeClient 的持久队列里，
 * 重启后由 Rust 恢复，Kotlin 侧只读取 [OutboxSummary]/[SendOutcome]。
 */
class CoreRepository(
    private val wxlike: WxlikeCore,
    private val gateway: CoreGateway?,
    private val config: ServerConfig,
    private val appContext: Context,
) {

    /** CoreHandle 帧派生连接态（gateway 缺失时恒为 Unknown）。 */
    val frameConnection: StateFlow<ConnectionState> =
        gateway?.frameConnection ?: MutableStateFlow(ConnectionState.Unknown)

    /** WxlikeClient 权威连接态（LiveState 枚举）。 */
    val liveState: StateFlow<LiveState?> = wxlike.liveState

    // ---------------------------------------------------------------- 会话 / 消息

    suspend fun conversations(): ConversationList = wxlike.conversations()

    suspend fun history(conv: String, beforeSeq: Long, limit: Long = 30): MessagePage =
        wxlike.history(conv, beforeSeq, limit)

    suspend fun markRead(conv: String, uptoSeq: Long = 0L): UnreadState =
        wxlike.markRead(conv, uptoSeq)

    suspend fun unread(conv: String): UnreadState = wxlike.unread(conv)

    // ---------------------------------------------------------------- 发送

    suspend fun sendText(conv: String, text: String): SendOutcome =
        wxlike.sendText(conv, text)

    /**
     * 图片发送编排（常量内存分块）：
     * 选图 content:// → 整文件 SHA-256 → mediaUploadBegin → 按服务端 partSize 分片
     * mediaUploadPart（原始字节 + 片摘要）→ mediaUploadComplete 取真实 media_id
     * → sendImage 把 media_id 并入与文本同一条持久 outbox。
     *
     * 任一步失败都抛 [CoreFailure]（WxlikeException 已分类），不返回假 media_id/假回执。
     */
    suspend fun sendImage(conv: String, uri: Uri, text: String = ""): SendOutcome {
        val size = ImageHasher.querySize(appContext, uri)
        if (size <= 0L) {
            throw CoreFailure.Invalid("无法从 content:// 读取图片大小，无法声明 media.upload.begin.size")
        }
        val mime = ImageHasher.queryMime(appContext, uri) ?: "image/jpeg"
        val name = ImageHasher.queryDisplayName(appContext, uri)
        val digest = ImageHasher.sha256(appContext, uri)

        val session = wxlike.mediaUploadBegin(
            purpose = "image", name = name, size = size, mime = mime, digest = digest,
        )
        if (session.uploadId.isEmpty()) {
            throw CoreFailure.Unexpected("media.upload.begin 未返回 upload_id")
        }
        val partSize = ImageHasher.clampChunkSize(session.partSize)

        ImageHasher.readChunks(appContext, uri, partSize) { offset, bytes, chunkSha ->
            // 真实分片上传：WxlikeClient 内部走 PUT /api/v1/uploads/{id}/chunks。
            wxlike.mediaUploadPart(session.uploadId, offset, bytes, chunkSha)
        }

        val completed = wxlike.mediaUploadComplete(session.uploadId, digest)
        if (completed.mediaId.isEmpty()) {
            // 契约明确：不能拿 upload_id 冒充 media_id。
            throw CoreFailure.Unexpected("media.upload.complete 未返回 media_id，拒绝发送图片消息")
        }
        val idempotencyKey = UUID.randomUUID().toString()
        return wxlike.sendImage(conv, completed.mediaId, text, idempotencyKey)
    }

    // ---------------------------------------------------------------- outbox（Rust 持久队列）

    suspend fun outboxStatus(): OutboxSummary = wxlike.outboxStatus()

    suspend fun flushOutbox(): FlushReport = wxlike.flushOutbox()

    suspend fun retryOutbox(taskId: String): OutboxSummary = wxlike.retryOutbox(taskId)

    suspend fun dropOutbox(taskId: String): Boolean = wxlike.dropOutbox(taskId)

    /** CoreHandle FFI 工作队列长度（诊断用，非持久 outbox 条数）。 */
    fun coreHandlePendingJobs(): Long = gateway?.pendingJobCount() ?: 0L

    // ---------------------------------------------------------------- 媒体字节

    suspend fun mediaBlob(mediaId: String, thumb: Boolean = false): FfiMediaBlob =
        wxlike.mediaBlobGet(mediaId, thumb)

    // ---------------------------------------------------------------- 好友 / 资料

    fun directConvId(otherUserId: String): String = wxlike.directConvId(otherUserId)

    suspend fun friends(): List<FfiFriend> = wxlike.friends()

    suspend fun friendRequestsIncoming(): List<FfiFriendRequest> =
        wxlike.friendRequestsIncoming()

    suspend fun friendRequestsOutgoing(): List<FfiFriendRequest> =
        wxlike.friendRequestsOutgoing()

    /** `toUserId` 是服务端 user_id（16 位十六进制），不是登录名。失败原样抛出。 */
    suspend fun createFriendRequest(toUserId: String, message: String = ""): FfiFriendRequest =
        wxlike.friendRequestCreate(toUserId, message)

    suspend fun acceptFriendRequest(reqId: String) = wxlike.friendRequestAccept(reqId)

    suspend fun declineFriendRequest(reqId: String) = wxlike.friendRequestDecline(reqId)

    suspend fun profile(userId: String): FfiProfile = wxlike.profile(userId)

    suspend fun me(): FfiProfile = wxlike.me()

    suspend fun updateProfile(
        name: String? = null,
        avatar: String? = null,
        signature: String? = null,
    ): FfiProfile = wxlike.updateProfile(name, avatar, signature)

    // ---------------------------------------------------------------- 连接

    suspend fun connect(): LiveInfo = wxlike.connect()

    suspend fun disconnect() = wxlike.disconnect()

    suspend fun liveInfo(): LiveInfo = wxlike.liveInfo()

    // ---------------------------------------------------------------- 凭据 / 登录

    suspend fun session(): SessionInfo = wxlike.session()

    suspend fun login(name: String, password: String): SessionInfo = wxlike.login(name, password)

    suspend fun register(name: String, password: String): SessionInfo = wxlike.register(name, password)

    suspend fun logout() = wxlike.logout()

    suspend fun registerPushToken(platform: String, token: String) =
        wxlike.registerPushToken(platform, token)

    // 短信验证码（真实 identity action；服务端未挂载时返回真实 404/405/网络错误，不造假 challenge）。
    suspend fun loginSmsChallenge(phone: String, purpose: String = "login"): FfiSmsChallenge =
        wxlike.identityLoginChallenge(phone, purpose, config.deviceId, defaultCc = "+86")

    suspend fun loginSmsVerify(challengeId: String, code: String): SessionInfo =
        wxlike.identityLoginVerify(
            challengeId = challengeId,
            code = code,
            consentsJson = "[]",
            idempotencyKey = UUID.randomUUID().toString(),
        )

    suspend fun loginSmsResend(challengeId: String, phone: String, purpose: String = "login"): FfiSmsChallenge =
        wxlike.identityLoginResend(challengeId, phone, purpose, config.deviceId, defaultCc = "+86")

    // 扫码登录（发起端：建票 → 轮询 → 兑换；扫码/绑定/批准为另一台已登录设备的动作，也已封装）。
    suspend fun qrCreate(): FfiQrTicket =
        wxlike.qrLoginCreate(config.deviceId, platform = "android", label = "WxLike Android")

    suspend fun qrPoll(qrId: String, verifier: String): FfiQrPoll =
        wxlike.qrLoginPoll(qrId, verifier)

    suspend fun qrExchange(qrId: String, verifier: String): FfiQrExchangeResult =
        wxlike.qrLoginExchange(qrId, verifier, config.deviceId, "android", userAgent = "WxLikeAndroid/0.1")

    suspend fun qrScan(secret: String) = wxlike.qrLoginScan(secret)
    suspend fun qrBind(qrId: String, secret: String, verifier: String) =
        wxlike.qrLoginBind(qrId, secret, verifier, config.deviceId, "android", "WxLike Android")
    suspend fun qrApprove(qrId: String) = wxlike.qrLoginApprove(qrId)
    suspend fun qrReject(qrId: String) = wxlike.qrLoginReject(qrId)

    /** 把 WxlikeClient 的权威 LiveState 映射成 UI 连接枚举。 */
    fun mapLiveState(state: LiveState?): ConnectionState = when (state) {
        LiveState.SIGNED_OUT -> ConnectionState.Unauthorized
        LiveState.OFFLINE -> ConnectionState.Offline
        LiveState.ONLINE -> ConnectionState.Online
        null -> ConnectionState.Unknown
    }
}
