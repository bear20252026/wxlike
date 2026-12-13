package com.wxlike.mobile.ui.v2.data.money

import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.v2.domain.money.MoneyFriend
import com.wxlike.mobile.ui.v2.domain.money.MoneyProfile
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacket
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketClaim
import com.wxlike.mobile.ui.v2.domain.money.MoneyRedPacketDetail
import com.wxlike.mobile.ui.v2.domain.money.MoneyRepository
import com.wxlike.mobile.ui.v2.domain.money.MoneySession
import com.wxlike.mobile.ui.v2.domain.money.MoneyStatementPage
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransfer
import com.wxlike.mobile.ui.v2.domain.money.MoneyTransferDraft
import com.wxlike.mobile.ui.v2.domain.money.MoneyWalletBalance

/**
 * 钱包 / 转账 / 红包线 domain 仓库的 UI 层适配入口（A-3，范式照抄 A-1 ChatRepositoryAdapter）。
 *
 * 本类位于 `ui/v2/data/money`，**不 import uniffi**：它只把 domain 接口调用委托给
 * [CoreRepository] 的 money 投影方法（`money*`），FFI ↔ domain 映射全部在 data 层
 * `com.wxlike.mobile.data.money.MoneyMappers` 完成。UI（TransferFlowPage / RedPacketFlowPage /
 * WalletPage / MoneyCards）只依赖 [MoneyRepository] 接口与 `ui.v2.domain.money.*` 模型。
 *
 * 构造方式：UI 已持有 `CoreRepository`（LocalWxRepository），用
 * `remember(repo) { MoneyRepositoryAdapter(repo) }` 派生即可，无需改导航/DI。
 */
class MoneyRepositoryAdapter(
    private val core: CoreRepository,
) : MoneyRepository {

    override suspend fun session(): MoneySession = core.moneySession()

    override suspend fun friends(): List<MoneyFriend> = core.moneyFriends()

    override suspend fun profile(userId: String): MoneyProfile = core.moneyProfile(userId)

    override suspend fun walletBalance(): MoneyWalletBalance = core.moneyWalletBalance()

    override suspend fun walletStatement(before: String, limit: Long): MoneyStatementPage =
        core.moneyWalletStatement(before, limit)

    override suspend fun transferPrepare(
        toUserId: String,
        amountCents: Long,
        note: String,
    ): MoneyTransferDraft = core.moneyTransferPrepare(toUserId, amountCents, note)

    override suspend fun transferCreate(
        draft: MoneyTransferDraft,
        confirmationToken: String,
        idempotencyKey: String,
    ): MoneyTransfer = core.moneyTransferCreate(draft, confirmationToken, idempotencyKey)

    override suspend fun transferGet(transferId: String): MoneyTransfer =
        core.moneyTransferGet(transferId)

    override suspend fun transferAccept(transferId: String): MoneyTransfer =
        core.moneyTransferAccept(transferId)

    override suspend fun transferReject(transferId: String): MoneyTransfer =
        core.moneyTransferReject(transferId)

    override suspend fun redPacketCreate(
        convId: String,
        amountCents: Long,
        count: Long,
        blessing: String,
        coverId: String,
    ): MoneyRedPacket = core.moneyRedPacketCreate(convId, amountCents, count, blessing, coverId)

    override suspend fun redPacketGet(packetId: String): MoneyRedPacketDetail =
        core.moneyRedPacketGet(packetId)

    override suspend fun redPacketClaim(packetId: String): MoneyRedPacketClaim =
        core.moneyRedPacketClaim(packetId)
}
