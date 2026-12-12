package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxDarkScreen
import com.wxlike.mobile.ui.v2.components.WxIconBtn
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxLineIcon

// C 组：小程序 / 搜索 / 扫一扫 / 文章 / 位置共享
//
// 真实度结论（与 artifacts/agent-reports/android-report.md 页面矩阵一致）：
// - MiniPage / SearchPage / ReadingPage / LocationPage：BLOCKED（45 个类型化 FFI 方法无入口，服务端无路由）。
// - ScanPage：BLOCKED（由扫码/同步代理接管；本轮按交接要求保持 HEAD 原样，不改动其取景/手电筒实现）。

/** 小程序（WxPage.MINI 路由）：BLOCKED。 */
@Composable
fun MiniPage(nav: WxNav) {
    WxBlockedScreen(
        title = "小程序",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 miniapp.* 方法（列表/启动/支付均未导出）；服务端无小程序路由；无小程序包与运行时媒体平面。",
        detail = "当前版本不渲染任何小程序条目，也不提供打开、收藏等操作。",
        blockedRows = listOf(
            "打开小程序" to "小程序运行时与包下载平面缺失，当前不可用",
            "最近使用" to "无小程序使用记录的 FFI/服务端存储，当前不可用",
        ),
    )
}

/** 搜索（WxPage.SEARCH 路由）：BLOCKED。 */
@Composable
fun SearchPage(nav: WxNav) {
    WxBlockedScreen(
        title = "搜索",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 search.* 全局搜索方法；服务端无搜索路由。friends()/conversations() 仅能拉全量列表，不构成全局搜索契约。",
        detail = "当前版本不渲染伪造的联系人/聊天记录/文章搜索结果。",
        blockedRows = listOf(
            "搜索联系人" to "无统一搜索 FFI/服务端路由，当前不可用",
            "搜索聊天记录" to "无消息全文检索 FFI/服务端路由，当前不可用",
            "搜索文章/公众号" to "无 article/official 搜索通道，当前不可用",
        ),
    )
}

/* ================================================================== 扫一扫（扫码/同步代理接管，本轮保持原样） */

@Composable
fun ScanPage(nav: WxNav) {
    val toast = LocalWxToast.current
    var torch by remember { mutableStateOf(false) }

    WxDarkScreen {
        Row(
            Modifier
                .fillMaxWidth()
                .height(44.dp)
                .padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            WxIconBtn(
                WxIcons.Nav.Back,
                "返回",
                tint = WxColor.white,
                size = 24.dp,
                onClick = { nav.pop() },
            )
        }

        Column(
            Modifier.weight(1f).fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            ScanFrame()
            Text(
                "将二维码放入框内，即可自动扫描",
                style = WxType.caption.copy(color = WxColor.white.copy(alpha = 0.6f)),
                modifier = Modifier.padding(top = 22.dp),
            )
        }

        Row(
            Modifier
                .fillMaxWidth()
                .navigationBarsPadding()
                .padding(bottom = 12.dp),
            horizontalArrangement = Arrangement.SpaceEvenly,
        ) {
            ScanAction(
                icon = WxIcons.Nav.Album,
                label = "相册",
                active = false,
                onClick = { toast("演示数据：相册扫码未接入（scan.* 未进 FFI 导出 EE-3）") },
            )
            ScanAction(
                icon = WxIcons.Nav.Flashlight,
                label = "手电筒",
                active = torch,
                onClick = {
                    torch = !torch
                    toast(if (torch) "手电筒已开启（本地演示）" else "手电筒已关闭（本地演示）")
                },
            )
        }
    }
}

@Composable
private fun ScanFrame() {
    Box(Modifier.size(260.dp)) {
        Canvas(Modifier.fillMaxSize()) {
            val len = 30.dp.toPx()
            val stroke = 3.dp.toPx()
            val color = WxColor.white
            // 左上
            drawLine(color, Offset(0f, 0f), Offset(len, 0f), stroke, StrokeCap.Round)
            drawLine(color, Offset(0f, 0f), Offset(0f, len), stroke, StrokeCap.Round)
            // 右上
            drawLine(color, Offset(size.width, 0f), Offset(size.width - len, 0f), stroke, StrokeCap.Round)
            drawLine(color, Offset(size.width, 0f), Offset(size.width, len), stroke, StrokeCap.Round)
            // 左下
            drawLine(color, Offset(0f, size.height), Offset(len, size.height), stroke, StrokeCap.Round)
            drawLine(color, Offset(0f, size.height), Offset(0f, size.height - len), stroke, StrokeCap.Round)
            // 右下
            drawLine(color, Offset(size.width, size.height), Offset(size.width - len, size.height), stroke, StrokeCap.Round)
            drawLine(color, Offset(size.width, size.height), Offset(size.width, size.height - len), stroke, StrokeCap.Round)
        }
    }
}

@Composable
private fun ScanAction(icon: ImageVector, label: String, active: Boolean, onClick: () -> Unit) {
    Column(
        modifier = Modifier
            .heightIn(min = 44.dp)
            .clickable(onClick = onClick)
            .padding(vertical = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        WxLineIcon(icon, tint = if (active) WxColor.green else WxColor.white, size = 24.dp)
        Spacer(Modifier.height(4.dp))
        Text(label, style = WxType.caption.copy(color = WxColor.white))
    }
}

/** 文章详情（WxPage.READING 路由）：BLOCKED。 */
@Composable
fun ReadingPage(nav: WxNav, id: String?) {
    WxBlockedScreen(
        title = "文章",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 article.* 方法（正文/评论/点赞均未导出）；服务端无文章路由；无图文媒体平面。",
        detail = "当前版本不渲染任何演示文章正文，也不提供评论、点赞等写操作。",
        blockedRows = listOf(
            "评论" to "评论缺 FFI article.comment 与服务端路由，当前不可用",
            "点赞/在看" to "点赞缺 FFI article.like 与服务端路由，当前不可用",
        ),
    )
}

/** 位置共享（WxPage.LOCATION 路由）：BLOCKED。 */
@Composable
fun LocationPage(nav: WxNav) {
    WxBlockedScreen(
        title = "位置共享",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 discovery.location.* 方法；服务端无位置/地图路由；无定位与实时位置媒体平面。",
        detail = "当前版本不渲染伪造的位置或共享会话，也不发起位置上报。",
        blockedRows = listOf(
            "发送位置" to "定位与地图平面缺失，当前不可用",
            "实时共享" to "无实时位置通道与 FFI 方法，当前不可用",
        ),
    )
}
