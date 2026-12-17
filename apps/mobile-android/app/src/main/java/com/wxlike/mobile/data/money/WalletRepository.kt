package com.wxlike.mobile.data.money

import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.data.session.SessionExecutor
import com.wxlike.mobile.data.money.toFfiTransferDraft
import com.wxlike.mobile.data.money.toMoneyRedPacket
import com.wxlike.mobile.data.money.toMoneyRedPacketClaim
import com.wxlike.mobile.data.money.toMoneyRedPacketDetail
import com.wxlike.mobile.data.money.toMoneyStatementPage
import com.wxlike.mobile.data.money.toMoneyTransfer
import com.wxlike.mobile.data.money.toMoneyTransferDraft
import com.wxlike.mobile.data.money.toMoneyWalletBalance
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacket
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketClaim
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketDetail
import com.wxlike.mobile.ui.v2.domain.money.MoneyStatementPage
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransferDraft
import com.wxlike.mobile.ui.v2.domain.money.MoneyWalletBalance
import uniffi.wxlike_ffi.FfiRedPacket
import uniffi.wxlike_ffi.FfiRedPacketClaim
import uniffi.wxlike_ffi.FfiRedPacketDetail
import uniffi.wxlike_ffi.FfiStatementPage
import uniffi.wxlike_ffi.FfiTransfer
import uniffi.wxlike_ffi.FfiTransferDraft
import uniffi.wxlike_ffi.FfiWalletBalance

/**
 * 资金 / 钱包域仓库（issue #528 Batch C2 / issue #564）：余额、账单、转账、红包及其 domain 投影（A-3）。
 * 金额全程字符串最小单位（分）；失败抛 CoreFailure.Commerce（code 可分支）。
 * 幂等读方法（walletBalance / walletStatement / transferGet / redPacketGet）经构造注入的
 * [SessionExecutor] 走运行期 401 静默续期重试；资金写操作不做 401 自动重试，避免重复扣款/发包。
 * 跨域的 moneySession / moneyFriends / moneyProfile 由薄门面组合 account / contacts。
 */
class WalletRepository(
    private val wxlike: WxlikeCore,
    private val sessionExecutor: SessionExecutor,
) {
    suspend fun walletBalance(): FfiWalletBalance =
        sessionExecutor.withSessionRetry { wxlike.walletBalance() }

    suspend fun walletStatement(before: String, limit: Long = 20L): FfiStatementPage =
        sessionExecutor.withSessionRetry { wxlike.walletStatement(before, limit) }

    suspend fun transferPrepare(
        toUserId: String,
        amountCents: String,
        note: String,
    ): FfiTransferDraft = wxlike.transferPrepare(toUserId, amountCents, note)

    suspend fun transferCreate(
        draft: FfiTransferDraft,
        confirmationToken: String,
        idempotencyKey: String,
    ): FfiTransfer = wxlike.transferCreate(draft, confirmationToken, idempotencyKey)

    suspend fun transferAccept(id: String): FfiTransfer = wxlike.transferAccept(id)

    suspend fun transferReject(id: String): FfiTransfer = wxlike.transferReject(id)

    suspend fun transferGet(id: String): FfiTransfer =
        sessionExecutor.withSessionRetry { wxlike.transferGet(id) }

    suspend fun redPacketCreate(
        convId: String,
        amountCents: String,
        count: Long,
        blessing: String,
        coverId: String,
    ): FfiRedPacket = wxlike.redPacketCreate(convId, amountCents, count, blessing, coverId)

    suspend fun redPacketGet(id: String): FfiRedPacketDetail =
        sessionExecutor.withSessionRetry { wxlike.redPacketGet(id) }

    suspend fun redPacketClaim(id: String): FfiRedPacketClaim = wxlike.redPacketClaim(id)

    // ---------------------------------------------------------------- money-domain-projections (A-3)

    /** 钱包余额 domain 投影（walletBalance() → MoneyWalletBalance，金额解析为 Long 分）。 */
    suspend fun moneyWalletBalance(): MoneyWalletBalance =
        walletBalance().toMoneyWalletBalance()

    /** 账单流水分页 domain 投影（walletStatement() → MoneyStatementPage）。 */
    suspend fun moneyWalletStatement(
        before: String,
        limit: Long = 20L,
    ): MoneyStatementPage = walletStatement(before, limit).toMoneyStatementPage()

    /** 转账准备 domain 投影（金额 Long 分 → FFI 字符串分；返回带确认令牌的草稿）。 */
    suspend fun moneyTransferPrepare(
        toUserId: String,
        amountCents: Long,
        note: String,
    ): MoneyTransferDraft =
        transferPrepare(toUserId, amountCents.toString(), note).toMoneyTransferDraft()

    /**
     * 转账创建 domain 投影：把 domain 草稿全字段重建为 FFI 草稿原样回传（确认令牌 HMAC 绑定
     * sender/payee/amount/memo/nonce/expires_at），回执投影为 MoneyTransfer；失败原样抛出，不造假成功。
     */
    suspend fun moneyTransferCreate(
        draft: MoneyTransferDraft,
        confirmationToken: String,
        idempotencyKey: String,
    ): MoneyTransfer =
        transferCreate(
            draft.toFfiTransferDraft(),
            confirmationToken,
            idempotencyKey,
        ).toMoneyTransfer()

    /** 转账单查询 domain 投影。 */
    suspend fun moneyTransferGet(transferId: String): MoneyTransfer =
        transferGet(transferId).toMoneyTransfer()

    /** 收款人确认收款 domain 投影（服务端权威鉴权；仅 pending 态由 UI 暴露入口）。 */
    suspend fun moneyTransferAccept(transferId: String): MoneyTransfer =
        transferAccept(transferId).toMoneyTransfer()

    /** 收款人拒绝转账 domain 投影。 */
    suspend fun moneyTransferReject(transferId: String): MoneyTransfer =
        transferReject(transferId).toMoneyTransfer()

    /** 发红包 domain 投影（金额 Long 分 → FFI 字符串分；count 固定 1；coverId 仅透传）。 */
    suspend fun moneyRedPacketCreate(
        convId: String,
        amountCents: Long,
        count: Long,
        blessing: String,
        coverId: String,
    ): MoneyRedPacket =
        redPacketCreate(convId, amountCents.toString(), count, blessing, coverId).toMoneyRedPacket()

    /** 红包详情 domain 投影（红包单 + 领取明细）。 */
    suspend fun moneyRedPacketGet(packetId: String): MoneyRedPacketDetail =
        redPacketGet(packetId).toMoneyRedPacketDetail()

    /** 领取红包 domain 投影（领取金额只取服务端回执，客户端不预算）。 */
    suspend fun moneyRedPacketClaim(packetId: String): MoneyRedPacketClaim =
        redPacketClaim(packetId).toMoneyRedPacketClaim()
}
