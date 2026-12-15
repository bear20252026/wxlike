package com.wxlike.mobile.data

import android.content.Context
import android.net.Uri
import com.wxlike.mobile.core.ConnectionState
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.CoreGateway
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.core.session.SessionRefreshOutcome
import com.wxlike.mobile.core.session.SessionRefreshTrigger
import com.wxlike.mobile.core.session.SessionRequestRetry
import com.wxlike.mobile.data.chat.toChatConversation
import com.wxlike.mobile.data.chat.toChatHistoryPage
import com.wxlike.mobile.data.chat.toChatSendResult
import com.wxlike.mobile.data.chat.toDomain
import com.wxlike.mobile.data.me.toMeDomainProfile
import com.wxlike.mobile.data.outbox.toOutboxFlushReport
import com.wxlike.mobile.data.outbox.toOutboxSummary
import com.wxlike.mobile.data.money.toFfiTransferDraft
import com.wxlike.mobile.data.money.toMoneyFriend
import com.wxlike.mobile.data.money.toMoneyProfile
import com.wxlike.mobile.data.money.toMoneyRedPacket
import com.wxlike.mobile.data.money.toMoneyRedPacketClaim
import com.wxlike.mobile.data.money.toMoneyRedPacketDetail
import com.wxlike.mobile.data.money.toMoneySession
import com.wxlike.mobile.data.money.toMoneyStatementPage
import com.wxlike.mobile.data.money.toMoneyTransfer
import com.wxlike.mobile.data.money.toMoneyTransferDraft
import com.wxlike.mobile.data.money.toMoneyWalletBalance
import com.wxlike.mobile.data.mapper.toContactFriend
import com.wxlike.mobile.data.mapper.toContactFriendRequest
import com.wxlike.mobile.data.mapper.toContactGroupConversation
import com.wxlike.mobile.data.mapper.toContactProfile
import com.wxlike.mobile.data.mapper.toMeProfile
import com.wxlike.mobile.data.model.ContactFriendRequestDetail
import com.wxlike.mobile.data.model.ContactFriendWithProfile
import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatHistoryPage
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage as ChatMessageDomain
import com.wxlike.mobile.ui.v2.domain.chat.ChatSendResult
import com.wxlike.mobile.ui.v2.domain.me.MeProfile
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxFlushReport
// 与既有 FFI `uniffi.wxlike_ffi.OutboxSummary` 同名，domain 投影用别名，避免污染既有方法签名。
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxSummary as OutboxDomainSummary
import uniffi.wxlike_ffi.ChatMessage
import uniffi.wxlike_ffi.ConversationList
import uniffi.wxlike_ffi.FfiFavoriteResult
import uniffi.wxlike_ffi.FfiForwardResult
import uniffi.wxlike_ffi.FfiFriend
import uniffi.wxlike_ffi.FfiFriendRequest
import uniffi.wxlike_ffi.FfiMediaBlob
import uniffi.wxlike_ffi.FfiProfile
import uniffi.wxlike_ffi.FfiRedPacket
import uniffi.wxlike_ffi.FfiRedPacketClaim
import uniffi.wxlike_ffi.FfiRedPacketDetail
import uniffi.wxlike_ffi.FfiStatementPage
import uniffi.wxlike_ffi.FfiTransfer
import uniffi.wxlike_ffi.FfiTransferDraft
import uniffi.wxlike_ffi.FfiWalletBalance
import uniffi.wxlike_ffi.FfiQrExchangeResult
import uniffi.wxlike_ffi.FfiQrPoll
import uniffi.wxlike_ffi.FfiQrTicket
import uniffi.wxlike_ffi.FfiRecallResult
import uniffi.wxlike_ffi.FfiSmsChallenge
import uniffi.wxlike_ffi.FfiUploadProgress
import uniffi.wxlike_ffi.FlushReport
import uniffi.wxlike_ffi.LiveInfo
import uniffi.wxlike_ffi.LiveState
import uniffi.wxlike_ffi.MessagePage
import uniffi.wxlike_ffi.OutboxState
import uniffi.wxlike_ffi.OutboxSummary
import uniffi.wxlike_ffi.SendOutcome
import uniffi.wxlike_ffi.SessionInfo
import uniffi.wxlike_ffi.UnreadState
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.util.UUID

/**
 * 语音发送的 UI 安全结果。
 *
 * data 层把 FFI [SendOutcome] 投影成不依赖 `uniffi` 的普通模型（架构 D6：只有 data 层
 * 允许 import FFI）；UI 只读取 [success]/[msgId]/[error]，不直接碰 `OutboxState`。
 * 失败不返回假成功：[success]=false 时 [error] 为可展示原因，调用方应停在失败态可重试。
 */
data class VoiceSendResult(
    val success: Boolean,
    val msgId: String,
    val error: String,
)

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

    /**
     * 运行期 401 续期触发器（由 [com.wxlike.mobile.di.AppContainer] 在构造后注入）。
     * 数据层不直接依赖 di 包；未注入时（理论上不会发生，AppContainer 总会注入）续期返回
     * Failed，绝不假装刷新成功。
     */
    @Volatile
    var sessionRefreshTrigger: SessionRefreshTrigger? = null

    /**
     * 运行期 401 → 单飞静默续期 → 重试原请求一次 的纯编排。refresh lambda 在调用时才读
     * [sessionRefreshTrigger]，因此 AppContainer 在 repository 构造后注入也能生效。
     */
    private val requestRetry = SessionRequestRetry(
        refresh = {
            sessionRefreshTrigger?.refreshSessionAfterUnauthorized()
                ?: SessionRefreshOutcome.Failed("会话续期触发器未就绪，无法静默续期")
        },
    )

    /**
     * 幂等读请求的 401 重试包装：首次 Unauthorized 时触发续期，成功后重试一次；
     * 网络瞬时失败保留凭证并抛 [com.wxlike.mobile.core.session.SessionRefreshUnavailableException]，
     * 服务端拒绝则由容器切登录页。写请求（发送/撤回/好友申请等）不走此包装，避免重试产生重复副作用。
     */
    private suspend fun <T> withSessionRetry(block: suspend () -> T): T =
        requestRetry.execute(block)

    // ---------------------------------------------------------------- 会话 / 消息

    suspend fun conversations(): ConversationList =
        withSessionRetry { wxlike.conversations() }

    suspend fun history(conv: String, beforeSeq: Long, limit: Long = 30): MessagePage =
        withSessionRetry { wxlike.history(conv, beforeSeq, limit) }

    suspend fun markRead(conv: String, uptoSeq: Long = 0L): UnreadState =
        wxlike.markRead(conv, uptoSeq)

    suspend fun unread(conv: String): UnreadState =
        withSessionRetry { wxlike.unread(conv) }

    // ---------------------------------------------------------------- 发送

    suspend fun sendText(conv: String, text: String): SendOutcome =
        wxlike.sendText(conv, text)

    /**
     * 图片发送编排（常量内存分块）：
     * 选图 content:// → 整文件 SHA-256 → mediaUploadBegin → 按服务端 partSize 分片
     * mediaUploadPart（原始字节 + 片摘要）→ mediaUploadComplete 取真实 media_id
     * → sendImage 把 media_id 并入与文本同一条持久 outbox。
     *
     * [onProgress] 只回传**服务端分片回执确认过**的 `(uploaded,total)` 字节偏移，
     * 不做本地估算；UI 进度条据此渲染。任一步失败都抛 [CoreFailure]（WxlikeException
     * 已分类），不返回假 media_id/假回执。
     *
     * 幂等键在"上传成功、即将入队发送"时生成一次；发送失败由 outbox 持久化任务，
     * UI 点重试走 [retryOutbox]（复用同一 task_id=幂等键），不会产生第二条消息。
     * 注意：上传阶段（分片）失败时尚无 outbox 任务，需用户重新选图，这是上传层重试，
     * 与发送层幂等重试是两件事。
     */
    suspend fun sendImage(
        conv: String,
        uri: Uri,
        text: String = "",
        onProgress: (uploaded: Long, total: Long) -> Unit = { _, _ -> },
        /** 显式 MIME（分享 cache 文件可由 ShareImagePreparer 传入）；缺省按 URI 查询。 */
        mime: String? = null,
        /**
         * 显式幂等键（分享多图重试时复用同一键，避免重复消息）；缺省每次生成 UUID。
         * 该键同时作为 outbox task_id，失败重试由持久队列复用。
         */
        idempotencyKey: String? = null,
    ): SendOutcome {
        val size = ImageHasher.querySize(appContext, uri)
        if (size <= 0L) {
            throw CoreFailure.Invalid("无法从 content:// 读取图片大小，无法声明 media.upload.begin.size")
        }
        val resolvedMime = mime ?: ImageHasher.queryMime(appContext, uri) ?: "image/jpeg"
        val name = ImageHasher.queryDisplayName(appContext, uri)
        val digest = ImageHasher.sha256(appContext, uri)

        val session = wxlike.mediaUploadBegin(
            purpose = "image", name = name, size = size, mime = resolvedMime, digest = digest,
        )
        if (session.uploadId.isEmpty()) {
            throw CoreFailure.Unexpected("media.upload.begin 未返回 upload_id")
        }
        val partSize = ImageHasher.clampChunkSize(session.partSize)
        onProgress(0L, size)

        ImageHasher.readChunks(appContext, uri, partSize) { offset, bytes, chunkSha ->
            // 真实分片上传：WxlikeClient 内部走 PUT /api/v1/uploads/{id}/chunks。
            val ack = wxlike.mediaUploadPart(session.uploadId, offset, bytes, chunkSha)
            // 以服务端确认偏移为准；回执缺字段时退回本地 offset+bytes.size。
            val uploaded = if (ack.offset > 0L) ack.offset else offset + bytes.size
            onProgress(uploaded.coerceAtMost(size), size)
        }

        val completed = wxlike.mediaUploadComplete(session.uploadId, digest)
        if (completed.mediaId.isEmpty()) {
            // 契约明确：不能拿 upload_id 冒充 media_id。
            throw CoreFailure.Unexpected("media.upload.complete 未返回 media_id，拒绝发送图片消息")
        }
        onProgress(size, size)
        val finalKey = idempotencyKey ?: UUID.randomUUID().toString()
        return wxlike.sendImage(conv, completed.mediaId, text, finalKey)
    }

    /**
     * 语音发送编排（录音产物为本地 M4A/AAC 文件）：
     * 文件 SHA-256 → [WxlikeCore.mediaUploadBeginVoice]（purpose=voice + 时长/波形）
     * → 按服务端 partSize 分片 [WxlikeCore.mediaUploadPart] →
     * [WxlikeCore.mediaUploadCompleteVoice] 取真实 media_id →
     * [WxlikeCore.sendVoice] 并入与文本/图片同一条持久 outbox（复用幂等键）。
     *
     * 不新造发送队列；上传阶段失败尚无 outbox 任务，需用户重录/重试上传，
     * 发送阶段失败由 Rust outbox 持久化并由 pump 退避重试。任一步失败都抛
     * [CoreFailure]，不返回假 media_id/假成功。
     */
    suspend fun sendVoiceFile(
        conv: String,
        audioFile: java.io.File,
        durationMs: Long,
        waveform: List<Int>,
        onProgress: (uploaded: Long, total: Long) -> Unit = { _, _ -> },
        idempotencyKey: String? = null,
    ): VoiceSendResult {
        val size = audioFile.length()
        if (size <= 0L) {
            throw CoreFailure.Invalid("录音文件为空，无法上传语音")
        }
        if (durationMs !in 1..60_000L) {
            throw CoreFailure.Invalid("语音时长必须在 1..60000ms，实际 $durationMs")
        }
        if (waveform.size != 40 || waveform.any { it !in 0..100 }) {
            throw CoreFailure.Invalid("波形必须恰好 40 格 0..100")
        }
        val waveformLong = waveform.map { it.toLong() }
        val digest = sha256Hex(audioFile)
        val mime = "audio/mp4"
        val name = audioFile.name.ifBlank { "voice-${System.currentTimeMillis()}.m4a" }

        val session = wxlike.mediaUploadBeginVoice(
            name = name,
            size = size,
            mime = mime,
            digest = digest,
            durationMs = durationMs,
            waveform = waveformLong,
        )
        if (session.uploadId.isEmpty()) {
            throw CoreFailure.Unexpected("media.upload.begin(voice) 未返回 upload_id")
        }
        val partSize = ImageHasher.clampChunkSize(session.partSize).coerceAtLeast(64 * 1024)
        onProgress(0L, size)

        java.io.FileInputStream(audioFile).use { input ->
            val buf = ByteArray(partSize)
            var offset = 0L
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                val chunk = if (n == buf.size) buf else buf.copyOf(n)
                val chunkSha = sha256Hex(chunk)
                val ack = wxlike.mediaUploadPart(session.uploadId, offset, chunk, chunkSha)
                val uploaded = if (ack.offset > 0L) ack.offset else offset + n
                onProgress(uploaded.coerceAtMost(size), size)
                offset += n.toLong()
            }
        }

        val completed = wxlike.mediaUploadCompleteVoice(
            session.uploadId, digest, durationMs, waveformLong,
        )
        if (completed.mediaId.isEmpty()) {
            throw CoreFailure.Unexpected("media.upload.complete(voice) 未返回 media_id，拒绝发送语音")
        }
        onProgress(size, size)
        val finalKey = idempotencyKey ?: UUID.randomUUID().toString()
        val outcome = wxlike.sendVoice(conv, completed.mediaId, durationMs, waveformLong, finalKey)
        // data 层投影 FFI 状态为 UI 安全结果；FAILED 是真失败（不再自动重试），不得伪装成功。
        return VoiceSendResult(
            success = outcome.state != OutboxState.FAILED,
            msgId = outcome.msgId,
            error = outcome.error,
        )
    }

    /** 文件 SHA-256（hex 小写），用于上传会话声明摘要与分片摘要。 */
    private fun sha256Hex(file: java.io.File): String {
        val md = java.security.MessageDigest.getInstance("SHA-256")
        java.io.FileInputStream(file).use { input ->
            val buf = ByteArray(64 * 1024)
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    /** 字节数组 SHA-256（hex 小写），用于单片摘要。 */
    private fun sha256Hex(bytes: ByteArray): String =
        java.security.MessageDigest.getInstance("SHA-256").digest(bytes)
            .joinToString("") { "%02x".format(it) }

    /** 回复文本消息（quoteOf 为被引消息 id）；幂等键每次发送生成，outbox 重试复用。 */
    suspend fun sendTextReply(conv: String, text: String, quoteOf: String): SendOutcome =
        wxlike.sendTextReply(conv, text, quoteOf, UUID.randomUUID().toString())

    /** 转发消息到目标会话。 */
    suspend fun forwardMessage(
        fromConv: String,
        toConv: String,
        msgId: String,
    ): FfiForwardResult = wxlike.forwardMessage(fromConv, toConv, msgId, UUID.randomUUID().toString())

    /** 撤回本人消息（UI 先确认）。 */
    suspend fun recallMessage(conv: String, msgId: String): FfiRecallResult =
        wxlike.recallMessage(conv, msgId)

    /** 收藏消息快照。 */
    suspend fun favoriteMessage(
        sourceConv: String,
        sourceMsgId: String,
        kind: String,
        text: String,
        mediaId: String,
        sender: String,
        sentAtMs: Long,
        snapshotLabel: String,
    ): FfiFavoriteResult = wxlike.favoriteMessage(
        sourceConv, sourceMsgId, kind, text, mediaId, sender, sentAtMs, snapshotLabel,
    )

    /** 全局搜索；会话内过滤由 UI 按 [ChatMessage.conv] 做（服务端不接受 conv 范围参数）。 */
    suspend fun searchMessages(q: String, limit: Long = 50L): List<ChatMessage> =
        withSessionRetry { wxlike.searchMessages(q, limit) }

    /** 分片上传真实进度（复用 mediaUploadStatus）。 */
    suspend fun mediaUploadProgress(uploadId: String): FfiUploadProgress =
        wxlike.mediaUploadProgress(uploadId)

    // ---------------------------------------------------------------- outbox（Rust 持久队列）

    suspend fun outboxStatus(): OutboxSummary =
        withSessionRetry { wxlike.outboxStatus() }

    suspend fun flushOutbox(): FlushReport = wxlike.flushOutbox()

    suspend fun retryOutbox(taskId: String): OutboxSummary = wxlike.retryOutbox(taskId)

    suspend fun dropOutbox(taskId: String): Boolean = wxlike.dropOutbox(taskId)

    /** CoreHandle FFI 工作队列长度（诊断用，非持久 outbox 条数）。 */
    fun coreHandlePendingJobs(): Long = gateway?.pendingJobCount() ?: 0L

    // ---------------------------------------------------------------- 媒体字节

    suspend fun mediaBlob(mediaId: String, thumb: Boolean = false): FfiMediaBlob =
        withSessionRetry { wxlike.mediaBlobGet(mediaId, thumb) }

    /**
     * 语音气泡专用：只回字节数组，不把 [FfiMediaBlob] 类型泄漏给 UI（架构 D6）。
     * 播放侧把字节写入 cacheDir 后交给 [com.wxlike.mobile.ui.feature.voice.VoicePlayer]。
     */
    suspend fun voiceMediaBytes(mediaId: String): ByteArray =
        withSessionRetry { wxlike.mediaBlobGet(mediaId, false).bytes }

    // region: chat-domain-projections (A-1)
    // 聊天线 domain 投影：UI（chat/ChatPageScreen / ChatsPage / 旧 ChatScreen）经
    // `ui.v2.domain.chat.ChatRepository` 接口消费，不直接碰 FFI。
    // 既有 FFI 方法（conversations/history/sendText/...）签名保持不变，供尚未迁移的
    // ui/chat、ui/conversations、ui/share 等调用方继续使用；A-2/A-3 迁移完成后再收敛旧方法。
    // 后续聊天相关投影一律追加在本 region 内，避免与 A-2/A-3 其他域冲突。

    /** 会话列表 domain 投影（conversations() → List<ChatConversation>）。 */
    suspend fun chatConversations(): List<ChatConversation> =
        conversations().conversations.map { it.toChatConversation() }

    /** 历史消息 domain 投影（history() → ChatHistoryPage）。 */
    suspend fun chatHistory(conv: String, beforeSeq: Long, limit: Long = 30L): ChatHistoryPage =
        history(conv, beforeSeq, limit).toChatHistoryPage()

    /** 上报已读（丢弃 FFI UnreadState 回执；UI 不读）。 */
    suspend fun chatMarkRead(conv: String, uptoSeq: Long = 0L) {
        markRead(conv, uptoSeq)
    }

    /** 发送文本 domain 投影。 */
    suspend fun chatSendText(conv: String, text: String): ChatSendResult =
        sendText(conv, text).toChatSendResult()

    /** 回复文本 domain 投影。 */
    suspend fun chatSendTextReply(conv: String, text: String, quoteOf: String): ChatSendResult =
        sendTextReply(conv, text, quoteOf).toChatSendResult()

    /**
     * 图片发送 domain 投影：复用既有 [sendImage] 的完整分片编排（SHA-256 / 分片 / 幂等键），
     * 仅把 FFI SendOutcome 投影为 [ChatSendResult]；上传阶段失败仍抛 CoreFailure，不造假回执。
     */
    suspend fun chatSendImage(
        conv: String,
        uri: Uri,
        text: String = "",
        onProgress: (uploaded: Long, total: Long) -> Unit = { _, _ -> },
        mime: String? = null,
        idempotencyKey: String? = null,
    ): ChatSendResult =
        sendImage(conv, uri, text, onProgress, mime, idempotencyKey).toChatSendResult()

    /** 转发消息（FFI 回执 UI 不读，返回 Unit）。 */
    suspend fun chatForwardMessage(fromConv: String, toConv: String, msgId: String) {
        forwardMessage(fromConv, toConv, msgId)
    }

    /** 撤回消息（FFI 回执 UI 不读，返回 Unit）。 */
    suspend fun chatRecallMessage(conv: String, msgId: String) {
        recallMessage(conv, msgId)
    }

    /** 收藏消息快照（FFI 回执 UI 不读，返回 Unit）。 */
    suspend fun chatFavoriteMessage(
        sourceConv: String,
        sourceMsgId: String,
        kind: String,
        text: String,
        mediaId: String,
        sender: String,
        sentAtMs: Long,
        snapshotLabel: String,
    ) {
        favoriteMessage(sourceConv, sourceMsgId, kind, text, mediaId, sender, sentAtMs, snapshotLabel)
    }

    /** 全局消息搜索 domain 投影（会话内过滤由 UI 按 conv 做，服务端不接受 conv 范围参数）。 */
    suspend fun chatSearchMessages(q: String, limit: Long = 50L): List<ChatMessageDomain> =
        searchMessages(q, limit).map { it.toDomain() }

    /** 重试持久 outbox 任务（复用同一 task_id=幂等键；回执 UI 不读，返回 Unit）。 */
    suspend fun chatRetryOutbox(taskId: String) {
        retryOutbox(taskId)
    }

    /** 媒体字节（图片气泡等）；[thumb]=true 取缩略图。 */
    suspend fun chatMediaBytes(mediaId: String, thumb: Boolean = false): ByteArray =
        mediaBlob(mediaId, thumb).bytes
    // endregion

    // ---------------------------------------------------------------- 好友 / 资料

    fun directConvId(otherUserId: String): String = wxlike.directConvId(otherUserId)

    suspend fun friends(): List<FfiFriend> =
        withSessionRetry { wxlike.friends() }

    suspend fun friendRequestsIncoming(): List<FfiFriendRequest> =
        withSessionRetry { wxlike.friendRequestsIncoming() }

    suspend fun friendRequestsOutgoing(): List<FfiFriendRequest> =
        withSessionRetry { wxlike.friendRequestsOutgoing() }

    /** `toUserId` 是服务端 user_id（16 位十六进制），不是登录名。失败原样抛出。 */
    suspend fun createFriendRequest(toUserId: String, message: String = ""): FfiFriendRequest =
        wxlike.friendRequestCreate(toUserId, message)

    suspend fun acceptFriendRequest(reqId: String) = wxlike.friendRequestAccept(reqId)

    suspend fun declineFriendRequest(reqId: String) = wxlike.friendRequestDecline(reqId)

    suspend fun profile(userId: String): FfiProfile =
        withSessionRetry { wxlike.profile(userId) }

    suspend fun me(): FfiProfile = withSessionRetry { wxlike.me() }

    /**
     * 「我」页头部投影（D6：UI 不直接碰 FFI）：me() → [com.wxlike.mobile.data.model.MeProfileUiModel]。
     * FfiProfile 无 wxId，投影 wxId 恒空，UI 不伪造微信号；失败原样抛出由页面落 Failed 态。
     */
    suspend fun meProfile(): com.wxlike.mobile.data.model.MeProfileUiModel =
        me().toMeProfile()

    // ---------------------------------------------------------------- 通讯录 UiModel 投影（D6：UI 不直接碰 FFI）

    /** 通讯录好友列表（friends() 已 JOIN 昵称/头像/性别/地区），映射为 UiModel。 */
    suspend fun contactFriends(): List<com.wxlike.mobile.data.model.ContactFriend> =
        friends().map { it.toContactFriend() }

    /**
     * 新的朋友时间线：合并 incoming/outgoing，并用 profile 富化对方展示名（best-effort）。
     * 资料读取失败不伪造姓名，回退对方 user_id。
     */
    suspend fun contactFriendRequests(): List<com.wxlike.mobile.data.model.ContactFriendRequest> {
        suspend fun nameOf(uid: String): String =
            runCatching { profile(uid).name }.getOrNull()?.takeIf { it.isNotBlank() }.orEmpty()
        val incoming = friendRequestsIncoming().map { req ->
            req.toContactFriendRequest(incoming = true, displayName = nameOf(req.fromUid))
        }
        val outgoing = friendRequestsOutgoing().map { req ->
            req.toContactFriendRequest(incoming = false, displayName = nameOf(req.toUid))
        }
        return incoming + outgoing
    }

    /** 会话列表投影为群聊候选；群判定（kind/members）在纯逻辑层完成。 */
    suspend fun contactGroupConversations(): List<com.wxlike.mobile.data.model.ContactGroupConversation> =
        conversations().conversations.map { it.toContactGroupConversation() }

    /** 好友资料投影（profile()）；FfiProfile 无 wxId，UI 不展示伪造的微信号。 */
    suspend fun contactProfile(userId: String): com.wxlike.mobile.data.model.ContactProfile =
        profile(userId).toContactProfile()

    // region: contacts-pagesa-projections (A-1)
    // 旧聊天合集内遗留的通讯录 / 好友资料 / 新的朋友页已在 B-1 删除（活路由在 ui/v2/pages/contacts/**）
    // 仍直接使用 FfiFriend/FfiFriendRequest/FfiProfile；本 region 仅新增投影把它们收敛到
    // data.model.*，不动既有 contactFriends/contactFriendRequests/contactProfile 签名。
    // A-2 通讯录域迁移时可把这些方法并入正式 contacts region。

    /**
     * 旧通讯录页：好友列表 + 逐个 profile 富化（best-effort）。
     * profile 读取失败时为 null，UI 据此显示「资料读取失败 · friendId」，与旧通讯录页行为一致。
     */
    suspend fun contactFriendsWithProfiles(): List<ContactFriendWithProfile> =
        friends().map { friend ->
            val profile = runCatching { profile(friend.friendId).toContactProfile() }.getOrNull()
            ContactFriendWithProfile(friend.toContactFriend(), profile)
        }

    /** 旧「新的朋友」收到的申请 + 对方 profile 富化（保留 fromUid/toUid 供搜索匹配）。 */
    suspend fun contactIncomingRequestsWithProfiles(): List<ContactFriendRequestDetail> =
        friendRequestsIncoming().map { req ->
            val profile = runCatching { profile(req.fromUid).toContactProfile() }.getOrNull()
            ContactFriendRequestDetail(
                id = req.id,
                fromUid = req.fromUid,
                toUid = req.toUid,
                message = req.message,
                status = req.status,
                createdAtMs = req.createdAt,
                incoming = true,
                profile = profile,
            )
        }

    /** 旧「新的朋友」我发出的申请 + 对方 profile 富化。 */
    suspend fun contactOutgoingRequestsWithProfiles(): List<ContactFriendRequestDetail> =
        friendRequestsOutgoing().map { req ->
            val profile = runCatching { profile(req.toUid).toContactProfile() }.getOrNull()
            ContactFriendRequestDetail(
                id = req.id,
                fromUid = req.fromUid,
                toUid = req.toUid,
                message = req.message,
                status = req.status,
                createdAtMs = req.createdAt,
                incoming = false,
                profile = profile,
            )
        }
    // endregion

    suspend fun updateProfile(
        name: String? = null,
        avatar: String? = null,
        signature: String? = null,
    ): FfiProfile = wxlike.updateProfile(name, avatar, signature)

    // ---------------------------------------------------------------- 连接

    suspend fun connect(): LiveInfo = wxlike.connect()

    suspend fun disconnect() = wxlike.disconnect()

    suspend fun liveInfo(): LiveInfo = withSessionRetry { wxlike.liveInfo() }

    // ---------------------------------------------------------------- 凭据 / 登录

    suspend fun session(): SessionInfo = withSessionRetry { wxlike.session() }

    /** 登录首跳 refresh_token（Rust meta）；短信/密码登录成功后读取，供壳侧加密落盘。 */
    suspend fun sessionRefreshToken(): String? = wxlike.sessionRefreshToken()

    /** 登录首跳 access 过期时间（Rust meta `expires_at`，毫秒时间戳）；服务端未回传返回 null。 */
    suspend fun sessionExpiresAt(): Long? = wxlike.sessionExpiresAt()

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

    // ---------------------------------------------------------------- 资金（commerce）
    // 金额全程字符串最小单位（分）；失败抛 CoreFailure.Commerce（code 可分支）。

    suspend fun walletBalance(): FfiWalletBalance = wxlike.walletBalance()

    suspend fun walletStatement(before: String, limit: Long = 20L): FfiStatementPage =
        wxlike.walletStatement(before, limit)

    suspend fun transferPrepare(
        toUserId: String, amountCents: String, note: String,
    ): FfiTransferDraft = wxlike.transferPrepare(toUserId, amountCents, note)

    suspend fun transferCreate(
        draft: FfiTransferDraft, confirmationToken: String, idempotencyKey: String,
    ): FfiTransfer = wxlike.transferCreate(draft, confirmationToken, idempotencyKey)

    suspend fun transferAccept(id: String): FfiTransfer = wxlike.transferAccept(id)

    suspend fun transferReject(id: String): FfiTransfer = wxlike.transferReject(id)

    suspend fun transferGet(id: String): FfiTransfer = wxlike.transferGet(id)

    suspend fun redPacketCreate(
        convId: String, amountCents: String, count: Long, blessing: String, coverId: String,
    ): FfiRedPacket = wxlike.redPacketCreate(convId, amountCents, count, blessing, coverId)

    suspend fun redPacketGet(id: String): FfiRedPacketDetail = wxlike.redPacketGet(id)

    suspend fun redPacketClaim(id: String): FfiRedPacketClaim = wxlike.redPacketClaim(id)

    // region: money-domain-projections (A-3)
    // 钱包/转账/红包线 domain 投影：TransferFlowPage / RedPacketFlowPage / WalletPage /
    // MoneyCards 经 `ui.v2.domain.money.MoneyRepository` 接口消费，不直接碰 FFI。
    // 既有 walletBalance/walletStatement/transferPrepare/transferCreate/transferGet/
    // transferAccept/transferReject/redPacketCreate/redPacketGet/redPacketClaim 方法签名保持不变，
    // 供尚未迁移的调用方继续使用；本 region 仅追加 A-3 投影，不修改任何既有方法。
    // 后续 money 域投影一律追加在本 region 内，避免与 A-2/B-2/C-3 其他域冲突。
    // 说明：domain 模型在本 region 内用全限定名引用；mapper 扩展函数在文件顶部增量 import
    // （com.wxlike.mobile.data.money.*），FFI↔domain 映射集中在 data/money/MoneyMappers.kt。

    /** 当前会话 domain 投影（session() → MoneySession，供发送方客户端判定）。 */
    suspend fun moneySession(): com.wxlike.mobile.ui.v2.domain.money.MoneySession =
        session().toMoneySession()

    /** 好友列表 domain 投影（friends() → List<MoneyFriend>，仅收款人选择器所需字段）。 */
    suspend fun moneyFriends(): List<com.wxlike.mobile.ui.v2.domain.money.MoneyFriend> =
        friends().map { it.toMoneyFriend() }

    /** 收款人资料 domain 投影（profile() → MoneyProfile）。 */
    suspend fun moneyProfile(userId: String): com.wxlike.mobile.ui.v2.domain.money.MoneyProfile =
        profile(userId).toMoneyProfile()

    /** 钱包余额 domain 投影（walletBalance() → MoneyWalletBalance，金额解析为 Long 分）。 */
    suspend fun moneyWalletBalance(): com.wxlike.mobile.ui.v2.domain.money.MoneyWalletBalance =
        walletBalance().toMoneyWalletBalance()

    /** 账单流水分页 domain 投影（walletStatement() → MoneyStatementPage）。 */
    suspend fun moneyWalletStatement(
        before: String,
        limit: Long = 20L,
    ): com.wxlike.mobile.ui.v2.domain.money.MoneyStatementPage =
        walletStatement(before, limit).toMoneyStatementPage()

    /** 转账准备 domain 投影（金额 Long 分 → FFI 字符串分；返回带确认令牌的草稿）。 */
    suspend fun moneyTransferPrepare(
        toUserId: String,
        amountCents: Long,
        note: String,
    ): com.wxlike.mobile.ui.v2.domain.money.MoneyTransferDraft =
        transferPrepare(toUserId, amountCents.toString(), note).toMoneyTransferDraft()

    /**
     * 转账创建 domain 投影：把 domain 草稿全字段重建为 FFI 草稿原样回传（确认令牌 HMAC 绑定
     * sender/payee/amount/memo/nonce/expires_at），回执投影为 MoneyTransfer；失败原样抛出，不造假成功。
     */
    suspend fun moneyTransferCreate(
        draft: com.wxlike.mobile.ui.v2.domain.money.MoneyTransferDraft,
        confirmationToken: String,
        idempotencyKey: String,
    ): com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer =
        transferCreate(
            draft.toFfiTransferDraft(),
            confirmationToken,
            idempotencyKey,
        ).toMoneyTransfer()

    /** 转账单查询 domain 投影。 */
    suspend fun moneyTransferGet(transferId: String): com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer =
        transferGet(transferId).toMoneyTransfer()

    /** 收款人确认收款 domain 投影（服务端权威鉴权；仅 pending 态由 UI 暴露入口）。 */
    suspend fun moneyTransferAccept(transferId: String): com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer =
        transferAccept(transferId).toMoneyTransfer()

    /** 收款人拒绝转账 domain 投影。 */
    suspend fun moneyTransferReject(transferId: String): com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer =
        transferReject(transferId).toMoneyTransfer()

    /** 发红包 domain 投影（金额 Long 分 → FFI 字符串分；count 固定 1；coverId 仅透传）。 */
    suspend fun moneyRedPacketCreate(
        convId: String,
        amountCents: Long,
        count: Long,
        blessing: String,
        coverId: String,
    ): com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacket =
        redPacketCreate(convId, amountCents.toString(), count, blessing, coverId).toMoneyRedPacket()

    /** 红包详情 domain 投影（红包单 + 领取明细）。 */
    suspend fun moneyRedPacketGet(packetId: String): com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketDetail =
        redPacketGet(packetId).toMoneyRedPacketDetail()

    /** 领取红包 domain 投影（领取金额只取服务端回执，客户端不预算）。 */
    suspend fun moneyRedPacketClaim(packetId: String): com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketClaim =
        redPacketClaim(packetId).toMoneyRedPacketClaim()
    // endregion

    /** 把 WxlikeClient 的权威 LiveState 映射成 UI 连接枚举。 */
    fun mapLiveState(state: LiveState?): ConnectionState = when (state) {
        LiveState.SIGNED_OUT -> ConnectionState.Unauthorized
        LiveState.OFFLINE -> ConnectionState.Offline
        LiveState.ONLINE -> ConnectionState.Online
        null -> ConnectionState.Unknown
    }

    // region: me-projections (A-2)
    // 「我」页 / 资料编辑域 domain 投影：MePage / ProfileEditPage 经
    // `ui.v2.domain.me.MeRepository` 接口消费，不直接碰 FFI。
    // 既有 me()/meProfile()/updateProfile() 签名保持不变（ui/v2/pages/profile/MeHomeScreen
    // 等仍在使用 data.model.MeProfileUiModel）；本 region 仅追加 A-2 投影，不修改任何既有方法。
    // 后续 me 域投影一律追加在本 region 内，避免与 A-3/B-2/C-3 其他域冲突。

    /** 「我」页/资料编辑：当前登录资料 domain 投影（me() → MeProfile）。 */
    suspend fun meDomainProfile(): MeProfile = me().toMeDomainProfile()

    /**
     * 资料编辑保存 domain 投影（仅 name/signature；头像上传未接，avatar 显式传 null 不提交）。
     * 复用既有 [updateProfile] 的 FFI 编排，仅把回执 FfiProfile 投影为 [MeProfile]。
     */
    suspend fun meUpdateProfile(name: String? = null, signature: String? = null): MeProfile =
        updateProfile(name = name, avatar = null, signature = signature).toMeDomainProfile()
    // endregion

    // region: outbox-projections (A-2)
    // 发件箱面板 domain 投影：ui/components/OutboxPanel 经
    // `ui.v2.domain.outbox.OutboxRepository` 接口消费，不直接碰 FFI。
    // 既有 outboxStatus/flushOutbox/retryOutbox/dropOutbox/coreHandlePendingJobs 签名保持不变，
    // 供尚未迁移的 ui/conversations（C-3）等调用方继续使用；本 region 仅追加 A-2 投影。
    // 后续 outbox 域投影一律追加在本 region 内。

    /** 发件箱状态 domain 投影（outboxStatus() → domain OutboxSummary）。 */
    suspend fun outboxDomainStatus(): OutboxDomainSummary = outboxStatus().toOutboxSummary()

    /** 立即补发 domain 投影（flushOutbox() → OutboxFlushReport）。 */
    suspend fun outboxDomainFlush(): OutboxFlushReport = flushOutbox().toOutboxFlushReport()

    /** 重试单条持久 outbox 任务，返回最新汇总 domain 投影（复用同一 task_id=幂等键）。 */
    suspend fun outboxDomainRetry(taskId: String): OutboxDomainSummary =
        retryOutbox(taskId).toOutboxSummary()

    /** 丢弃单条持久 outbox 任务（FFI 回执 Boolean 原样返回）。 */
    suspend fun outboxDomainDrop(taskId: String): Boolean = dropOutbox(taskId)

    /** CoreHandle 工作队列长度（诊断用，非持久 outbox 条数）；与既有 coreHandlePendingJobs 同源。 */
    fun outboxDomainCoreHandlePendingJobs(): Long = coreHandlePendingJobs()
    // endregion
}
