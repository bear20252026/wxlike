package com.wxlike.mobile.ui.v2.domain.money

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 红包领取客户端策略单测（A-3）。
 *
 * 覆盖：
 *  - 发送方不能领取自己发的红包（senderId == currentUserId，或本设备刚创建 locallyCreatedByMe）；
 *  - senderId/currentUserId 缺失时不臆断拦截真实接收方（FFI 当前不暴露 sender_id）；
 *  - 已领取 / depleted / expired / active / 未知状态的归并决策；
 *  - [RedPacketPolicy.canClaim] 仅在 active + 未领取 + 非发送方时为 true。
 *
 * 注意：服务端 claim 的发送方权威拦截另单负责；这里只保证客户端不发起违规 claim、不伪造成功。
 */
class RedPacketPolicyTest {

    private fun claim(amountCents: Long = 88L) = MoneyRedPacketClaim(
        packetId = "p1",
        amountCents = amountCents,
        currency = "CNY",
        claimedAt = 1_700_000_000_000L,
    )

    @Test
    fun senderBlocked_whenSenderEqualsCurrentUser() {
        assertTrue(RedPacketPolicy.isSenderClaimBlocked("u1", "u1"))
    }

    @Test
    fun senderNotBlocked_whenDifferentUsers() {
        assertFalse(RedPacketPolicy.isSenderClaimBlocked("u1", "u2"))
    }

    @Test
    fun senderNotBlocked_whenEitherIdMissing() {
        // FFI 不暴露 sender_id 或 session 未取到时，不能误拦接收方。
        assertFalse(RedPacketPolicy.isSenderClaimBlocked(null, "u1"))
        assertFalse(RedPacketPolicy.isSenderClaimBlocked("u1", null))
        assertFalse(RedPacketPolicy.isSenderClaimBlocked("", "u1"))
        assertFalse(RedPacketPolicy.isSenderClaimBlocked("u1", "  "))
    }

    @Test
    fun decision_locallyCreatedByMe_alwaysSenderBlocked() {
        // 发红包流程结果页：即使 session 尚未返回 myId，本地创建标记也保证发送方拦截。
        val d = RedPacketPolicy.claimDecision(
            packetStatus = MoneyRedPacketStatus.ACTIVE,
            senderId = null,
            currentUserId = null,
            existingClaim = null,
            locallyCreatedByMe = true,
        )
        assertEquals(RedPacketPolicy.ClaimDecision.SENDER_BLOCKED, d)
    }

    @Test
    fun decision_senderEqualsCurrent_blockedBeforeStatus() {
        val d = RedPacketPolicy.claimDecision(
            packetStatus = MoneyRedPacketStatus.ACTIVE,
            senderId = "u1",
            currentUserId = "u1",
            existingClaim = null,
        )
        assertEquals(RedPacketPolicy.ClaimDecision.SENDER_BLOCKED, d)
    }

    @Test
    fun decision_existingClaim_alreadyClaimed() {
        val d = RedPacketPolicy.claimDecision(
            packetStatus = MoneyRedPacketStatus.ACTIVE,
            senderId = "u1",
            currentUserId = "u2",
            existingClaim = claim(),
        )
        assertEquals(RedPacketPolicy.ClaimDecision.ALREADY_CLAIMED, d)
    }

    @Test
    fun decision_depleted_and_expired_merge() {
        assertEquals(
            RedPacketPolicy.ClaimDecision.PACKET_DEPLETED,
            RedPacketPolicy.claimDecision("depleted", "u1", "u2", null),
        )
        assertEquals(
            RedPacketPolicy.ClaimDecision.PACKET_EXPIRED,
            RedPacketPolicy.claimDecision("expired", "u1", "u2", null),
        )
    }

    @Test
    fun decision_active_claimable() {
        assertEquals(
            RedPacketPolicy.ClaimDecision.CLAIMABLE,
            RedPacketPolicy.claimDecision("active", "u1", "u2", null),
        )
    }

    @Test
    fun decision_unknownStatus_notAssumedClaimable() {
        // 状态缺失/未知时不臆断可领，交给服务端 claim 裁定（canClaim=false）。
        assertEquals(
            RedPacketPolicy.ClaimDecision.UNKNOWN_STATUS,
            RedPacketPolicy.claimDecision(null, "u1", "u2", null),
        )
        assertEquals(
            RedPacketPolicy.ClaimDecision.UNKNOWN_STATUS,
            RedPacketPolicy.claimDecision("weird", "u1", "u2", null),
        )
    }

    @Test
    fun canClaim_onlyActiveUnclaimedRecipient() {
        assertTrue(
            RedPacketPolicy.canClaim("active", "u1", "u2", null),
        )
        // 发送方不可领。
        assertFalse(
            RedPacketPolicy.canClaim("active", "u1", "u1", null),
        )
        // 已领取不可再领。
        assertFalse(
            RedPacketPolicy.canClaim("active", "u1", "u2", claim()),
        )
        // 领完/过期不可领。
        assertFalse(RedPacketPolicy.canClaim("depleted", "u1", "u2", null))
        assertFalse(RedPacketPolicy.canClaim("expired", "u1", "u2", null))
        // 未知状态不客户端放行。
        assertFalse(RedPacketPolicy.canClaim(null, "u1", "u2", null))
    }
}
