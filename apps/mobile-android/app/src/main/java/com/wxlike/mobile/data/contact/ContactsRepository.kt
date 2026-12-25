package com.wxlike.mobile.data.contact

import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.data.mapper.toContactFriend
import com.wxlike.mobile.data.mapper.toContactFriendRequest
import com.wxlike.mobile.data.mapper.toContactProfile
import com.wxlike.mobile.data.model.ContactFriend
import com.wxlike.mobile.data.model.ContactFriendRequest
import com.wxlike.mobile.data.model.ContactFriendRequestDetail
import com.wxlike.mobile.data.model.ContactFriendWithProfile
import com.wxlike.mobile.data.model.ContactProfile
import com.wxlike.mobile.data.session.SessionExecutor
import uniffi.wxlike_ffi.FfiFriend
import uniffi.wxlike_ffi.FfiFriendRequest
import uniffi.wxlike_ffi.FfiGroupCreated
import uniffi.wxlike_ffi.FfiGroupInfo
import uniffi.wxlike_ffi.FfiProfile

/**
 * 通讯录 / 好友域仓库（issue #528 Batch C2）：好友、好友申请、资料及其 UiModel 投影。
 * 群聊候选会话投影 [contactGroupConversations] 依赖聊天域 conversations()，由薄门面组合。
 * 401 读重试统一走构造注入的 [SessionExecutor]；写操作（申请 / 接受 / 拒绝）不重试。
 */
class ContactsRepository(
    private val wxlike: WxlikeCore,
    private val sessionExecutor: SessionExecutor,
) {
    fun directConvId(otherUserId: String): String = wxlike.directConvId(otherUserId)

    suspend fun friends(): List<FfiFriend> =
        sessionExecutor.withSessionRetry { wxlike.friends() }

    suspend fun friendRequestsIncoming(): List<FfiFriendRequest> =
        sessionExecutor.withSessionRetry { wxlike.friendRequestsIncoming() }

    suspend fun friendRequestsOutgoing(): List<FfiFriendRequest> =
        sessionExecutor.withSessionRetry { wxlike.friendRequestsOutgoing() }

    /** `toUserId` 是服务端 user_id（16 位十六进制），不是登录名。失败原样抛出。 */
    suspend fun createFriendRequest(toUserId: String, message: String = ""): FfiFriendRequest =
        wxlike.friendRequestCreate(toUserId, message)

    suspend fun acceptFriendRequest(reqId: String) = wxlike.friendRequestAccept(reqId)

    suspend fun declineFriendRequest(reqId: String) = wxlike.friendRequestDecline(reqId)

    /** 建群：走 WxlikeClient 类型化 FFI（POST /api/groups + Idempotency-Key）。 */
    suspend fun createGroup(
        name: String,
        memberIds: List<String>,
        idempotencyKey: String,
    ): FfiGroupCreated = wxlike.groupCreate(name, memberIds, idempotencyKey)

    /** 群改名：走 WxlikeClient 类型化 FFI（PUT /api/groups/{id}）。 */
    suspend fun renameGroup(groupId: String, name: String): FfiGroupInfo =
        wxlike.groupRename(groupId, name)

    suspend fun groupInfo(groupId: String): FfiGroupInfo = wxlike.groupInfo(groupId)

    suspend fun profile(userId: String): FfiProfile =
        sessionExecutor.withSessionRetry { wxlike.profile(userId) }

    // ---------------------------------------------------------------- 通讯录 UiModel 投影（D6）

    /** 通讯录好友列表（friends() 已 JOIN 昵称/头像/性别/地区），映射为 UiModel。 */
    suspend fun contactFriends(): List<ContactFriend> =
        friends().map { it.toContactFriend() }

    /**
     * 新的朋友时间线：合并 incoming/outgoing，并用 profile 富化对方展示名（best-effort）。
     * 资料读取失败不伪造姓名，回退对方 user_id。
     */
    suspend fun contactFriendRequests(): List<ContactFriendRequest> {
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

    /** 好友资料投影（profile()）；FfiProfile 无 wxId，UI 不展示伪造的微信号。 */
    suspend fun contactProfile(userId: String): ContactProfile =
        profile(userId).toContactProfile()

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
}
