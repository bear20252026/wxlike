package com.wxlike.mobile.ui.v2.pages.chat

import com.wxlike.mobile.ui.v2.domain.chat.ChatMessage
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 聊天详情页纯逻辑单测（B-1）：不依赖 android / compose / FFI，JUnit4 真跑。
 *
 * 覆盖 [ChatLogic.kt] 的纯函数，以及气泡归并涉及的 [ChatBubbles.kt] 映射规则：
 *  - mergeChatBubbles：服务端历史在前、本地乐观气泡在后的归并顺序；
 *  - ChatMessage.toChatBubble / LocalSentBubble.toChatBubble：本地与服务端消息合并字段规则；
 *  - 错误/重试/排队清理判定（status 0/1/2、taskId）；
 *  - 群标题/未读、发送守卫、上传进度、会话内过滤、收藏快照截断、附件缺失说明。
 */
class ChatPageLogicTest {

    private fun msg(
        seq: Long = 1L,
        msgId: String = "m1",
        sender: String = "u1",
        kind: String = "text",
        text: String = "hi",
        conv: String = "c1",
        mediaId: String = "",
        quoteOf: String = "",
        sentAtMs: Long = 1000L,
        withdrawn: Boolean = false,
        durationMs: Long = 0L,
        waveform: List<Long> = emptyList(),
    ) = ChatMessage(
        conv = conv,
        seq = seq,
        msgId = msgId,
        sender = sender,
        kind = kind,
        text = text,
        mediaId = mediaId,
        quoteOf = quoteOf,
        sentAtMs = sentAtMs,
        withdrawn = withdrawn,
        mine = false,
        durationMs = durationMs,
        waveform = waveform,
    )

    private fun local(
        id: Int = 1,
        key: String = "local-1",
        text: String = "发送中",
        status: Int = 0,
        error: String = "",
        taskId: String = "",
    ) = LocalSentBubble(id = id, key = key, text = text, status = status, error = error, taskId = taskId)

    // ---------- 气泡归并顺序 ----------

    @Test
    fun merge_realMessagesFirst_thenLocalBubbles_inOrder() {
        val real = listOf(msg(msgId = "r1"), msg(msgId = "r2", seq = 2L))
        val local = listOf(local(id = 10, key = "local-10"), local(id = 11, key = "local-11"))

        val merged = mergeChatBubbles(
            realMessages = real,
            localBubbles = local,
            userId = "u1",
            realMapper = { m, uid -> m.toChatBubble(uid) },
            localMapper = { it.toChatBubble() },
        )

        assertEquals(4, merged.size)
        assertEquals(listOf("real-r1", "real-r2", "local-10", "local-11"), merged.map { it.key })
    }

    @Test
    fun merge_emptyInputs_returnsEmpty() {
        val merged = mergeChatBubbles(
            realMessages = emptyList(),
            localBubbles = emptyList(),
            userId = null,
            realMapper = { m, uid -> m.toChatBubble(uid) },
            localMapper = { it.toChatBubble() },
        )
        assertTrue(merged.isEmpty())
    }

    @Test
    fun merge_onlyLocal_keepsLocalOrder() {
        val local = listOf(local(id = 1, key = "a"), local(id = 2, key = "b"))
        val merged = mergeChatBubbles(
            realMessages = emptyList(),
            localBubbles = local,
            userId = null,
            realMapper = { m, uid -> m.toChatBubble(uid) },
            localMapper = { it.toChatBubble() },
        )
        assertEquals(listOf("a", "b"), merged.map { it.key })
    }

    @Test
    fun merge_mappersAreAppliedWithUserId() {
        val real = listOf(msg(sender = "me"))
        val merged = mergeChatBubbles(
            realMessages = real,
            localBubbles = emptyList(),
            userId = "me",
            realMapper = { m, uid -> m.toChatBubble(uid) },
            localMapper = { it.toChatBubble() },
        )
        assertEquals(1, merged.size)
        assertTrue(merged[0].fromMe)
    }

    // ---------- 服务端消息 → ChatBubble ----------

    @Test
    fun realMessage_toBubble_fromMeAndKeyFallback() {
        val mine = msg(msgId = "abc", sender = "me", kind = "image", text = "[图片]", mediaId = "med1")
        val b = mine.toChatBubble(userId = "me")
        assertTrue(b.fromMe)
        assertEquals("real-abc", b.key)
        assertEquals("image", b.kind)
        assertEquals("[图片]", b.text)
        assertEquals("med1", b.mediaId)
        assertEquals("abc", b.msgId)
    }

    @Test
    fun realMessage_blankMsgId_fallsBackToSeqKey() {
        val b = msg(msgId = "", seq = 42L).toChatBubble(userId = "me")
        assertEquals("real-42", b.key)
    }

    @Test
    fun realMessage_otherSender_notFromMe_andBlankSenderNull() {
        val other = msg(msgId = "r9", sender = "other")
        val b = other.toChatBubble(userId = "me")
        assertFalse(b.fromMe)
        assertEquals("other", b.sender)

        val blankSender = msg(msgId = "r10", sender = "")
        val b2 = blankSender.toChatBubble(userId = "me")
        assertNull(b2.sender)
    }

    @Test
    fun realMessage_carriesQuoteSentAtDurationWaveform() {
        val m = msg(
            msgId = "r11",
            quoteOf = "q1",
            sentAtMs = 555L,
            durationMs = 1234L,
            waveform = listOf(1L, 2L, 3L),
        )
        val b = m.toChatBubble(userId = null)
        assertEquals("q1", b.quoteOf)
        assertEquals(555L, b.sentAtMs)
        assertEquals(1234, b.durationMs)
        assertEquals(listOf(1, 2, 3), b.waveform)
    }

    // ---------- 本地气泡 → ChatBubble ----------

    @Test
    fun localBubble_toBubble_isFromMeTextWithLocalStatus() {
        val l = local(status = 2, error = "发送失败", taskId = "t-1")
        val b = l.toChatBubble()
        assertTrue(b.fromMe)
        assertEquals("text", b.kind)
        assertEquals("local-1", b.key)
        assertEquals(2, b.localStatus)
        assertEquals("发送失败", b.error)
        assertEquals("t-1", b.taskId)
        assertEquals(l.text, b.text)
    }

    // ---------- 错误 / 重试 / 排队清理判定 ----------

    @Test
    fun retryEligibility_onlyFailedStatus() {
        assertTrue(canRetryLocal(2))
        assertFalse(canRetryLocal(0))
        assertFalse(canRetryLocal(1))
        assertFalse(canRetryLocal(-1))
    }

    @Test
    fun retryUsesOutbox_whenTaskIdPresent() {
        assertTrue(retryUsesOutbox("task-9"))
        assertFalse(retryUsesOutbox(""))
    }

    @Test
    fun historyRefresh_dropsOnlyQueuedLocalBubbles() {
        assertTrue(shouldDropQueuedAfterHistory(1))
        assertFalse(shouldDropQueuedAfterHistory(2))
        assertFalse(shouldDropQueuedAfterHistory(0))
        assertFalse(shouldDropQueuedAfterHistory(-1))
    }

    // ---------- 群标题 / 未读 / 群判定 ----------

    @Test
    fun groupTitle_appendsMemberCount_andFallsBackToChatId() {
        assertEquals("群名(5)", buildGroupTitle("群名", "c1", isGroup = true, realMembers = 5))
        assertEquals("群名", buildGroupTitle("群名", "c1", isGroup = true, realMembers = 0))
        // 标题缺失或等于 chatId 时回退 chatId；群聊有成员数时仍追加 (N)
        assertEquals("c1", buildGroupTitle(null, "c1", isGroup = true, realMembers = 0))
        assertEquals("c1(3)", buildGroupTitle(null, "c1", isGroup = true, realMembers = 3))
        assertEquals("c1(3)", buildGroupTitle("c1", "c1", isGroup = true, realMembers = 3))
        // 单聊不追加人数
        assertEquals("好友", buildGroupTitle("好友", "c1", isGroup = false, realMembers = 9))
    }

    @Test
    fun groupUnreadLabel_onlyGroupWithPositiveCount() {
        assertEquals("7", groupUnreadLabel(isGroup = true, realUnread = 7))
        assertNull(groupUnreadLabel(isGroup = true, realUnread = 0))
        assertNull(groupUnreadLabel(isGroup = false, realUnread = 9))
    }

    @Test
    fun computeIsGroup_kindOrMembers() {
        assertTrue(computeIsGroup("group", 0))
        assertTrue(computeIsGroup("GROUP", 0))
        assertTrue(computeIsGroup("direct", 3))
        assertFalse(computeIsGroup("direct", 2))
        assertFalse(computeIsGroup(null, 0))
    }

    // ---------- 发送 / 上传 / 搜索 / 收藏 / 附件 ----------

    @Test
    fun canSendText_requiresNonEmptyAndNotSending() {
        assertTrue(canSendText("hi", sending = false))
        assertFalse(canSendText("", sending = false))
        assertFalse(canSendText("hi", sending = true))
    }

    @Test
    fun uploadFraction_andPercent() {
        assertEquals(0.5f, uploadFraction(50L, 100L), 1e-6f)
        assertEquals(0f, uploadFraction(10L, 0L), 1e-6f)
        assertEquals(1f, uploadFraction(200L, 100L), 1e-6f) // 钳制到 1
        assertEquals(50, uploadPercent(50L, 100L))
        assertEquals(0, uploadPercent(10L, 0L))
        assertEquals(150, uploadPercent(150L, 100L)) // 百分比不钳制，与原整数运算一致
    }

    @Test
    fun filterMessagesByConv_onlyMatchingConversation() {
        val all = listOf(msg(conv = "a", msgId = "1"), msg(conv = "b", msgId = "2"), msg(conv = "a", msgId = "3"))
        val filtered = filterMessagesByConv(all, "a")
        assertEquals(listOf("1", "3"), filtered.map { it.msgId })
    }

    @Test
    fun favoriteSnapshotLabel_truncatesTo40() {
        val long = "a".repeat(80)
        assertEquals(40, favoriteSnapshotLabel(long).length)
        assertEquals("短文本", favoriteSnapshotLabel("短文本"))
    }

    @Test
    fun quoteKindFallback_imageVsOther() {
        assertEquals("[图片]", quoteKindFallback("image"))
        assertEquals("voice", quoteKindFallback("voice"))
    }

    @Test
    fun attachUnavailableReason_blockedLabels_andRealChannelsNull() {
        assertEquals("拍摄发送未接入：暂无相机采集入口，可先用「相册」选择图片发送", attachUnavailableReason("拍摄"))
        assertTrue(attachUnavailableReason("位置")!!.contains("BLOCKED"))
        assertTrue(attachUnavailableReason("个人名片")!!.contains("BLOCKED"))
        assertTrue(attachUnavailableReason("文件")!!.contains("BLOCKED"))
        assertTrue(attachUnavailableReason("音乐")!!.contains("BLOCKED"))
        // 有真实通道的动作不在纯函数拦截范围
        assertNull(attachUnavailableReason("相册"))
        assertNull(attachUnavailableReason("收藏"))
        assertNull(attachUnavailableReason("转账"))
        assertNull(attachUnavailableReason("红包"))
        assertNull(attachUnavailableReason("未知动作"))
    }

    @Test
    fun groupTransferBlockedReason_isHonest() {
        assertTrue(groupTransferBlockedReason().contains("群聊转账暂不支持"))
    }
}
