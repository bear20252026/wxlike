package com.wxlike.mobile.ui.v2.domain.money

/**
 * 钱包 / 转账 / 红包线领域仓库接口（A-3，范式照抄 A-1 ChatRepository）。
 *
 * UI（TransferFlowPage / RedPacketFlowPage / WalletPage / MoneyCards）只依赖本接口与
 * [MoneyModels] 中的值类型，不 import 任何 `uniffi` 类型。实现位于
 * `ui/v2/data/money/MoneyRepositoryAdapter`（FFI-free 适配层），它委托
 * `com.wxlike.mobile.data.CoreRepository` 的 money 投影方法（`money*`）；
 * FFI ↔ domain 映射在 `com.wxlike.mobile.data.money.MoneyMappers`（data 层允许 import FFI）。
 *
 * 约定：
 * - 所有方法均为 suspend（底层 FFI 为阻塞 IO，由 data 层切到 Dispatchers.IO）。
 * - 失败原样抛出 `com.wxlike.mobile.core.CoreFailure`（或异常），UI 落真实错误态，不造假成功。
 * - 金额入参/出参一律整数分 [Long]；FFI 字符串分由 mapper 解析。
 * - 转账 create 必须回传 prepare 得到的同一份 [MoneyTransferDraft]（全字段重建，令牌绑定）。
 */
interface MoneyRepository {

    /** 当前登录会话（取 userId 做发送方客户端判定）。 */
    suspend fun session(): MoneySession

    /** 好友列表（收款人选择器；只投影 friendId/remark/nickname）。 */
    suspend fun friends(): List<MoneyFriend>

    /** 按 userId 查询收款人资料（手动输入 ID 查询）。 */
    suspend fun profile(userId: String): MoneyProfile

    /** 钱包真实余额（服务端 commerce balance.get；无演示余额）。 */
    suspend fun walletBalance(): MoneyWalletBalance

    /** 账单流水分页（commerce statement.page）；[before] 为空串取第一页。 */
    suspend fun walletStatement(before: String, limit: Long = 20L): MoneyStatementPage

    /** 转账准备：返回带一次性确认令牌的草稿（无副作用）。 */
    suspend fun transferPrepare(toUserId: String, amountCents: Long, note: String): MoneyTransferDraft

    /** 转账创建：原样回传草稿 + 确认令牌 + 客户端幂等键；失败保留幂等键供重试。 */
    suspend fun transferCreate(
        draft: MoneyTransferDraft,
        confirmationToken: String,
        idempotencyKey: String,
    ): MoneyTransfer

    /** 查询转账单状态（聊天资金卡“查询状态”）。 */
    suspend fun transferGet(transferId: String): MoneyTransfer

    /** 收款人确认收款（仅 pending 态由 UI 暴露入口；服务端权威鉴权）。 */
    suspend fun transferAccept(transferId: String): MoneyTransfer

    /** 收款人拒绝转账（仅 pending 态由 UI 暴露入口）。 */
    suspend fun transferReject(transferId: String): MoneyTransfer

    /** 发红包（金额整数分；count 固定 1 个；coverId 仅透传，服务端不持久化自定义封面）。 */
    suspend fun redPacketCreate(
        convId: String,
        amountCents: Long,
        count: Long,
        blessing: String,
        coverId: String,
    ): MoneyRedPacket

    /** 红包详情（红包单 + 领取明细；已领完/已过期/已领取过由服务端状态与 claims 裁定）。 */
    suspend fun redPacketGet(packetId: String): MoneyRedPacketDetail

    /** 领取红包；领取金额只取服务端回执，客户端不预算、不拆分。 */
    suspend fun redPacketClaim(packetId: String): MoneyRedPacketClaim
}
