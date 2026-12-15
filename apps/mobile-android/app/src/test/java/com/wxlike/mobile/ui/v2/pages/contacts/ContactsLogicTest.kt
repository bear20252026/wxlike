package com.wxlike.mobile.ui.v2.pages.contacts

import com.wxlike.mobile.data.model.ContactFriend
import com.wxlike.mobile.data.model.ContactFriendRequest
import com.wxlike.mobile.data.model.ContactGroupConversation
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 通讯录纯逻辑单测：不依赖 android / compose / FFI，用 kotlinc + JUnit4 真跑。
 * 覆盖分组、A-Z 索引、群判定、申请状态映射、时间分组、搜索、脱敏、标签汇总、性别映射。
 */
class ContactsLogicTest {

    private fun friend(
        id: String,
        name: String,
        tags: List<String> = emptyList(),
        starred: Boolean = false,
        signature: String = "",
    ) = ContactFriend(
        friendId = id,
        displayName = name,
        remark = name,
        nickname = name,
        signature = signature,
        starred = starred,
        tags = tags,
    )

    private fun req(
        id: String,
        counterpart: String,
        name: String,
        status: String,
        createdAt: Long,
        incoming: Boolean,
        message: String = "我: 我是Bear",
    ) = ContactFriendRequest(
        id = id,
        counterpartId = counterpart,
        displayName = name,
        message = message,
        status = status,
        createdAtMs = createdAt,
        incoming = incoming,
    )

    @Test
    fun nameInitial_asciiDigitCjkAndEmpty() {
        assertEquals("H", nameInitial("Helen"))
        assertEquals("A", nameInitial("a00凯"))
        assertEquals("A", nameInitial("Ai订阅找我"))
        assertEquals("A", nameInitial("阿木"))
        assertEquals("W", nameInitial("王昊"))
        assertEquals("L", nameInitial("李怡然"))
        assertEquals("#", nameInitial("123"))
        assertEquals("#", nameInitial(""))
        assertEquals("#", nameInitial("  "))
    }

    @Test
    fun groupByInitial_sortedAZThenHash_andIndexLetters() {
        val items = listOf(
            friend("1", "王昊"),
            friend("2", "阿木"),
            friend("3", "Helen"),
            friend("4", "123号"),
            friend("5", "A00凯"),
        )
        val groups = groupByInitial(items) { it.displayName }
        assertEquals(listOf("A", "H", "W", "#"), groups.map { it.initial })
        // A 组内按名称小写排序：A00凯 在 阿木 前（ASCII 'a' < 中文）
        assertEquals(listOf("A00凯", "阿木"), groups.first { it.initial == "A" }.items.map { it.displayName })
        assertEquals(listOf("A", "H", "W", "#"), indexLetters(groups))
    }

    @Test
    fun isGroupConversation_kindOrMembers() {
        assertTrue(isGroupConversation("group", 1))
        assertTrue(isGroupConversation("GROUP", 1))
        assertTrue(isGroupConversation("single", 5))
        assertFalse(isGroupConversation("single", 1))
    }

    @Test
    fun filterGroupConversations_onlyGroupsSorted() {
        val rows = listOf(
            ContactGroupConversation("c1", "家庭群", 3, "group"),
            ContactGroupConversation("c2", "单聊", 1, "single"),
            ContactGroupConversation("c3", "乐考班", 40, "group"),
        )
        val groups = filterGroupConversations(rows)
        // 保持 conversations() 原始顺序（群聊页不做字母排序）
        assertEquals(listOf("家庭群", "乐考班"), groups.map { it.title })
    }

    @Test
    fun requestStatusLabel_mapsKnownStatuses() {
        assertEquals("已添加", requestStatusLabel("accepted", incoming = true))
        assertEquals("已过期", requestStatusLabel("expired", incoming = true))
        assertEquals("已拒绝", requestStatusLabel("declined", incoming = true))
        assertEquals("待验证", requestStatusLabel("pending", incoming = true))
        assertEquals("等待通过", requestStatusLabel("pending", incoming = false))
        assertEquals("weird", requestStatusLabel("weird", incoming = true))
    }

    @Test
    fun isPendingIncoming_onlyForIncomingPending() {
        assertTrue(isPendingIncoming(req("1", "u1", "x", "pending", 0, true)))
        assertFalse(isPendingIncoming(req("2", "u2", "x", "pending", 0, false)))
        assertFalse(isPendingIncoming(req("3", "u3", "x", "accepted", 0, true)))
    }

    @Test
    fun groupRequestsByRecency_threeDaysWindow_andZeroGoesOlder() {
        val now = 10_000_000_000L
        val day = 24L * 60 * 60 * 1000
        val requests = listOf(
            req("r1", "u1", "近三天", "accepted", now - day, true),
            req("r2", "u2", "三天前", "accepted", now - 10 * day, true),
            req("r3", "u3", "无时间", "pending", 0L, true),
            req("r4", "u4", "刚发生", "accepted", now - 3600_000L, false),
        )
        val bands = groupRequestsByRecency(requests, now)
        assertEquals(listOf("近三天", "三天前"), bands.map { it.band })
        // 近三天按时间倒序：刚发生(r4) 在 1 天前(r1) 前
        assertEquals(listOf("r4", "r1"), bands.first { it.band == "近三天" }.items.map { it.id })
        // 三天前包含 10 天前与 createdAt=0
        assertEquals(setOf("r2", "r3"), bands.first { it.band == "三天前" }.items.map { it.id }.toSet())
    }

    @Test
    fun filterRequests_matchesNameIdMessage() {
        val requests = listOf(
            req("r1", "abc123", "妙手007", "accepted", 0, true, "我是群聊妙手"),
            req("r2", "xyz999", "李怡然", "accepted", 0, true, "我是李怡然"),
        )
        assertEquals(1, filterRequests(requests, "妙手").size)
        assertEquals(1, filterRequests(requests, "abc123").size)
        assertEquals(1, filterRequests(requests, "群聊").size)
        assertEquals(2, filterRequests(requests, "").size)
        assertEquals(0, filterRequests(requests, "不存在的人").size)
    }

    @Test
    fun filterFriends_matchesFields() {
        val friends = listOf(
            friend("f1", "Helen", signature = "重庆奉节"),
            friend("f2", "A00凯", signature = "广东深圳"),
        )
        assertEquals(1, filterFriends(friends, "helen").size)
        assertEquals(1, filterFriends(friends, "深圳").size)
        assertEquals(2, filterFriends(friends, "").size)
    }

    @Test
    fun maskMiddle_keepsHeadTail_andShortString() {
        assertEquals("KR***28", maskMiddle("KR33128", head = 2, tail = 2))
        // 11 位：头 2「13」+ 中间 7 位掩码 + 尾 2「00」
        assertEquals("13*******00", maskMiddle("13800138000", head = 2, tail = 2))
        // 长度不足 head+tail：保留头部，其余掩码，不泄露全串
        assertEquals("KR*", maskMiddle("KR3", head = 2, tail = 2))
        assertEquals("", maskMiddle("", head = 2, tail = 2))
    }

    @Test
    fun genderMark_recognizesTokens() {
        assertEquals(GenderMark.MALE, genderMark("male"))
        assertEquals(GenderMark.MALE, genderMark("男"))
        assertEquals(GenderMark.FEMALE, genderMark("FEMALE"))
        assertEquals(GenderMark.FEMALE, genderMark("女"))
        assertEquals(GenderMark.UNKNOWN, genderMark(""))
        assertEquals(GenderMark.UNKNOWN, genderMark("unknown"))
    }

    @Test
    fun buildTagSummary_countsUntaggedAndGroupsSorted() {
        val friends = listOf(
            friend("f1", "A00凯"), // 未标签
            friend("f2", "阿木", tags = listOf("q", "同事")),
            friend("f3", "王昊", tags = listOf("q")),
            friend("f4", "Helen", tags = listOf("q", "家人")),
        )
        val summary = buildTagSummary(friends)
        assertEquals(1, summary.untaggedCount)
        assertEquals(listOf("A00凯"), summary.untaggedNames)
        // q 有 3 人，排第一；同事/家人各 1
        assertEquals(listOf("q", "同事", "家人"), summary.groups.map { it.tag })
        assertEquals(3, summary.groups.first { it.tag == "q" }.count)
        assertEquals(listOf("阿木", "王昊", "Helen"), summary.groups.first { it.tag == "q" }.names)
    }

    @Test
    fun summarizeNames_addsEllipsisWhenTruncated() {
        assertEquals("A，B", summarizeNames(listOf("A", "B"), total = 2))
        assertEquals("A，B…", summarizeNames(listOf("A", "B"), total = 5))
        assertEquals("", summarizeNames(emptyList(), total = 0))
    }
}
