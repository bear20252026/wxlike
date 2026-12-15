package com.wxlike.mobile.ui.v2.pages

import androidx.compose.runtime.Composable
import com.wxlike.mobile.ui.v2.WxNav

// F 组：朋友圈主页 / 小店与卡包 / 贴图作品
//
// 真实度结论（与 artifacts/agent-reports/android-report.md 页面矩阵一致）：
// 三个域在 45 个类型化 FFI 方法中均无入口，服务端也没有对应路由，
// 统一渲染 WxBlockedScreen，不渲染伪造条目，写操作禁用并说明缺失层。

/** 朋友圈主页（WxPage.MOMENTS_HOME 路由）：BLOCKED。 */
@Composable
fun MomentsHomePage(nav: WxNav) {
    WxBlockedScreen(
        title = "朋友圈",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 moment.* 方法（动态/点赞/评论/发布均未导出）；服务端无 moment 路由；无图片/视频媒体平面。",
        detail = "当前版本不渲染任何朋友圈动态，也不提供发布、点赞、评论等写操作。",
        blockedRows = listOf(
            "发布朋友圈" to "发布缺 FFI moment.create 与媒体上传平面，当前不可用",
            "点赞/评论" to "互动缺 FFI moment.like/comment 与服务端路由，当前不可用",
        ),
    )
}

/** 小店与卡包（WxPage.SHOP_CARDS 路由）：BLOCKED。 */
@Composable
fun ShopCardsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "小店与卡包",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 shop/card.* 方法（商品/订单/卡券/核销均未导出）；服务端无电商与卡券路由；无商品/支付媒体平面。",
        detail = "当前版本不渲染任何商品、订单或卡券，也不发起下单、领取或核销。",
        blockedRows = listOf(
            "浏览商品/下单" to "电商缺 FFI shop.* 与支付清算平面，当前不可用",
            "卡券领取/核销" to "卡包缺 FFI card.* 与服务端路由，当前不可用",
        ),
    )
}

/** 贴图作品（WxPage.STICKER_WORK 路由）：BLOCKED。 */
@Composable
fun StickerWorkPage(nav: WxNav) {
    WxBlockedScreen(
        title = "贴图作品",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 sticker.* 方法（创作/上传/下载均未导出）；服务端无表情资源路由；无图片创作与资源媒体平面。",
        detail = "当前版本不渲染任何伪造贴图作品，也不提供上传、添加等写操作。",
        blockedRows = listOf(
            "创作贴图" to "创作与上传缺媒体平面及 FFI sticker.create，当前不可用",
            "添加到表情" to "添加缺 FFI sticker.add 与服务端路由，当前不可用",
        ),
    )
}
