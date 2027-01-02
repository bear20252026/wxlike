package com.wxlike.mobile.data

import android.content.Context
import android.net.Uri
import com.wxlike.mobile.core.ConnectionState
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.core.session.SessionRefreshTrigger
import com.wxlike.mobile.core.session.SessionRequestRetry
import com.wxlike.mobile.data.account.AccountRepository
import com.wxlike.mobile.data.chat.ChatRepository
import com.wxlike.mobile.data.chat.toChatConversation
import com.wxlike.mobile.data.chat.toChatHistoryPage
import com.wxlike.mobile.data.chat.toChatSendResult
import com.wxlike.mobile.data.chat.toDomain
import com.wxlike.mobile.data.contact.ContactsRepository
import com.wxlike.mobile.data.me.toMeDomainProfile
import com.wxlike.mobile.data.media.MediaRepository
import com.wxlike.mobile.data.money.WalletRepository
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
import com.wxlike.mobile.data.model.ContactGroupConversation
import com.wxlike.mobile.data.model.ContactProfile
import com.wxlike.mobile.data.model.MeProfileUiModel
import com.wxlike.mobile.data.outbox.toOutboxFlushReport
import com.wxlike.mobile.data.outbox.toOutboxSummary
import com.wxlike.mobile.data.session.SessionExecutor
import com.wxlike.mobile.ui.v2.domain.chat.ChatConversation
import com.wxlike.mobile.ui.v2.domain.chat.ChatHistoryPage
import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage as ChatMessageDomain
import com.wxlike.mobile.ui.v2.domain.chat.ChatSendResult
import com.wxlike.mobile.ui.v2.domain.me.MeProfile
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxFlushReport
// 与既有 FFI `uniffi.wxlike_ffi.OutboxSummary` 同名，domain 投影用别名，避免污染既有方法签名。
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxSummary as OutboxDomainSummary
import com.wxlike.mobile.ui.v2.domain.money.MoneyFriend
import com.wxlike.mobile.ui.v2.domain.money.MoneyProfile
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacket
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketClaim
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketDetail
import com.wxlike.mobile.ui.v2.domain.money.MoneySession
import com.wxlike.mobile.ui.v2.domain.money.MoneyStatementPage
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransferDraft
import com.wxlike.mobile.ui.v2.domain.money.MoneyWalletBalance
import uniffi.wxlike_ffi.ChatMessage
import uniffi.wxlike_ffi.ConversationList
import uniffi.wxlike_ffi.FfiFavoriteResult
import uniffi.wxlike_ffi.FfiForwardResult
import uniffi.wxlike_ffi.FfiFriend
import uniffi.wxlike_ffi.FfiFriendRequest
import uniffi.wxlike_ffi.FfiGroupCreated
import uniffi.wxlike_ffi.FfiGroupInfo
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
import kotlinx.coroutines.flow.StateFlow
import java.util.UUID

/**
 * 面向 UI 的数据仓库（薄门面，issue #528 Batch C2）。
 *
 * 动作全部走 [WxlikeCore]（WxlikeClient 类型化 FFI，真实 HTTP/outbox/缓存），它是 Android 壳
 * 唯一的 Rust 内核与 SQLite（issue #528 Batch C 单核收敛）；不再持有 CoreHandle/CoreGateway 第二内核。
 *
 * C2 起按业务域拆为 [ChatRepository] / [ContactsRepository] / [MediaRepository] /
 * [WalletRepository] / [AccountRepository]，本类保留全部既有 public 方法签名作为薄委托门面，
 * 使 6 个 ui/v2/data adapter 与约 20 个 UI 调用点零改动。401 续期重试由构造注入的
 * [SessionExecutor] 统一承担（构造函数直接注入 [SessionRefreshTrigger] 端口），
 * 不再有构造后回填的 `@Volatile var sessionRefreshTrigger`。
 *
 * 不维护第二套发送队列：发送状态/outbox 真相都在 Rust WxlikeClient 的持久队列里，
 * 重启后由 Rust 恢复，Kotlin 侧只读取 [OutboxSummary]/[SendOutcome]。
 */
class CoreRepository(
    private val wxlike: WxlikeCore,
    private val config: ServerConfig,
    private val appContext: Context,
    sessionExecutor: SessionExecutor,
) {
    /** WxlikeClient 权威连接态（LiveState 枚举）。 */
    val liveState: StateFlow<LiveState?> = wxlike.liveState

    private val chat = ChatRepository(wxlike, sessionExecutor)
    private val contacts = ContactsRepository(wxlike, sessionExecutor)
    private val media = MediaRepository(wxlike, appContext, sessionExecutor)
    private val wallet = WalletRepository(wxlike, sessionExecutor)
    private val account = AccountRepository(wxlike, config, sessionExecutor)

    // ---------------------------------------------------------------- 会话 / 消息

    suspend fun conversations(): ConversationList = chat.conversations()

    suspend fun history(conv: String, beforeSeq: Long, limit: Long = 30): MessagePage =
        chat.history(conv, beforeSeq, limit)

    suspend fun markRead(conv: String, uptoSeq: Long = 0L): UnreadState =
        chat.markRead(conv, uptoSeq)

    suspend fun unread(conv: String): UnreadState = chat.unread(conv)

    // ---------------------------------------------------------------- 发送

    suspend fun sendText(conv: String, text: String): SendOutcome = chat.sendText(conv, text)

    suspend fun sendImage(
        conv: String,
        uri: Uri,
        text: String = "",
        onProgress: (uploaded: Long, total: Long) -> Unit = { _, _ -> },
        mime: String? = null,
        idempotencyKey: String? = null,
    ): SendOutcome = media.sendImage(conv, uri, text, onProgress, mime, idempotencyKey)

    suspend fun sendVoiceFile(
        conv: String,
        audioFile: java.io.File,
        durationMs: Long,
        waveform: List<Int>,
        onProgress: (uploaded: Long, total: Long) -> Unit = { _, _ -> },
        idempotencyKey: String? = null,
    ): VoiceSendResult = media.sendVoiceFile(conv, audioFile, durationMs, waveform, onProgress, idempotencyKey)

    suspend fun sendTextReply(conv: String, text: String, quoteOf: String): SendOutcome =
        chat.sendTextReply(conv, text, quoteOf)

    suspend fun forwardMessage(
        fromConv: String,
        toConv: String,
        msgId: String,
    ): FfiForwardResult = chat.forwardMessage(fromConv, toConv, msgId)

    suspend fun recallMessage(conv: String, msgId: String): FfiRecallResult =
        chat.recallMessage(conv, msgId)

    suspend fun favoriteMessage(
        sourceConv: String,
        sourceMsgId: String,
        kind: String,
        text: String,
        mediaId: String,
        sender: String,
        sentAtMs: Long,
        snapshotLabel: String,
    ): FfiFavoriteResult = chat.favoriteMessage(
        sourceConv, sourceMsgId, kind, text, mediaId, sender, sentAtMs, snapshotLabel,
    )

    suspend fun searchMessages(q: String, limit: Long = 50L): List<ChatMessage> =
        chat.searchMessages(q, limit)

    suspend fun mediaUploadProgress(uploadId: String): FfiUploadProgress =
        media.mediaUploadProgress(uploadId)

    // ---------------------------------------------------------------- outbox（Rust 持久队列）

    suspend fun outboxStatus(): OutboxSummary = account.outboxStatus()

    suspend fun flushOutbox(): FlushReport = account.flushOutbox()

    suspend fun retryOutbox(taskId: String): OutboxSummary = account.retryOutbox(taskId)

    suspend fun dropOutbox(taskId: String): Boolean = account.dropOutbox(taskId)

    // ---------------------------------------------------------------- 媒体字节

    suspend fun mediaBlob(mediaId: String, thumb: Boolean = false): FfiMediaBlob =
        media.mediaBlob(mediaId, thumb)

    suspend fun voiceMediaBytes(mediaId: String): ByteArray = media.voiceMediaBytes(mediaId)

    // region: chat-domain-projections (A-1)

    suspend fun chatConversations(): List<ChatConversation> = chat.chatConversations()

    suspend fun chatHistory(conv: String, beforeSeq: Long, limit: Long = 30L): ChatHistoryPage =
        chat.chatHistory(conv, beforeSeq, limit)

    suspend fun chatMarkRead(conv: String, uptoSeq: Long = 0L) = chat.chatMarkRead(conv, uptoSeq)

    suspend fun chatSendText(conv: String, text: String): ChatSendResult =
        chat.chatSendText(conv, text)

    suspend fun chatSendTextReply(conv: String, text: String, quoteOf: String): ChatSendResult =
        chat.chatSendTextReply(conv, text, quoteOf)

    /** 图片发送 domain 投影：复用 MediaRepository 的完整分片编排，仅把 SendOutcome 投影为 ChatSendResult。 */
    suspend fun chatSendImage(
        conv: String,
        uri: Uri,
        text: String = "",
        onProgress: (uploaded: Long, total: Long) -> Unit = { _, _ -> },
        mime: String? = null,
        idempotencyKey: String? = null,
    ): ChatSendResult =
        media.sendImage(conv, uri, text, onProgress, mime, idempotencyKey).toChatSendResult()

    suspend fun chatForwardMessage(fromConv: String, toConv: String, msgId: String) =
        chat.chatForwardMessage(fromConv, toConv, msgId)

    suspend fun chatRecallMessage(conv: String, msgId: String) =
        chat.chatRecallMessage(conv, msgId)

    suspend fun chatFavoriteMessage(
        sourceConv: String,
        sourceMsgId: String,
        kind: String,
        text: String,
        mediaId: String,
        sender: String,
        sentAtMs: Long,
        snapshotLabel: String,
    ) = chat.chatFavoriteMessage(sourceConv, sourceMsgId, kind, text, mediaId, sender, sentAtMs, snapshotLabel)

    suspend fun chatSearchMessages(q: String, limit: Long = 50L): List<ChatMessageDomain> =
        chat.chatSearchMessages(q, limit)

    /** 重试持久 outbox 任务（outbox 属 Account 域；回执 UI 不读，返回 Unit）。 */
    suspend fun chatRetryOutbox(taskId: String) {
        account.retryOutbox(taskId)
    }

    suspend fun chatMediaBytes(mediaId: String, thumb: Boolean = false): ByteArray =
        media.mediaBlob(mediaId, thumb).bytes
    // endregion

    // ---------------------------------------------------------------- 好友 / 资料

    fun directConvId(otherUserId: String): String = contacts.directConvId(otherUserId)

    suspend fun friends(): List<FfiFriend> = contacts.friends()

    suspend fun friendRequestsIncoming(): List<FfiFriendRequest> = contacts.friendRequestsIncoming()

    suspend fun friendRequestsOutgoing(): List<FfiFriendRequest> = contacts.friendRequestsOutgoing()

    suspend fun createFriendRequest(toUserId: String, message: String = ""): FfiFriendRequest =
        contacts.createFriendRequest(toUserId, message)

    suspend fun acceptFriendRequest(reqId: String) = contacts.acceptFriendRequest(reqId)

    suspend fun declineFriendRequest(reqId: String) = contacts.declineFriendRequest(reqId)

    suspend fun profile(userId: String): FfiProfile = contacts.profile(userId)

    suspend fun me(): FfiProfile = account.me()

    suspend fun meProfile(): MeProfileUiModel = account.meProfile()

    // ---------------------------------------------------------------- 通讯录 UiModel 投影（D6）

    suspend fun contactFriends(): List<com.wxlike.mobile.data.model.ContactFriend> =
        contacts.contactFriends()

    suspend fun contactFriendRequests(): List<com.wxlike.mobile.data.model.ContactFriendRequest> =
        contacts.contactFriendRequests()

    /** 会话列表投影为群聊候选；群判定（kind/members）在纯逻辑层完成。 */
    suspend fun contactGroupConversations(): List<ContactGroupConversation> =
        chat.conversations().conversations.map { it.toContactGroupConversation() }

    // ---------------------------------------------------------------- 群管理写操作

    suspend fun createGroup(
        name: String,
        memberIds: List<String>,
        idempotencyKey: String = UUID.randomUUID().toString(),
    ): FfiGroupCreated = contacts.createGroup(name, memberIds, idempotencyKey)

    suspend fun renameGroup(groupId: String, name: String): FfiGroupInfo =
        contacts.renameGroup(groupId, name)

    suspend fun groupInfo(groupId: String): FfiGroupInfo = contacts.groupInfo(groupId)

    suspend fun contactProfile(userId: String): ContactProfile = contacts.contactProfile(userId)

    // region: contacts-pagesa-projections (A-1)

    suspend fun contactFriendsWithProfiles(): List<ContactFriendWithProfile> =
        contacts.contactFriendsWithProfiles()

    suspend fun contactIncomingRequestsWithProfiles(): List<ContactFriendRequestDetail> =
        contacts.contactIncomingRequestsWithProfiles()

    suspend fun contactOutgoingRequestsWithProfiles(): List<ContactFriendRequestDetail> =
        contacts.contactOutgoingRequestsWithProfiles()
    // endregion

    suspend fun updateProfile(
        name: String? = null,
        avatar: String? = null,
        signature: String? = null,
    ): FfiProfile = account.updateProfile(name, avatar, signature)

    // ---------------------------------------------------------------- 连接

    suspend fun connect(): LiveInfo = account.connect()

    suspend fun disconnect() = account.disconnect()

    suspend fun liveInfo(): LiveInfo = account.liveInfo()

    // ---------------------------------------------------------------- 凭据 / 登录

    suspend fun session(): SessionInfo = account.session()

    suspend fun sessionRefreshToken(): String? = account.sessionRefreshToken()

    suspend fun sessionExpiresAt(): Long? = account.sessionExpiresAt()

    suspend fun login(name: String, password: String): SessionInfo = account.login(name, password)

    suspend fun register(name: String, password: String): SessionInfo = account.register(name, password)

    suspend fun logout() = account.logout()

    suspend fun registerPushToken(platform: String, token: String) =
        account.registerPushToken(platform, token)

    suspend fun loginSmsChallenge(phone: String, purpose: String = "login"): FfiSmsChallenge =
        account.loginSmsChallenge(phone, purpose)

    suspend fun loginSmsVerify(challengeId: String, code: String): SessionInfo =
        account.loginSmsVerify(challengeId, code)

    suspend fun loginSmsResend(challengeId: String, phone: String, purpose: String = "login"): FfiSmsChallenge =
        account.loginSmsResend(challengeId, phone, purpose)

    suspend fun qrCreate(): FfiQrTicket = account.qrCreate()

    suspend fun qrPoll(qrId: String, verifier: String): FfiQrPoll = account.qrPoll(qrId, verifier)

    suspend fun qrExchange(qrId: String, verifier: String): FfiQrExchangeResult =
        account.qrExchange(qrId, verifier)

    suspend fun qrScan(secret: String) = account.qrScan(secret)

    suspend fun qrBind(qrId: String, secret: String, verifier: String) =
        account.qrBind(qrId, secret, verifier)

    suspend fun qrApprove(qrId: String) = account.qrApprove(qrId)

    suspend fun qrReject(qrId: String) = account.qrReject(qrId)

    // ---------------------------------------------------------------- 资金（commerce）

    suspend fun walletBalance(): FfiWalletBalance = wallet.walletBalance()

    suspend fun walletStatement(before: String, limit: Long = 20L): FfiStatementPage =
        wallet.walletStatement(before, limit)

    suspend fun transferPrepare(
        toUserId: String,
        amountCents: String,
        note: String,
    ): FfiTransferDraft = wallet.transferPrepare(toUserId, amountCents, note)

    suspend fun transferCreate(
        draft: FfiTransferDraft,
        confirmationToken: String,
        idempotencyKey: String,
    ): FfiTransfer = wallet.transferCreate(draft, confirmationToken, idempotencyKey)

    suspend fun transferAccept(id: String): FfiTransfer = wallet.transferAccept(id)

    suspend fun transferReject(id: String): FfiTransfer = wallet.transferReject(id)

    suspend fun transferGet(id: String): FfiTransfer = wallet.transferGet(id)

    suspend fun redPacketCreate(
        convId: String,
        amountCents: String,
        count: Long,
        blessing: String,
        coverId: String,
    ): FfiRedPacket = wallet.redPacketCreate(convId, amountCents, count, blessing, coverId)

    suspend fun redPacketGet(id: String): FfiRedPacketDetail = wallet.redPacketGet(id)

    suspend fun redPacketClaim(id: String): FfiRedPacketClaim = wallet.redPacketClaim(id)

    // region: money-domain-projections (A-3)

    /** 当前会话 domain 投影（session() → MoneySession，供发送方客户端判定）。 */
    suspend fun moneySession(): MoneySession = account.session().toMoneySession()

    /** 好友列表 domain 投影（friends() → List<MoneyFriend>，仅收款人选择器所需字段）。 */
    suspend fun moneyFriends(): List<MoneyFriend> =
        contacts.friends().map { it.toMoneyFriend() }

    /** 收款人资料 domain 投影（profile() → MoneyProfile）。 */
    suspend fun moneyProfile(userId: String): MoneyProfile =
        contacts.profile(userId).toMoneyProfile()

    suspend fun moneyWalletBalance(): MoneyWalletBalance = wallet.moneyWalletBalance()

    suspend fun moneyWalletStatement(
        before: String,
        limit: Long = 20L,
    ): MoneyStatementPage = wallet.moneyWalletStatement(before, limit)

    suspend fun moneyTransferPrepare(
        toUserId: String,
        amountCents: Long,
        note: String,
    ): MoneyTransferDraft = wallet.moneyTransferPrepare(toUserId, amountCents, note)

    suspend fun moneyTransferCreate(
        draft: MoneyTransferDraft,
        confirmationToken: String,
        idempotencyKey: String,
    ): MoneyTransfer = wallet.moneyTransferCreate(draft, confirmationToken, idempotencyKey)

    suspend fun moneyTransferGet(transferId: String): MoneyTransfer =
        wallet.moneyTransferGet(transferId)

    suspend fun moneyTransferAccept(transferId: String): MoneyTransfer =
        wallet.moneyTransferAccept(transferId)

    suspend fun moneyTransferReject(transferId: String): MoneyTransfer =
        wallet.moneyTransferReject(transferId)

    suspend fun moneyRedPacketCreate(
        convId: String,
        amountCents: Long,
        count: Long,
        blessing: String,
        coverId: String,
    ): MoneyRedPacket = wallet.moneyRedPacketCreate(convId, amountCents, count, blessing, coverId)

    suspend fun moneyRedPacketGet(packetId: String): MoneyRedPacketDetail =
        wallet.moneyRedPacketGet(packetId)

    suspend fun moneyRedPacketClaim(packetId: String): MoneyRedPacketClaim =
        wallet.moneyRedPacketClaim(packetId)
    // endregion

    /** 把 WxlikeClient 的权威 LiveState 映射成 UI 连接枚举。 */
    fun mapLiveState(state: LiveState?): ConnectionState = when (state) {
        LiveState.SIGNED_OUT -> ConnectionState.Unauthorized
        LiveState.OFFLINE -> ConnectionState.Offline
        LiveState.ONLINE -> ConnectionState.Online
        null -> ConnectionState.Unknown
    }

    // region: me-projections (A-2)

    suspend fun meDomainProfile(): MeProfile = account.meDomainProfile()

    suspend fun meUpdateProfile(name: String? = null, signature: String? = null): MeProfile =
        account.meUpdateProfile(name, signature)
    // endregion

    // region: outbox-projections (A-2)

    suspend fun outboxDomainStatus(): OutboxDomainSummary = account.outboxDomainStatus()

    suspend fun outboxDomainFlush(): OutboxFlushReport = account.outboxDomainFlush()

    suspend fun outboxDomainRetry(taskId: String): OutboxDomainSummary =
        account.outboxDomainRetry(taskId)

    suspend fun outboxDomainDrop(taskId: String): Boolean = account.outboxDomainDrop(taskId)
    // endregion
}
