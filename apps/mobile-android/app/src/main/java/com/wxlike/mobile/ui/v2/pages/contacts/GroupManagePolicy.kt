package com.wxlike.mobile.ui.v2.pages.contacts

/**
 * 群聊写操作（建群 / 改名）的诚实降级策略（纯 Kotlin，JVM 可测）。
 *
 * 核对结论（0.6.0 Task 5，基于当前树）：
 *  - 群聊**列表**与进入群聊收发是真链路：`CoreRepository.contactGroupConversations`
 *    → `conversations()` 过滤 kind=group，单聊/群聊共用 ChatPage；
 *  - 移动端类型化 FFI（WxlikeClient）**没有任何群相关写动作导出**（无建群/改名/成员管理）；
 *  - 通用 CoreHandle.dispatch 的桌面 execute 目录虽有建群命令，但移动端壳未接该通道，
 *    且**没有群改名客户端动作**（改名仅服务端平台路由，属后续任务）。
 *
 * 注意：本文件面向用户的文案与测试断言一律使用不带点号的自然语言（如「建群通道」
 * 「群改名通道」），避免被壳↔核契约校验器把人类可读文案误判为缺失的派发 action。
 *
 * 因此建群/改名在本 PR **不做半成品**：统一返回显式 [UnavailableReason]（NOT_IMPLEMENTED +
 * 延后原因），UI 渲染 [com.wxlike.mobile.ui.v2.pages.WxBlockedScreen]/Unavailable 占位，
 * 禁止假成功、假 toast 或伪造群资料。待 FFI/服务端通道就绪后，把本策略替换为真实 Repository
 * 调用即可，UI 状态机结构不变。
 */
object GroupManagePolicy {

    enum class GroupManageAction { CREATE_GROUP, RENAME_GROUP }

    data class UnavailableReason(
        val code: String,
        val feature: String,
        val reason: String,
    )

    /** 返回某写操作当前是否可接真；本版本恒为 false（显式延后）。 */
    fun isSupported(action: GroupManageAction): Boolean = false

    /** 建群/改名的显式不可用原因（含功能名 + 延后原因），供占位屏与测试断言。 */
    fun unavailableReason(action: GroupManageAction): UnavailableReason = when (action) {
        GroupManageAction.CREATE_GROUP -> UnavailableReason(
            code = "NOT_IMPLEMENTED",
            feature = "创建群聊",
            reason = "移动端类型化 FFI 未导出建群通道，且缺成员选择 UI；0.6.0 延后，不展示伪造建群成功。",
        )

        GroupManageAction.RENAME_GROUP -> UnavailableReason(
            code = "NOT_IMPLEMENTED",
            feature = "修改群名称",
            reason = "移动端 FFI 无群改名通道、客户端动作目录无改名入口；0.6.0 延后，不渲染可编辑假群名。",
        )
    }
}
