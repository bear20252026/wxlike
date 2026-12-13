package com.wxlike.mobile.ui.v2.domain.money

/**
 * 钱包 / 转账 / 红包线领域模型（A-3，架构边界 D6）。
 *
 * 本包只放 Kotlin 值类型与纯逻辑，**禁止 import uniffi**：FFI 记录（FfiWalletBalance /
 * FfiTransfer / FfiTransferDraft / FfiRedPacket / FfiRedPacketClaim / FfiRedPacketDetail /
 * FfiStatementEntry / FfiFriend …）只允许出现在 `com.wxlike.mobile.data` 数据层，由
 * `data/money/MoneyMappers.kt` 投影成本文件的稳定模型。UI（TransferFlowPage /
 * RedPacketFlowPage / WalletPage / MoneyCards）只依赖这里的类型与 [MoneyRepository] 接口，
 * FFI 字段改名只影响 mapper。
 *
 * 金额硬约束：**一律使用整数分 [Long]**（FFI 边界为字符串分，由 mapper 解析），
 * 禁止 Double/Float 进入金额计算路径；展示用 [MoneyAmounts] 整数除法/取模拼回元。
 *
 * 状态词表与服务端 `crates/features/commerce/src/transfers.rs`、`redpackets.rs` 对齐，
 * 不另造“处理中/成功”等服务端不存在的状态，也不合并既有分支：
 * - 转账：pending / accepted / rejected / expired；
 * - 红包：active / depleted / expired（领取记录另由 claims 表达）。
 */

/** 钱包余额（来源 FFI FfiWalletBalance；金额单位：分）。 */
data class MoneyWalletBalance(
    val currency: String,
    /** 账本总额（含冻结）。 */
    val totalCents: Long,
    /** 可用余额（可发起转账/红包）。 */
    val availableCents: Long,
    /** 冻结金额（转账创建后待收款人确认）。 */
    val lockedCents: Long,
)

/** 账单流水一行（来源 FFI FfiStatementEntry；金额单位：分，带符号）。 */
data class MoneyStatementEntry(
    val entryId: String,
    val journalId: String,
    /** 带符号金额（分）：正为入账，负为出账。 */
    val amountCents: Long,
    val currency: String,
    val memo: String,
    /** 服务端时间戳（原样透传，单位由服务端契约决定，UI 不臆造换算）。 */
    val createdAt: Long,
)

/** 账单分页（来源 FFI FfiStatementPage）。 */
data class MoneyStatementPage(
    val items: List<MoneyStatementEntry>,
    /** 下一页游标；空串表示没有更多。 */
    val nextCursor: String,
    val hasMore: Boolean,
)

/**
 * 转账准备草稿（来源 FFI FfiTransferDraft）。
 *
 * 确认令牌 HMAC 绑定 sender/payee/amount/memo/nonce/expires_at；`transferCreate` 必须把
 * 这份草稿**原样回传**（mapper 负责 domain→FFI 全字段重建），客户端不得改写金额/收款人。
 */
data class MoneyTransferDraft(
    val senderId: String,
    val payeeId: String,
    val amountCents: Long,
    val currency: String,
    val memo: String,
    val nonce: String,
    val expiresAt: Long,
    val confirmationToken: String,
)

/** 转账单（来源 FFI FfiTransfer）。 */
data class MoneyTransfer(
    val transferId: String,
    val senderId: String,
    val payeeId: String,
    val amountCents: Long,
    val currency: String,
    val memo: String,
    /** pending / accepted / rejected / expired（服务端权威，UI 原样展示并按此分支）。 */
    val status: String,
    val expiresAt: Long,
)

/** 红包单（来源 FFI FfiRedPacket）。 */
data class MoneyRedPacket(
    val packetId: String,
    val totalCents: Long,
    val currency: String,
    val count: Long,
    /** active / depleted / expired（服务端权威）。 */
    val status: String,
    val expiresAt: Long,
)

/** 红包领取成功回执（来源 FFI FfiRedPacketClaim）；领取金额只取服务端返回，客户端不预算。 */
data class MoneyRedPacketClaim(
    val packetId: String,
    val amountCents: Long,
    val currency: String,
    val claimedAt: Long,
)

/** 红包领取明细一行（来源 FFI FfiRedPacketClaimView）。 */
data class MoneyRedPacketClaimView(
    val userId: String,
    val amountCents: Long,
    val currency: String,
    val claimedAt: Long,
)

/** 红包详情（来源 FFI FfiRedPacketDetail）：红包单 + 已领取明细。 */
data class MoneyRedPacketDetail(
    val packet: MoneyRedPacket,
    val claims: List<MoneyRedPacketClaimView>,
)

/** 收款人选择器所需好友投影（来源 FFI FfiFriend；只保留 UI 实际消费字段）。 */
data class MoneyFriend(
    val friendId: String,
    val remark: String,
    val nickname: String,
)

/** 手动输入 userId 查询到的收款人资料（来源 FFI FfiProfile）。 */
data class MoneyProfile(
    val userId: String,
    val name: String,
)

/** 当前登录会话（来源 FFI SessionInfo）；用于客户端发送方判定。 */
data class MoneySession(
    val userId: String,
    val server: String,
    val signedIn: Boolean,
)

/** 转账状态词表（对齐服务端 transfers.rs TransferStatus）。 */
object MoneyTransferStatus {
    const val PENDING = "pending"
    const val ACCEPTED = "accepted"
    const val REJECTED = "rejected"
    const val EXPIRED = "expired"

    /** 仅 pending 允许收款人“确认收款 / 拒绝”（与旧 MoneyCards 分支完全一致）。 */
    fun isPending(status: String?): Boolean = status?.trim()?.lowercase() == PENDING
}

/** 红包状态词表（对齐服务端 redpackets.rs RedPacketStatus）。 */
object MoneyRedPacketStatus {
    const val ACTIVE = "active"
    const val DEPLETED = "depleted"
    const val EXPIRED = "expired"
}
