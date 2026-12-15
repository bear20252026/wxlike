package com.wxlike.mobile.data.money

import com.wxlike.mobile.ui.v2.domain.money.MoneyFriend
import com.wxlike.mobile.ui.v2.domain.money.MoneyProfile
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacket
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketClaim
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketClaimView
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketDetail
import com.wxlike.mobile.ui.v2.domain.money.MoneySession
import com.wxlike.mobile.ui.v2.domain.money.MoneyStatementEntry
import com.wxlike.mobile.ui.v2.domain.money.MoneyStatementPage
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransferDraft
import com.wxlike.mobile.ui.v2.domain.money.MoneyWalletBalance
import uniffi.wxlike_ffi.FfiFriend
import uniffi.wxlike_ffi.FfiProfile
import uniffi.wxlike_ffi.FfiRedPacket
import uniffi.wxlike_ffi.FfiRedPacketClaim
import uniffi.wxlike_ffi.FfiRedPacketClaimView
import uniffi.wxlike_ffi.FfiRedPacketDetail
import uniffi.wxlike_ffi.FfiStatementEntry
import uniffi.wxlike_ffi.FfiStatementPage
import uniffi.wxlike_ffi.FfiTransfer
import uniffi.wxlike_ffi.FfiTransferDraft
import uniffi.wxlike_ffi.FfiWalletBalance
import uniffi.wxlike_ffi.SessionInfo

/**
 * 钱包 / 转账 / 红包线 FFI → domain 映射（A-3，架构边界 D6：只有 data 层允许 import uniffi）。
 *
 * UI 层只消费 `ui.v2.domain.money.*`；FFI 字段改名/枚举调整只影响本文件。
 * 与既有 `data/chat/ChatMappers.kt` 同范式：扩展函数 + 纯投影，不做 IO。
 *
 * 金额：FFI 边界为字符串分（Rust i64 经 uniffi 以 String 承载），这里统一解析为 domain 的
 * [Long] 分；FFI 契约保证为数字字符串，异常缺省按 0L 投影（展示层不伪造服务端值，真实金额
 * 以服务端回执为准）。
 */

/** FFI 字符串分 → Long 分（非法/空按 0；不引入浮点）。 */
private fun String?.toMoneyCents(): Long = this?.toLongOrNull() ?: 0L

fun FfiWalletBalance.toMoneyWalletBalance(): MoneyWalletBalance = MoneyWalletBalance(
    currency = currency,
    totalCents = totalCents.toMoneyCents(),
    availableCents = availableCents.toMoneyCents(),
    lockedCents = lockedCents.toMoneyCents(),
)

fun FfiStatementEntry.toMoneyStatementEntry(): MoneyStatementEntry = MoneyStatementEntry(
    entryId = entryId,
    journalId = journalId,
    amountCents = amountCents.toMoneyCents(),
    currency = currency,
    memo = memo,
    createdAt = createdAt,
)

fun FfiStatementPage.toMoneyStatementPage(): MoneyStatementPage = MoneyStatementPage(
    items = items.map { it.toMoneyStatementEntry() },
    nextCursor = nextCursor,
    hasMore = hasMore,
)

fun FfiTransferDraft.toMoneyTransferDraft(): MoneyTransferDraft = MoneyTransferDraft(
    senderId = senderId,
    payeeId = payeeId,
    amountCents = amountCents.toMoneyCents(),
    currency = currency,
    memo = memo,
    nonce = nonce,
    expiresAt = expiresAt,
    confirmationToken = confirmationToken,
)

fun FfiTransfer.toMoneyTransfer(): MoneyTransfer = MoneyTransfer(
    transferId = transferId,
    senderId = senderId,
    payeeId = payeeId,
    amountCents = amountCents.toMoneyCents(),
    currency = currency,
    memo = memo,
    status = status,
    expiresAt = expiresAt,
)

fun FfiRedPacket.toMoneyRedPacket(): MoneyRedPacket = MoneyRedPacket(
    packetId = packetId,
    totalCents = totalCents.toMoneyCents(),
    currency = currency,
    count = count,
    status = status,
    expiresAt = expiresAt,
)

fun FfiRedPacketClaim.toMoneyRedPacketClaim(): MoneyRedPacketClaim = MoneyRedPacketClaim(
    packetId = packetId,
    amountCents = amountCents.toMoneyCents(),
    currency = currency,
    claimedAt = claimedAt,
)

fun FfiRedPacketClaimView.toMoneyRedPacketClaimView(): MoneyRedPacketClaimView =
    MoneyRedPacketClaimView(
        userId = userId,
        amountCents = amountCents.toMoneyCents(),
        currency = currency,
        claimedAt = claimedAt,
    )

fun FfiRedPacketDetail.toMoneyRedPacketDetail(): MoneyRedPacketDetail = MoneyRedPacketDetail(
    packet = packet.toMoneyRedPacket(),
    claims = claims.map { it.toMoneyRedPacketClaimView() },
)

fun FfiFriend.toMoneyFriend(): MoneyFriend = MoneyFriend(
    friendId = friendId,
    remark = remark,
    nickname = nickname,
)

fun FfiProfile.toMoneyProfile(): MoneyProfile = MoneyProfile(
    userId = userId,
    name = name,
)

fun SessionInfo.toMoneySession(): MoneySession = MoneySession(
    userId = userId,
    server = server,
    signedIn = signedIn,
)

/**
 * domain 草稿 → FFI 草稿（transfer.create 必须把 prepare 草稿原样回传）。
 * 全字段重建，金额 Long→String；确认令牌 HMAC 绑定这些字段，任一改写都会被服务端拒绝。
 */
fun MoneyTransferDraft.toFfiTransferDraft(): FfiTransferDraft = FfiTransferDraft(
    senderId = senderId,
    payeeId = payeeId,
    amountCents = amountCents.toString(),
    currency = currency,
    memo = memo,
    nonce = nonce,
    expiresAt = expiresAt,
    confirmationToken = confirmationToken,
)
