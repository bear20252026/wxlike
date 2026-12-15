package com.wxlike.mobile.ui.v2.domain.chat

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 聊天线 domain 纯逻辑单测（A-1）。
 *
 * 覆盖从旧 ChatsPage.toChatItem 下沉到 [ChatConversation] 的群判定与预览文案规则，
 * 保证 UI 去 FFI 后行为不变：
 *  - 群判定：kind 含 group（忽略大小写）或 members > 2；
 *  - 预览优先级：待发条数 > 群聊人数 > 单聊。
 */
class ChatConversationLogicTest {

    private fun conv(
        conv: String = "c1",
        kind: String = "direct",
        title: String = "会话",
        members: Long = 1,
        unread: Long = 0,
        pending: Long = 0,
    ) = ChatConversation(
        conv = conv,
        kind = kind,
        title = title,
        members = members,
        unread = unread,
        pending = pending,
    )

    @Test
    fun group_byKindContainsGroup_caseInsensitive() {
        assertTrue(conv(kind = "group").isGroup)
        assertTrue(conv(kind = "GROUP").isGroup)
        assertTrue(conv(kind = "group_chat").isGroup)
    }

    @Test
    fun group_byMembersGreaterThanTwo_evenDirectKind() {
        assertTrue(conv(kind = "direct", members = 3).isGroup)
    }

    @Test
    fun direct_smallMembers_notGroup() {
        assertFalse(conv(kind = "direct", members = 2).isGroup)
        assertFalse(conv(kind = "", members = 1).isGroup)
    }

    @Test
    fun preview_pendingTakesPrecedence_overGroup() {
        // 有待发队列时，即使是群也优先显示待发条数（与旧 toChatItem when 顺序一致）。
        val c = conv(kind = "group", members = 9, pending = 4)
        assertEquals("发送队列 4 条待发", c.previewText())
    }

    @Test
    fun preview_group_showsMemberCount() {
        val c = conv(kind = "group", members = 12, pending = 0)
        assertEquals("群聊 · 12 人", c.previewText())
    }

    @Test
    fun preview_direct_showsSingleChat() {
        assertEquals("单聊", conv(kind = "direct", members = 1).previewText())
    }

    @Test
    fun preview_zeroPending_groupWithZeroMembers_stillGroup() {
        // members=0 但 kind=group 仍判群，预览走群分支（不编造人数以外的内容）。
        val c = conv(kind = "group", members = 0, pending = 0)
        assertTrue(c.isGroup)
        assertEquals("群聊 · 0 人", c.previewText())
    }
}
