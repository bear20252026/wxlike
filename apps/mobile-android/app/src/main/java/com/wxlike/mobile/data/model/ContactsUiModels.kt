package com.wxlike.mobile.data.model

/**
 * 通讯录线 UiModel（架构边界 R1/R2：ui 层只依赖这些不可变模型，不直接 import uniffi FFI 记录）。
 *
 * 由 `data/mapper/ContactsMappers.kt` 从 FfiFriend / FfiFriendRequest / ConversationRow 投影，
 * 字段全部为展示所需的稳定类型；FFI 字段改名只影响 mapper，不波及 Compose 页面。
 */

/** 通讯录好友行（来源 `CoreRepository.contactFriends()` → `friends()`）。 */
data class ContactFriend(
    val friendId: String,
    /** 展示名：备注优先，其次昵称，最后 user_id；mapper 已算好，UI 不再猜。 */
    val displayName: String,
    val remark: String = "",
    val nickname: String = "",
    val signature: String = "",
    val avatar: String = "",
    val gender: String = "",
    val region: String = "",
    val starred: Boolean = false,
    /** 好友自带标签投影（FfiFriend.tags）；标签写接口缺失，仅只读展示。 */
    val tags: List<String> = emptyList(),
    val source: String = "",
)

/** 「新的朋友」申请行（incoming/outgoing 合并为一条时间线，来源 `contactFriendRequests()`）。 */
data class ContactFriendRequest(
    val id: String,
    /** 对方 user_id：incoming=fromUid，outgoing=toUid。 */
    val counterpartId: String,
    val displayName: String,
    val message: String,
    /** 服务端原样状态：pending / accepted / declined / expired(前向兼容)。 */
    val status: String,
    /** 毫秒时间戳；旧服务端缺省为 0，分组时保守归入「三天前」。 */
    val createdAtMs: Long,
    val incoming: Boolean,
)

/** 群聊会话行（来源 `contactGroupConversations()` → `conversations()`，群判定在纯逻辑层）。 */
data class ContactGroupConversation(
    val conv: String,
    val title: String,
    val members: Long,
    val kind: String,
)

/** 好友资料 UiModel（来源 `contactProfile()` → `profile()`；FfiProfile 无 wxId 字段，故不臆造微信号）。 */
data class ContactProfile(
    val userId: String,
    val name: String,
    val avatar: String = "",
    val signature: String = "",
    val gender: String = "",
    val region: String = "",
    val phone: String = "",
)

/**
 * 旧 PagesA 通讯录页好友行：好友投影 + 逐个 profile 富化（A-1 收敛 PagesA FFI 用）。
 * [profile] 为 null 表示资料读取失败（旧 PagesA 行为：行副文案显示「资料读取失败 · friendId」），
 * 与 `contactFriends()`（不逐人拉 profile）区分，避免改变旧页 UI 行为。
 */
data class ContactFriendWithProfile(
    val friend: ContactFriend,
    val profile: ContactProfile?,
)

/**
 * 旧 PagesA「新的朋友」申请行：申请投影 + 对方 profile 富化（A-1 收敛 PagesA FFI 用）。
 * 保留 [fromUid]/[toUid] 双侧，供客户端搜索同时匹配收发双方；[profile] 为 best-effort 富化，
 * 读取失败为 null，UI 回退对方 uid 作为展示名。
 */
data class ContactFriendRequestDetail(
    val id: String,
    val fromUid: String,
    val toUid: String,
    val message: String,
    val status: String,
    val createdAtMs: Long,
    val incoming: Boolean,
    val profile: ContactProfile?,
)
