package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxBrandIcons
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxHomeTopBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTabBar
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxLineIcon

// B 组：发现 / 动态 / 短视频 / 订阅号
//
// 真实度结论（与 artifacts/agent-reports/android-report.md 页面矩阵一致）：
// - DiscoverPage：PARTIAL（纯导航枢纽，跳转真实路由；其目的地多为 BLOCKED）。
// - MomentsPage：BLOCKED（FFI 无 moment.*，服务端无路由，无媒体平面）。
// - ChannelsPage：BLOCKED（FFI 无 video/channels.*，服务端无路由，无视频平面）。
// - OfficialPage：BLOCKED（FFI 无 official/article.*，服务端无订阅号路由）。

/* ================================================================== 发现 */

/**
 * 发现（03 发现，v3 1:1 还原）：纯导航枢纽，无后端数据。
 * 顶栏居中「发现」+ 搜索 / 加号；4 个满宽白色分组（组间 8dp page 间隙），底部 WxTabBar。
 * 有对应页面的行保持跳转（目标页自行渲染真实/阻塞态）；无通道的入口点击只给具体缺失层原因。
 */
@Composable
fun DiscoverPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen {
        WxHomeTopBar(
            title = "发现",
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { nav.push(WxDestination.Search) },
                    icon = WxIcons.Nav.Search,
                    iconTint = WxColor.ink,
                    iconSize = 24.dp,
                    contentDescription = "搜索",
                )
                WxButtons.WxNavIconButton(
                    onClick = { toast("发现页快捷菜单未接入：扫一扫/收付款等入口请使用下方分组或首页「+」") },
                    icon = WxIcons.Nav.PlusCircle,
                    iconTint = WxColor.ink,
                    iconSize = 24.dp,
                    contentDescription = "添加",
                )
            },
        )

        Column(
            Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .background(WxColor.page),
        ) {
            // 分组一：动态 / 短视频 / 直播
            DiscoverGroup {
                DiscoverRow(
                    label = "动态",
                    icon = { WxBrandIcons.WxDiscoverMomentsIcon(iconSize = 18.dp) },
                    onClick = { nav.push(WxDestination.MeMoments) },
                    divider = true,
                )
                DiscoverRow(
                    label = "短视频",
                    icon = { WxLineIcon(WxIcons.Discover.ShortVideo, tint = WxColor.orange, size = 18.dp) },
                    trailing = { DiscoverVideoBars() },
                    onClick = { nav.push(WxDestination.DiscoverChannels) },
                    divider = true,
                )
                DiscoverRow(
                    label = "直播",
                    icon = { WxLineIcon(WxIcons.Discover.Live, tint = WxColor.red, size = 18.dp) },
                    onClick = { toast("直播未接入：FFI 无 live/rtc 方法，服务端无直播路由，无音视频媒体平面") },
                    divider = false,
                )
            }

            Spacer(Modifier.height(8.dp))

            // 分组二：扫一扫 / 听一听
            DiscoverGroup {
                DiscoverRow(
                    label = "扫一扫",
                    icon = { WxLineIcon(WxIcons.Discover.Scan, tint = WxColor.blue, size = 18.dp) },
                    onClick = { nav.push(WxDestination.DiscoverScan) },
                    divider = true,
                )
                DiscoverRow(
                    label = "听一听",
                    icon = { WxLineIcon(WxIcons.Discover.Listen, tint = WxColor.red, size = 18.dp) },
                    onClick = { toast("听一听未接入：FFI 无音频/推荐方法，服务端无路由，无音频媒体平面") },
                    divider = false,
                )
            }

            Spacer(Modifier.height(8.dp))

            // 分组三：推荐 / 搜索
            DiscoverGroup {
                DiscoverRow(
                    label = "推荐",
                    icon = { WxLineIcon(WxIcons.Discover.Recommend, tint = WxColor.yellowRec, size = 18.dp) },
                    onClick = { toast("推荐未接入：FFI 无推荐/feed 方法，服务端无推荐路由") },
                    divider = true,
                )
                DiscoverRow(
                    label = "搜索",
                    icon = { WxLineIcon(WxIcons.Discover.Search, tint = WxColor.red, size = 18.dp) },
                    onClick = { nav.push(WxDestination.Search) },
                    divider = false,
                )
            }

            Spacer(Modifier.height(8.dp))

            // 分组四：附近的人 / 游戏 / 小程序
            DiscoverGroup {
                DiscoverRow(
                    label = "附近的人",
                    icon = { WxLineIcon(WxIcons.Discover.Nearby, tint = WxColor.blue, size = 18.dp) },
                    onClick = { toast("附近的人未接入：FFI 无 location/discovery 方法，服务端无路由，无定位平面") },
                    divider = true,
                )
                DiscoverRow(
                    label = "游戏",
                    icon = { WxBrandIcons.WxDiscoverGameIcon(iconSize = 18.dp) },
                    onClick = { toast("游戏未接入：FFI 无游戏/小程序运行时方法，服务端无路由") },
                    divider = true,
                )
                DiscoverRow(
                    label = "小程序",
                    icon = { WxLineIcon(WxIcons.Discover.MiniProgram, tint = WxColor.purpleMini, size = 18.dp) },
                    onClick = { nav.push(WxDestination.DiscoverMini) },
                    divider = false,
                )
            }

            Spacer(Modifier.height(8.dp))
        }

        WxTabBar(active = WxPage.DISCOVER, onSelect = { nav.switchTab(it) })
    }
}

/** 满宽白色分组容器（组间间隙由调用方放 8dp Spacer）。 */
@Composable
private fun DiscoverGroup(content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.card),
        content = content,
    )
}

/** 分组内一行：WxCell（无自带分割线）+ 可选 53dp inset 分割线（对齐文案左缘，PIL 实测 x≈84~88px）。 */
@Composable
private fun DiscoverRow(
    label: String,
    icon: @Composable () -> Unit,
    onClick: () -> Unit,
    divider: Boolean,
    trailing: (@Composable RowScope.() -> Unit)? = null,
) {
    WxCell(
        label = label,
        icon = icon,
        trailing = trailing,
        onClick = onClick,
        border = false,
    )
    if (divider) {
        WxDivider(insetStart = 53.dp)
    }
}

/** 短视频行右侧两条 #CED4DA 占位灰条（稿面一长一短：上 120dp / 下 96dp、高 7dp、间距 6dp、圆角 3.5dp，IC-03-18）。 */
@Composable
private fun DiscoverVideoBars() {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Box(
            Modifier
                .width(120.dp)
                .height(7.dp)
                .clip(RoundedCornerShape(3.5.dp))
                .background(WxColor.placeholder),
        )
        Box(
            Modifier
                .width(96.dp)
                .height(7.dp)
                .clip(RoundedCornerShape(3.5.dp))
                .background(WxColor.placeholder),
        )
    }
}

/* ================================================================== 动态（朋友圈） */

/**
 * 动态（WxPage.MOMENTS 路由）：BLOCKED。
 * FFI 无 moment.* 方法（动态列表/点赞/评论/发布均未导出），服务端无 moment 路由，
 * 且无图片/视频媒体平面；不渲染任何伪造动态条目，写操作禁用并说明原因。
 */
@Composable
fun MomentsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "动态",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 moment.* 方法（动态/点赞/评论/发布均未导出）；服务端无 moment 路由；无图片/视频媒体平面。",
        detail = "当前版本不渲染任何朋友圈条目，也不提供点赞、评论、发布等写操作。",
        blockedRows = listOf(
            "发布动态" to "发布动态缺 FFI moment.create 与媒体上传平面，当前不可用",
            "点赞" to "点赞缺 FFI moment.like 与服务端路由，当前不可用",
            "评论" to "评论缺 FFI moment.comment 与服务端路由，当前不可用",
        ),
    )
}

/* ================================================================== 短视频（视频号） */

/**
 * 短视频（WxPage.CHANNELS 路由）：BLOCKED。
 * FFI 无 video.feed / channels.* 方法，服务端无视频号路由，无视频媒体平面与播放管线。
 */
@Composable
fun ChannelsPage(nav: WxNav) {
    WxBlockedScreen(
        title = "短视频",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 video.feed / channels.* 方法；服务端无视频号路由；无视频媒体平面与播放管线。",
        detail = "当前版本不渲染任何视频条目，也不提供播放、点赞、关注等操作。",
        blockedRows = listOf(
            "播放视频" to "视频播放缺媒体平面与 FFI 拉流方法，当前不可用",
            "关注视频号" to "关注缺 FFI channels.follow 与服务端路由，当前不可用",
        ),
    )
}

/* ================================================================== 订阅号 */

/**
 * 订阅号（WxPage.OFFICIAL 路由）：BLOCKED。
 * FFI 无 official/account/article.* 方法，服务端无订阅号与文章路由，无图文媒体平面。
 */
@Composable
fun OfficialPage(nav: WxNav) {
    WxBlockedScreen(
        title = "订阅号",
        onBack = { nav.pop() },
        missingLayer = "FFI 无 official/account/article.* 方法；服务端无订阅号/文章路由；无图文媒体平面。",
        detail = "当前版本不渲染任何订阅号或文章条目，也不提供关注、阅读等操作。",
        blockedRows = listOf(
            "关注订阅号" to "关注缺 FFI official.follow 与服务端路由，当前不可用",
            "打开文章" to "文章正文缺 FFI article.get 与服务端路由，当前不可用",
        ),
    )
}
