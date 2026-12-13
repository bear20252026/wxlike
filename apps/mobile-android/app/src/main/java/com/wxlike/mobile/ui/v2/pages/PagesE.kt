package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.pages.money.RedPacketCoverPage
import com.wxlike.mobile.ui.v2.pages.money.RedPacketFlowPage
import com.wxlike.mobile.ui.v2.pages.money.TransferFlowPage
import com.wxlike.mobile.ui.v2.pages.money.WalletPage as MoneyWalletPage

// E 组：服务（钱包）/ 收付款 / 转账 / 红包 / 音视频通话
//
// 资金域（钱包/转账/红包/封面）已接入真实 commerce FFI（见 ui/v2/pages/money/）：
// 金额全程字符串分、prepare→确认→create 两步、错误码来自服务端、红包金额只取 claim 返回。
// 收付款（付款码/扫码/收款）与音视频通话仍无 FFI/媒体平面，保持 WxBlockedScreen，不伪造。

/** 服务（钱包，WxPage.WALLET 路由）：真实余额 + 流水分页；充值/提现 BLOCKED。 */
@Composable
fun WalletPage(nav: WxNav) {
    MoneyWalletPage(nav)
}

/** 收付款（WxPage.PAY 路由）：BLOCKED（无 pay.* FFI 与支付清算平面）。 */
@Composable
fun PayPage(nav: WxNav) {
    WxBlockedScreen(
        title = "收付款",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 pay.* 方法（付款码/扫码支付/收款均未导出）；服务端无支付路由；无相机扫码与支付清算媒体平面。",
        detail = "当前版本不生成付款码，也不模拟支付成功。",
        blockedRows = listOf(
            "付款码" to "付款码缺 FFI pay.qr 与支付清算平面，当前不可用",
            "扫一扫付款" to "扫码支付缺 scan/pay FFI 与真机相机验证，当前不可用",
            "收款" to "收款缺 FFI pay.receive 与服务端路由，当前不可用",
        ),
    )
}

/**
 * 转账（WxPage.TRANSFER 路由）：真实 prepare→确认→create 流程。
 * @param arg 可选初始收款人 user_id（来自个人资料“转账”或聊天“+”面板解析出的 peer）。
 */
@Composable
fun TransferPage(nav: WxNav, arg: String? = null) {
    TransferFlowPage(nav, arg)
}

/**
 * 红包（WxPage.REDPACKET 路由）。
 * @param arg `covers` 打开“我的红包封面”；否则视为 conversation_id 进入发红包流程。
 */
@Composable
fun RedPacketPage(nav: WxNav, arg: String? = null) {
    if (arg == "covers") {
        RedPacketCoverPage(nav)
    } else {
        RedPacketFlowPage(nav, arg)
    }
}

/** 音视频通话（WxPage.CALL 路由）：BLOCKED。 */
@Composable
fun CallPage(nav: WxNav) {
    WxBlockedScreen(
        title = "通话",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 call/rtc.* 方法（呼叫/接听/信令均未导出）；服务端无通话信令路由；无 WebRTC/音视频媒体平面。",
        detail = "当前版本不模拟通话计时、接通或挂断成功。",
        blockedRows = listOf(
            "发起语音/视频通话" to "通话缺 FFI call.* 与音视频媒体平面，当前不可用",
            "通话设置" to "通话偏好无设置持久化 FFI/路由，当前不可用",
        ),
    )
}
