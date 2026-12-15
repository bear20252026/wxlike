package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 其余页统一的「诚实降级」占位（0.6.0 Task 5）。
 *
 * 凡当前 Android 客户端**没有真实数据通道**的功能页，一律渲染本组件，而不是：
 *  - 假成功 toast / 假写操作；
 *  - 生产代码读取任何假数据入口（本地模拟实现 / 演示数据集 / 测试夹具）；
 *  - 渲染伪造列表/群成员/通话画面。
 *
 * 占位必须包含：[featureName] 功能名 + [deferredReason] 延后原因（含缺失层/后续任务），
 * 视觉复用 [WxBlockedScreen]（v2 基线样式，不引入新配色）。待真实 Repository/FFI 通道就绪后，
 * 把对应 WxNav 分支替换为真实 Screen 即可，本组件保留给仍未接真的页面。
 *
 * @param featureName 功能名（如「音视频通话」「小程序安装」）。
 * @param deferredReason 显式延后原因（NOT_IMPLEMENTED / 501 Unavailable / 缺哪一层）。
 * @param onBack 返回回调（通常 nav::pop）。
 * @param detail 可选补充说明（默认给出「不展示演示数据、不产生伪造成功」承诺）。
 */
@Composable
fun UnavailableScreen(
    featureName: String,
    deferredReason: String,
    onBack: () -> Unit,
    detail: String? = null,
) {
    WxBlockedScreen(
        title = featureName,
        onBack = onBack,
        missingLayer = "当前版本未接入（Unavailable / NOT_IMPLEMENTED）：$deferredReason",
        detail = detail ?: "该能力在 0.6.0 延后：不展示演示数据，也不产生伪造的成功操作；" +
            "待 FFI/服务端/媒体平面通道就绪后开放。",
    )
}

/** 带 [WxNav] 的便捷重载，供 WxNav 分支直接调用。 */
@Composable
fun UnavailableScreen(
    featureName: String,
    deferredReason: String,
    nav: WxNav,
    detail: String? = null,
) {
    UnavailableScreen(
        featureName = featureName,
        deferredReason = deferredReason,
        onBack = { nav.pop() },
        detail = detail,
    )
}
