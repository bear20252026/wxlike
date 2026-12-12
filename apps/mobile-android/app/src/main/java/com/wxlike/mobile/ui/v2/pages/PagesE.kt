package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

// E 组：服务（钱包）/ 收付款 / 转账 / 红包 / 音视频通话
//
// 真实度结论（与 artifacts/agent-reports/android-report.md 页面矩阵一致）：
// 资金与通话域在 45 个类型化 FFI 方法中均无入口，服务端也没有对应路由，
// 统一渲染 WxBlockedScreen：不渲染伪造余额/账单/金额/通话计时，写操作禁用并说明缺失层。

/** 服务（钱包，WxPage.WALLET 路由）：BLOCKED。 */
@Composable
fun WalletPage(nav: WxNav) {
    WxBlockedScreen(
        title = "服务",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 commerce/wallet.* 方法（余额/账单/收付款/理财/生活缴费均未导出）；服务端无支付与资金路由；无支付清算平面。",
        detail = "当前版本不渲染任何演示余额、账单或服务网格，也不发起任何资金操作。",
        blockedRows = listOf(
            "收付款" to "收付款缺 FFI pay.* 与支付清算平面，当前不可用",
            "钱包余额/账单" to "钱包缺 FFI wallet.* 与服务端路由，当前不可用",
            "金融理财/生活服务/交通出行/购物消费" to "这些服务均无 FFI 方法与服务端路由，当前不可用",
            "支付消息" to "支付消息缺支付域 FFI/路由，见支付消息页阻塞说明",
        ),
    )
}

/** 收付款（WxPage.PAY 路由）：BLOCKED。 */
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

/** 转账（WxPage.TRANSFER 路由）：BLOCKED。 */
@Composable
fun TransferPage(nav: WxNav) {
    WxBlockedScreen(
        title = "转账",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 transfer.* 方法；服务端无资金转账路由；无支付清算平面。",
        detail = "当前版本不渲染伪造转账金额，也不发起转账。",
        blockedRows = listOf(
            "发起转账" to "转账缺 FFI transfer.create 与服务端路由，当前不可用",
            "转账记录" to "转账记录缺 FFI transfer.history 与服务端路由，当前不可用",
        ),
    )
}

/** 红包（WxPage.REDPACKET 路由）：BLOCKED。 */
@Composable
fun RedPacketPage(nav: WxNav) {
    WxBlockedScreen(
        title = "红包",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 redpacket.* 方法；服务端无红包路由；无资金与媒体平面。",
        detail = "当前版本不渲染伪造红包金额/封面，也不发送或领取红包。",
        blockedRows = listOf(
            "发红包" to "发红包缺 FFI redpacket.create 与资金平面，当前不可用",
            "领取红包" to "领取缺 FFI redpacket.open 与服务端路由，当前不可用",
        ),
    )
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
