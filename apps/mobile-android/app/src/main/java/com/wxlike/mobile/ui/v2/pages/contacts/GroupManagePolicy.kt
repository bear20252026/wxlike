package com.wxlike.mobile.ui.v2.pages.contacts

/**
 * 群聊写操作（建群 / 改名）的能力声明。
 *
 * 0.6.x 起 `WxlikeClient` 已导出 `group_create` / `group_rename` / `group_info`
 * （真实 `POST /api/groups`、`PUT /api/groups/{id}`），Android 通过
 * `CoreRepository.createGroup` / `renameGroup` 走唯一内核，因此两项均为可用；
 * 不再有「CoreHandle 有、WxlikeClient 没有」的第二通道差异。
 */
object GroupManagePolicy {

    enum class GroupManageAction { CREATE_GROUP, RENAME_GROUP }

    /** 当前两端共用的 WxlikeClient 都已导出对应真实动作。 */
    fun isSupported(@Suppress("UNUSED_PARAMETER") action: GroupManageAction): Boolean = true
}
