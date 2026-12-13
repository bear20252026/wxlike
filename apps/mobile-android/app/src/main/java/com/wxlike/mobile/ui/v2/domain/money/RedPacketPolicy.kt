package com.wxlike.mobile.ui.v2.domain.money

/**
 * 红包领取客户端策略（A-3 下沉，零 uniffi，可 JVM 单测）。
 *
 * 背景与边界（如实记录，不伪造服务端能力）：
 * - 服务端 `claim_red_packet`（crates/features/commerce/src/redpackets.rs）当前只校验
 *   会话成员 / 幂等重复领取 / expired / depleted，**尚未显式拦截“发送方领自己的红包”**；
 *   该服务端规则另单负责。本策略只做**客户端约束**：命中发送方时不发起 claim、不伪造成功，
 *   并在 UI 明确提示。
 * - FFI `FfiRedPacket`（crates/ffi/src/types.rs）当前**不暴露 sender_id**，因此客户端只能在
 *   两种场景确知发送方：(1) 本设备刚通过 redPacketCreate 发出（[locallyCreatedByMe]）；
 *   (2) 聊天卡片 JSON 里带了 sender_id/sender 字段（best-effort）。其余场景 senderId 为 null，
 *   客户端不臆断、不提前拦截接收方，最终以服务端 claim 裁定为准（失败走真实错误分支）。
 */
object RedPacketPolicy {

    /** 领取决策（纯客户端归并，不替代服务端权威错误码）。 */
    enum class ClaimDecision {
        /** 客户端认为可领取（最终仍以服务端 claim 回执为准）。 */
        CLAIMABLE,

        /** 发送方不能领取自己发的红包（客户端硬拦截，不发请求）。 */
        SENDER_BLOCKED,

        /** 本设备已领取过（claim 回执已存在）。 */
        ALREADY_CLAIMED,

        /** 红包已被领完（服务端状态 depleted）。 */
        PACKET_DEPLETED,

        /** 红包已过期（服务端状态 expired）。 */
        PACKET_EXPIRED,

        /** 状态未知/缺失：不臆断可领，交给服务端 claim 裁定。 */
        UNKNOWN_STATUS,
    }

    /**
     * 发送方判定：senderId 与 currentUserId 均非空且相等时成立。
     * 任一为空（FFI 未暴露 sender / 会话未取到）返回 false，避免误拦真实接收方。
     */
    fun isSenderClaimBlocked(senderId: String?, currentUserId: String?): Boolean =
        !senderId.isNullOrBlank() &&
            !currentUserId.isNullOrBlank() &&
            senderId == currentUserId

    /**
     * 归并客户端已知信息，给出领取决策。
     *
     * @param packetStatus 红包状态原文（active/depleted/expired），可为 null。
     * @param senderId 红包发送方 user_id（FFI 暂不暴露时为 null）。
     * @param currentUserId 当前登录用户 user_id（session 未取到时为 null）。
     * @param existingClaim 本设备已成功的领取回执；非 null 表示已领取。
     * @param locallyCreatedByMe 本设备是否刚通过 redPacketCreate 发出该红包（发送方视角）。
     */
    fun claimDecision(
        packetStatus: String?,
        senderId: String?,
        currentUserId: String?,
        existingClaim: MoneyRedPacketClaim?,
        locallyCreatedByMe: Boolean = false,
    ): ClaimDecision {
        // 1) 发送方硬约束优先：本地刚发出，或 sender==current。
        if (locallyCreatedByMe || isSenderClaimBlocked(senderId, currentUserId)) {
            return ClaimDecision.SENDER_BLOCKED
        }
        // 2) 已领取过（幂等回执）。
        if (existingClaim != null) return ClaimDecision.ALREADY_CLAIMED
        // 3) 服务端状态归并（只做客户端展示/按钮态，不替代 claim 错误分支）。
        return when (packetStatus?.trim()?.lowercase()) {
            MoneyRedPacketStatus.DEPLETED -> ClaimDecision.PACKET_DEPLETED
            MoneyRedPacketStatus.EXPIRED -> ClaimDecision.PACKET_EXPIRED
            MoneyRedPacketStatus.ACTIVE -> ClaimDecision.CLAIMABLE
            else -> ClaimDecision.UNKNOWN_STATUS
        }
    }

    /** 客户端是否允许发起领取请求（仅 [ClaimDecision.CLAIMABLE]）。 */
    fun canClaim(
        packetStatus: String?,
        senderId: String?,
        currentUserId: String?,
        existingClaim: MoneyRedPacketClaim?,
        locallyCreatedByMe: Boolean = false,
    ): Boolean = claimDecision(
        packetStatus, senderId, currentUserId, existingClaim, locallyCreatedByMe,
    ) == ClaimDecision.CLAIMABLE
}
