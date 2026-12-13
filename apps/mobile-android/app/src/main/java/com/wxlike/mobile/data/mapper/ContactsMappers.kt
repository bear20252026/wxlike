package com.wxlike.mobile.data.mapper

import com.wxlike.mobile.data.model.ContactFriend
import com.wxlike.mobile.data.model.ContactFriendRequest
import com.wxlike.mobile.data.model.ContactGroupConversation
import com.wxlike.mobile.data.model.ContactProfile
import uniffi.wxlike_ffi.ConversationRow
import uniffi.wxlike_ffi.FfiFriend
import uniffi.wxlike_ffi.FfiFriendRequest
import uniffi.wxlike_ffi.FfiProfile

/**
 * 通讯录线 FFI → UiModel 映射（架构边界 D6：只有 data 层允许 import uniffi）。
 * UI 层只消费 `data.model.*`，FFI 字段改名只影响本文件。
 */

/** 备注 > 昵称 > user_id；与旧 PagesA 展示优先级保持一致，但收口到 data 层。 */
fun FfiFriend.toContactFriend(): ContactFriend {
    val display = remark.takeIf { it.isNotBlank() }
        ?: nickname.takeIf { it.isNotBlank() }
        ?: friendId
    return ContactFriend(
        friendId = friendId,
        displayName = display,
        remark = remark,
        nickname = nickname,
        signature = signature,
        avatar = avatar,
        gender = gender,
        region = region,
        starred = starred,
        tags = tags,
        source = source,
    )
}

/**
 * 好友申请映射。[displayName] 由 Repository 用 profile 富化（best-effort，失败回退对方 id）。
 * [incoming] 区分收到/发出，用于副文案与操作按钮。
 */
fun FfiFriendRequest.toContactFriendRequest(incoming: Boolean, displayName: String): ContactFriendRequest {
    val counterpart = if (incoming) fromUid else toUid
    return ContactFriendRequest(
        id = id,
        counterpartId = counterpart,
        displayName = displayName.ifBlank { counterpart },
        message = message,
        status = status,
        createdAtMs = createdAt,
        incoming = incoming,
    )
}

/** 会话行 → 群聊 UiModel；是否为群由纯逻辑 `isGroupConversation` 判定（kind/members）。 */
fun ConversationRow.toContactGroupConversation(): ContactGroupConversation =
    ContactGroupConversation(
        conv = conv,
        title = title.ifBlank { conv },
        members = members,
        kind = kind,
    )

/** FfiProfile → 好友资料 UiModel（缺字段保留空串，UI 省略，不伪造微信号/地区）。 */
fun FfiProfile.toContactProfile(): ContactProfile = ContactProfile(
    userId = userId,
    name = name,
    avatar = avatar,
    signature = signature,
    gender = gender,
    region = region,
    phone = phone,
)
