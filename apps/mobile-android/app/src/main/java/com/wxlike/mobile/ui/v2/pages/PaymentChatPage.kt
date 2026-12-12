package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

/**
 * 支付消息（WxPage.PAY_CHAT 路由）：BLOCKED。
 * 支付/账单域无 commerce/pay FFI 方法，服务端无支付路由；
 * 不渲染伪造的 ¥20.00 / ¥3.88 支付通知。
 */
@Composable
fun PaymentChatPage(nav: WxNav) {
    WxBlockedScreen(
        title = "WxLike 支付",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 commerce/pay.* 方法（支付通知/账单/退款均未导出）；服务端无支付路由；无支付清算平面。",
        detail = "当前版本不渲染任何伪造支付账单或通知，也不模拟支付成功。",
        blockedRows = listOf(
            "支付通知列表" to "支付消息缺 FFI pay.messages 与服务端路由，当前不可用",
            "账单详情/退款" to "账单与退款缺 FFI pay.* 与清算平面，当前不可用",
        ),
    )
}
