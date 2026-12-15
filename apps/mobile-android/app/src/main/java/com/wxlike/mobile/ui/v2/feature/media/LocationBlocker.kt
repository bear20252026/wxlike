package com.wxlike.mobile.ui.v2.feature.media

/**
 * 位置能力阻塞说明（纯 Kotlin，可 JUnit）。
 *
 * 红线：服务端当前**没有 location 消息类型**（`msg.send` 仅支持 text/image/voice 等），
 * 因此“发送位置”绝不能伪造已发送；必须明确写出补齐所需的三件事。
 * “共享实时位置”依赖实时通道（长连接/位置广播），当前同样缺失。
 */
object LocationBlocker {

    /** “发送位置”在服务端补齐前的明确阻塞原因（写清需要的后端/渲染工作）。 */
    fun sendLocationBlockReason(): String =
        "当前服务端没有 location 消息类型，无法真实发送位置。补齐需要：\n" +
            "1) msg.send 新增 location kind（经纬度 + 地址 + 坐标体系）；\n" +
            "2) 消息落库与多端同步（history/推送）；\n" +
            "3) 聊天气泡渲染位置卡片（地图/缩略图/点击导航）。\n" +
            "在以上能力上线前，本操作不会伪造“已发送”。"

    /** “共享实时位置”的阻塞原因。 */
    fun realtimeLocationBlockReason(): String =
        "共享实时位置需要实时位置通道（长连接广播/会话级位置订阅与过期机制），" +
            "当前服务端与客户端均未接入，不会伪造共享会话。"

    /** 定位权限缺失时的提示。 */
    fun permissionDeniedReason(): String =
        "未获得定位权限：请在系统设置中允许精确/粗略位置后重试；本页不会使用假坐标。"
}
