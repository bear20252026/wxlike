package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxPage
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.components.WxCard
import com.wxlike.mobile.ui.v2.components.WxCell
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxHomeTopBar
import com.wxlike.mobile.ui.v2.components.WxPhoto
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxTabBar
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.components.WxBrandIcons
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxLineIcon
import com.wxlike.mobile.ui.v2.data.WxArticle
import com.wxlike.mobile.ui.v2.data.WxMoment
import com.wxlike.mobile.ui.v2.data.WxVideo
import com.wxlike.mobile.ui.v2.data.wxArticles
import com.wxlike.mobile.ui.v2.data.wxMoments
import com.wxlike.mobile.ui.v2.data.wxPeople
import com.wxlike.mobile.ui.v2.data.wxVideos
// B 组：订阅号 / 发现 / 动态 / 短视频（负责人：子代理 B）
//
// 数据状态（依据 docs/ui-v2-contract-matrix.md）：
// - DiscoverPage：MISSING（DEMO-ONLY 纯本地导航枢纽），无后端契约需求，全部入口可跳转。
// - MomentsPage：PARTIAL（EE-2：moment.* 未进 cmd catalog / FFI 导出），演示数据 + 本地点赞态。
// - ChannelsPage：PARTIAL（EE-2：video.feed 未进 catalog / FFI；播放暂停为纯本地交互）。
// - OfficialPage：PARTIAL（EE-2：article.* 未进 catalog / FFI；server 端点已有，客户端无封装）。

/* ================================================================== 发现 */

/**
 * 发现（03 发现，v3 1:1 还原）：纯本地导航枢纽，无后端契约。
 * 顶栏居中「发现」+ 搜索 / 加号；4 个满宽白色分组（组间 8dp page 间隙），底部 WxTabBar。
 * 有真实路由的行保持原跳转；无后台入口的行（直播 / 听一听 / 推荐 / 附近的人 / 游戏）给演示 toast。
 */
@Composable
fun DiscoverPage(nav: WxNav) {
    val toast = LocalWxToast.current
    WxScreen {
        WxHomeTopBar(
            title = "发现",
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { nav.push(WxPage.SEARCH) },
                    icon = WxIcons.Nav.Search,
                    iconTint = WxColor.ink,
                    iconSize = 24.dp,
                    contentDescription = "搜索",
                )
                WxButtons.WxNavIconButton(
                    onClick = { toast("演示模式，未接入后端") },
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
                    onClick = { nav.push(WxPage.MOMENTS_HOME) },
                    divider = true,
                )
                DiscoverRow(
                    label = "短视频",
                    icon = { WxLineIcon(WxIcons.Discover.ShortVideo, tint = WxColor.orange, size = 18.dp) },
                    trailing = { DiscoverVideoBars() },
                    onClick = { nav.push(WxPage.CHANNELS) },
                    divider = true,
                )
                DiscoverRow(
                    label = "直播",
                    icon = { WxLineIcon(WxIcons.Discover.Live, tint = WxColor.red, size = 18.dp) },
                    onClick = { toast("演示模式，未接入后端") },
                    divider = false,
                )
            }

            Spacer(Modifier.height(8.dp))

            // 分组二：扫一扫 / 听一听
            DiscoverGroup {
                DiscoverRow(
                    label = "扫一扫",
                    icon = { WxLineIcon(WxIcons.Discover.Scan, tint = WxColor.blue, size = 18.dp) },
                    onClick = { nav.push(WxPage.SCAN) },
                    divider = true,
                )
                DiscoverRow(
                    label = "听一听",
                    icon = { WxLineIcon(WxIcons.Discover.Listen, tint = WxColor.red, size = 18.dp) },
                    onClick = { toast("演示模式，未接入后端") },
                    divider = false,
                )
            }

            Spacer(Modifier.height(8.dp))

            // 分组三：推荐 / 搜索
            DiscoverGroup {
                DiscoverRow(
                    label = "推荐",
                    icon = { WxLineIcon(WxIcons.Discover.Recommend, tint = WxColor.yellowRec, size = 18.dp) },
                    onClick = { toast("演示模式，未接入后端") },
                    divider = true,
                )
                DiscoverRow(
                    label = "搜索",
                    icon = { WxLineIcon(WxIcons.Discover.Search, tint = WxColor.red, size = 18.dp) },
                    onClick = { nav.push(WxPage.SEARCH) },
                    divider = false,
                )
            }

            Spacer(Modifier.height(8.dp))

            // 分组四：附近的人 / 游戏 / 小程序
            DiscoverGroup {
                DiscoverRow(
                    label = "附近的人",
                    icon = { WxLineIcon(WxIcons.Discover.Nearby, tint = WxColor.blue, size = 18.dp) },
                    onClick = { toast("演示模式，未接入后端") },
                    divider = true,
                )
                DiscoverRow(
                    label = "游戏",
                    icon = { WxBrandIcons.WxDiscoverGameIcon(iconSize = 18.dp) },
                    onClick = { toast("演示模式，未接入后端") },
                    divider = true,
                )
                DiscoverRow(
                    label = "小程序",
                    icon = { WxLineIcon(WxIcons.Discover.MiniProgram, tint = WxColor.purpleMini, size = 18.dp) },
                    onClick = { nav.push(WxPage.MINI) },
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

/* ================================================================== 动态（MomentsPage · v3 重排） */

/**
 * 动态（WxPage.MOMENTS 路由）：250dp 纯灰封面 + 40dp 头像压右下角；下方 WxCard 动态列表。
 * PARTIAL（EE-2）：moment.* 未进 FFI 导出；演示数据 + 本地点赞态，评论 / 拍摄仅 toast。
 */
@Composable
fun MomentsPage(nav: WxNav) {
    val toast = LocalWxToast.current
    val likedMoments = remember { mutableStateMapOf<String, Boolean>() }

    WxScreen {
        WxTopBar(
            title = "动态",
            onBack = { nav.pop() },
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { toast("演示模式，未接入后端") },
                    icon = WxIcons.Moments.Camera,
                    iconTint = WxColor.ink,
                    iconSize = 24.dp,
                    contentDescription = "拍摄",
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
            // 顶部封面：250dp 纯灰块（等价 WxPlaceholder），头像 40dp 压在封面右下角 12dp 内
            Box(
                Modifier
                    .fillMaxWidth()
                    .height(250.dp),
            ) {
                WxPhoto(
                    seed = 0,
                    modifier = Modifier.fillMaxSize(),
                    corner = 0.dp,
                )
                Box(
                    Modifier
                        .align(Alignment.BottomEnd)
                        .padding(12.dp),
                ) {
                    WxAvatar(
                        size = 40.dp,
                        radius = 6.dp,
                        modifier = Modifier.border(2.dp, WxColor.white, RoundedCornerShape(6.dp)),
                    )
                }
            }

            Spacer(Modifier.height(10.dp))

            if (wxMoments.isEmpty()) {
                // 空数据兜底：两条中性演示文案（不出现第三方品牌）
                WxCard {
                    Text(
                        "暂无动态，下拉刷新可查看演示内容。",
                        style = WxType.body.copy(fontSize = 15.sp),
                        modifier = Modifier.padding(12.dp),
                    )
                }
                Spacer(Modifier.height(10.dp))
                WxCard {
                    Text(
                        "演示数据仅用于版式还原，不会上传或发布。",
                        style = WxType.body.copy(fontSize = 15.sp),
                        modifier = Modifier.padding(12.dp),
                    )
                }
                Spacer(Modifier.height(10.dp))
            } else {
                wxMoments.forEachIndexed { index, moment ->
                    WxCard {
                        MomentCard(
                            moment = moment,
                            liked = likedMoments[moment.id] == true,
                            onToggleLike = {
                                likedMoments[moment.id] = likedMoments[moment.id] != true
                            },
                            onComment = { toast("演示模式，未接入后端") },
                        )
                    }
                    if (index != wxMoments.lastIndex) {
                        Spacer(Modifier.height(10.dp))
                    }
                }
                Spacer(Modifier.height(10.dp))
            }
        }
    }
}

@Composable
private fun MomentCard(
    moment: WxMoment,
    liked: Boolean,
    onToggleLike: () -> Unit,
    onComment: () -> Unit,
) {
    val author = wxPeople.firstOrNull { it.id == moment.authorId }
        ?: wxPeople.firstOrNull { it.name == moment.authorId }
    val authorName = author?.name ?: moment.authorId

    Column(Modifier.padding(12.dp)) {
        Row(verticalAlignment = Alignment.Top) {
            WxAvatar(name = authorName, size = 40.dp, radius = 6.dp)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(
                    authorName,
                    style = WxType.rowTitle.copy(
                        fontSize = 16.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = WxColor.ink,
                    ),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    moment.text,
                    style = WxType.body.copy(fontSize = 15.sp, lineHeight = 22.sp),
                    maxLines = 6,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.padding(top = 4.dp),
                )
            }
        }

        // 三张 1:1 灰块配图（8dp 间距、圆角 4）
        Row(
            Modifier
                .fillMaxWidth()
                .padding(top = 10.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            repeat(3) { index ->
                WxPhoto(
                    seed = index,
                    modifier = Modifier
                        .weight(1f)
                        .aspectRatio(1f),
                    corner = 4.dp,
                )
            }
        }

        Row(
            Modifier
                .fillMaxWidth()
                .padding(top = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                moment.whenText,
                style = WxType.caption,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            MomentActionBlock(
                icon = WxIcons.Moments.ChatBubble,
                count = moment.comments.size,
                active = false,
                onClick = onComment,
            )
            Spacer(Modifier.width(8.dp))
            MomentActionBlock(
                icon = WxIcons.Shop.Heart,
                count = moment.likes.size + if (liked) 1 else 0,
                active = liked,
                onClick = onToggleLike,
            )
        }
    }
}

/** 评论 / 点赞灰色操作块：24dp 灰底方块 + 12sp 计数。 */
@Composable
private fun MomentActionBlock(
    icon: ImageVector,
    count: Int,
    active: Boolean,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier.clickable(onClick = onClick),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            Modifier
                .size(24.dp)
                .clip(RoundedCornerShape(4.dp))
                .background(WxColor.field),
            contentAlignment = Alignment.Center,
        ) {
            WxLineIcon(
                icon = icon,
                tint = if (active) WxColor.red else WxColor.ink3,
                size = 14.dp,
            )
        }
        Spacer(Modifier.width(4.dp))
        Text(
            count.toString(),
            style = WxType.caption.copy(
                fontSize = 12.sp,
                color = if (active) WxColor.red else WxColor.ink3,
            ),
        )
    }
}

/* ================================================================== 短视频（ChannelsPage · v3 双列卡片流） */

/**
 * 短视频（WxPage.CHANNELS 路由）：32dp 搜索框 + 双列 9:16 灰块卡片流。
 * PARTIAL（EE-2）：video.feed 未进 FFI 导出；卡片点击仅 toast，不伪造播放。
 */
@Composable
fun ChannelsPage(nav: WxNav) {
    val toast = LocalWxToast.current

    WxScreen {
        WxTopBar(
            title = "短视频",
            onBack = { nav.pop() },
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { toast("演示模式，未接入后端") },
                    icon = WxIcons.Nav.More,
                    iconTint = WxColor.ink,
                    iconSize = 24.dp,
                    contentDescription = "更多",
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
            // 顶部 32dp 搜索框（field 底）
            Box(Modifier.padding(horizontal = 8.dp, vertical = 8.dp)) {
                WxButtons.WxSearchFieldV3(
                    value = "",
                    onValueChange = {},
                    modifier = Modifier.fillMaxWidth(),
                    hint = "搜索",
                    height = 32.dp,
                    bg = WxColor.field,
                    centered = true,
                    onClick = { nav.push(WxPage.SEARCH) },
                )
            }

            Column(
                Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 8.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                wxVideos.chunked(2).forEach { rowVideos ->
                    Row(
                        Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        rowVideos.forEach { video ->
                            ChannelCard(
                                video = video,
                                modifier = Modifier.weight(1f),
                                onClick = { toast("演示模式，未接入后端") },
                            )
                        }
                        if (rowVideos.size == 1) {
                            Spacer(Modifier.weight(1f))
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
            }
        }
    }
}

@Composable
private fun ChannelCard(
    video: WxVideo,
    modifier: Modifier = Modifier,
    onClick: () -> Unit,
) {
    Column(modifier = modifier.clickable(onClick = onClick)) {
        Box(
            Modifier
                .fillMaxWidth()
                .aspectRatio(9f / 16f)
                .clip(RoundedCornerShape(8.dp)),
        ) {
            WxPhoto(
                seed = video.seed,
                modifier = Modifier.fillMaxSize(),
                corner = 8.dp,
            )
            // 底部渐变压暗，保证左下白色播放量可读
            Box(
                Modifier
                    .align(Alignment.BottomStart)
                    .fillMaxWidth()
                    .height(26.dp)
                    .background(
                        Brush.verticalGradient(
                            listOf(Color.Transparent, WxColor.mask),
                        ),
                    ),
            )
            Text(
                video.likes,
                style = WxType.caption.copy(fontSize = 11.sp, color = WxColor.white),
                maxLines = 1,
                modifier = Modifier
                    .align(Alignment.BottomStart)
                    .padding(start = 6.dp, bottom = 4.dp),
            )
        }
        Spacer(Modifier.height(6.dp))
        Text(
            video.title,
            style = WxType.rowTitle.copy(fontSize = 14.sp, color = WxColor.ink),
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        Spacer(Modifier.height(2.dp))
        Text(
            video.author,
            style = WxType.caption.copy(fontSize = 12.sp),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/* ================================================================== 订阅号（OfficialPage · v3 49dp 行列表） */

/**
 * 订阅号（WxPage.OFFICIAL 路由）：白卡 49dp 行，40dp 头像 + 名称 + 最后一条消息 + 右上时间。
 * PARTIAL（EE-2）：article.* 未进 FFI 导出；点击进入 CHAT（演示会话）。
 */
@Composable
fun OfficialPage(nav: WxNav) {
    val toast = LocalWxToast.current
    val groups = remember {
        wxArticles.groupBy { it.author }.map { (author, articles) ->
            OfficialAuthorGroup(author = author, latest = articles.first())
        }
    }

    WxScreen {
        WxTopBar(
            title = "订阅号",
            onBack = { nav.pop() },
            actions = {
                WxButtons.WxNavIconButton(
                    onClick = { toast("演示模式，未接入后端") },
                    icon = WxIcons.Nav.PlusCircle,
                    iconTint = WxColor.ink,
                    iconSize = 24.dp,
                    contentDescription = "添加订阅号",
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
            Spacer(Modifier.height(8.dp))
            WxCard {
                groups.forEachIndexed { index, group ->
                    OfficialAuthorRow(group) {
                        nav.push(WxPage.CHAT, group.author)
                    }
                    if (index != groups.lastIndex) {
                        WxDivider(insetStart = 68.dp)
                    }
                }
            }
            Spacer(Modifier.height(8.dp))
            Text(
                "演示数据，订阅号消息能力未接入后端",
                style = WxType.caption,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 16.dp, vertical = 4.dp),
            )
            Spacer(Modifier.height(8.dp))
        }
    }
}

private data class OfficialAuthorGroup(
    val author: String,
    val latest: WxArticle,
)

@Composable
private fun OfficialAuthorRow(group: OfficialAuthorGroup, onClick: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(49.dp)
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        WxAvatar(size = 40.dp, radius = 6.dp)
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text(
                    group.author,
                    style = WxType.rowTitle.copy(fontSize = 17.sp),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                Text(
                    group.latest.whenText,
                    style = WxType.caption.copy(fontSize = 12.sp),
                    maxLines = 1,
                    modifier = Modifier.padding(start = 8.dp),
                )
            }
            Text(
                group.latest.title,
                style = WxType.rowSub.copy(fontSize = 14.sp),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.padding(top = 3.dp),
            )
        }
    }
}
