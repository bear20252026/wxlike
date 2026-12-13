package com.wxlike.mobile.ui.v2.pages.discover

import android.content.Context
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.navigation.WxDestination
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.WxType

/* ============================================================ D8 强类型目的地 */

/**
 * 发现线统一入口：复用 navigation 包的 sealed [WxDestination]（D8），
 * 由 WxNav.push(WxDestination) 适配到旧 WxPage 枚举栈，返回栈行为不变。
 * 发现线 11 个屏幕全部无参，禁止用裸 `String?` 区分 id。
 */
fun WxNav.openDiscover(destination: WxDestination) {
    push(destination)
}

/* ============================================================ 脚手架 */

/** 浅色页脚手架：WxScreen + 标准 WxNavBar（返回/标题/右侧动作）。 */
@Composable
fun DiscoverLightScaffold(
    title: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    actions: @Composable () -> Unit = {},
    content: @Composable () -> Unit,
) {
    WxScreen(bg = WxColor.page, modifier = modifier) {
        WxNavBar(title = title, onBack = onBack, right = { actions() })
        content()
    }
}

/** 深色沉浸页顶栏（视频号/直播）：返回 + 居中标题 + 右侧动作，白色图标文字。 */
@Composable
fun DiscoverDarkTopBar(
    title: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    actions: @Composable () -> Unit = {},
    titleCenter: Boolean = true,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .height(48.dp)
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(36.dp)
                .clip(CircleShape)
                .clickable(onClick = onBack),
            contentAlignment = Alignment.Center,
        ) {
            Icon(WxIcons.Nav.Back, contentDescription = "返回", tint = WxColor.white, modifier = Modifier.size(24.dp))
        }
        if (titleCenter) {
            Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.Center) {
                Text(title, color = WxColor.white, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
            }
        } else {
            Spacer(Modifier.weight(1f))
            Text(title, color = WxColor.white, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
            Spacer(Modifier.width(8.dp))
        }
        Row(verticalAlignment = Alignment.CenterVertically) { actions() }
    }
}

/* ============================================================ 四态渲染（D7 第 4 条：Loading/Empty/Failed/Unavailable） */

/**
 * 发现线统一四态主体。无 feed/live/music/game/mini/POI 接口的域默认 [DiscoverUiState.Unavailable]，
 * 写清缺失层；绝不以演示内容冒充。
 */
@Composable
fun DiscoverStateBody(
    state: DiscoverUiState,
    icon: ImageVector,
    title: String,
    modifier: Modifier = Modifier,
    dark: Boolean = false,
    onRetry: () -> Unit = {},
    readyContent: (@Composable () -> Unit)? = null,
) {
    val mainColor = if (dark) WxColor.white else WxColor.ink
    val subColor = if (dark) WxColor.ink3 else WxColor.ink2
    Box(modifier = modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        when (state) {
            is DiscoverUiState.Loading -> Column(horizontalAlignment = Alignment.CenterHorizontally) {
                CircularProgressIndicator(color = if (dark) WxColor.white else WxColor.green, modifier = Modifier.size(30.dp))
                Spacer(Modifier.height(12.dp))
                Text("加载中…", color = subColor, style = WxType.bodySm)
            }

            is DiscoverUiState.Empty -> Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                modifier = Modifier.padding(32.dp),
            ) {
                Icon(icon, contentDescription = null, tint = if (dark) WxColor.ink3 else WxColor.ink4, modifier = Modifier.size(44.dp))
                Spacer(Modifier.height(12.dp))
                Text(title, color = mainColor, style = WxType.rowTitleSm, fontWeight = FontWeight.Medium)
                Text("当前没有可展示的真实内容。", color = subColor, style = WxType.caption, textAlign = TextAlign.Center, modifier = Modifier.padding(top = 6.dp))
            }

            is DiscoverUiState.Failed -> Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                modifier = Modifier.padding(32.dp),
            ) {
                Icon(icon, contentDescription = null, tint = WxColor.red, modifier = Modifier.size(44.dp))
                Spacer(Modifier.height(12.dp))
                Text("加载失败", color = mainColor, style = WxType.rowTitleSm, fontWeight = FontWeight.Medium)
                Text(state.message, color = subColor, style = WxType.caption, textAlign = TextAlign.Center, modifier = Modifier.padding(top = 6.dp))
                Spacer(Modifier.height(14.dp))
                Box(
                    modifier = Modifier
                        .clip(RoundedCornerShape(16.dp))
                        .background(if (dark) WxColor.white else WxColor.green)
                        .clickable(onClick = onRetry)
                        .padding(horizontal = 20.dp, vertical = 8.dp),
                ) { Text("重试", color = if (dark) WxColor.ink else WxColor.white, style = WxType.smallButton) }
            }

            is DiscoverUiState.Unavailable -> DiscoverUnavailablePanel(
                icon = icon,
                title = title,
                missingLayer = state.missingLayer,
                dark = dark,
            )

            is DiscoverUiState.Ready -> if (readyContent != null) {
                readyContent()
            } else {
                Column(horizontalAlignment = Alignment.CenterHorizontally) {
                    Text("已加载 ${state.itemCount} 条", color = mainColor, style = WxType.bodySm)
                }
            }
        }
    }
}

/** 明确的「功能未接入 / 缺哪一层」阻塞面板（无接口页面的默认诚实空态）。 */
@Composable
fun DiscoverUnavailablePanel(
    icon: ImageVector,
    title: String,
    missingLayer: String,
    modifier: Modifier = Modifier,
    dark: Boolean = false,
) {
    val mainColor = if (dark) WxColor.white else WxColor.ink
    val subColor = if (dark) WxColor.ink3 else WxColor.ink2
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 28.dp, vertical = 40.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier
                .size(64.dp)
                .clip(CircleShape)
                .background(if (dark) WxColor.white.copy(alpha = 0.10f) else WxColor.field),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = null, tint = if (dark) WxColor.ink3 else WxColor.ink3, modifier = Modifier.size(32.dp))
        }
        Spacer(Modifier.height(14.dp))
        Text(title, color = mainColor, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.height(8.dp))
        Text(
            "该功能当前为真实骨架，数据/服务层尚未接入：",
            color = subColor,
            style = WxType.caption,
            textAlign = TextAlign.Center,
        )
        Spacer(Modifier.height(6.dp))
        Text(
            missingLayer,
            color = subColor,
            style = WxType.caption.copy(lineHeight = 17.sp),
            textAlign = TextAlign.Center,
        )
    }
}

/* ============================================================ 骨架小部件 */

/** 分区标题（如「推荐歌曲」）。 */
@Composable
fun DiscoverSectionTitle(text: String, modifier: Modifier = Modifier, trailing: (@Composable () -> Unit)? = null) {
    Row(
        modifier = modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text, color = WxColor.ink, fontSize = 17.sp, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
        trailing?.invoke()
    }
}

/** 灰色通栏分组带（看一看「推荐」）。 */
@Composable
fun DiscoverGrayBand(text: String, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .background(WxColor.page)
            .padding(horizontal = 16.dp, vertical = 7.dp),
    ) { Text(text, color = WxColor.section, style = WxType.section) }
}

/** 骨架占位块（无数据时的灰色圆角块，不含任何虚构内容）。 */
@Composable
fun DiscoverPlaceholderBox(modifier: Modifier = Modifier, label: String? = null) {
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(8.dp))
            .background(WxColor.field),
        contentAlignment = Alignment.Center,
    ) {
        if (label != null) Text(label, color = WxColor.ink3, style = WxType.caption, textAlign = TextAlign.Center, modifier = Modifier.padding(8.dp))
    }
}

/** 主页左侧细线彩色图标映射（仅引用 WxIcons 公共入口，D9）。 */
@Composable
fun DiscoverMainIcon(iconKey: String, modifier: Modifier = Modifier) {
    val (vector, tint) = when (iconKey) {
        "moments" -> WxIcons.Discover.Moments to WxColor.green
        "shortVideo" -> WxIcons.Discover.ShortVideo to WxColor.orange
        "live" -> WxIcons.Discover.Live to WxColor.red
        "scan" -> WxIcons.Discover.Scan to WxColor.blue
        "listen" -> WxIcons.Discover.Listen to WxColor.red
        "recommend" -> WxIcons.Discover.Recommend to WxColor.yellowRec
        "search" -> WxIcons.Discover.Search to WxColor.red
        "nearby" -> WxIcons.Discover.Nearby to WxColor.blue
        "game" -> WxIcons.Discover.Game to WxColor.tilePurple
        "miniProgram" -> WxIcons.Discover.MiniProgram to WxColor.purpleMini
        else -> WxIcons.Discover.MiniProgram to WxColor.ink3
    }
    Icon(vector, contentDescription = null, tint = tint, modifier = modifier)
}

/** 阻塞动作的轻提示（不做假成功）；由页面在点击回调里调用。 */
fun discoverToast(context: Context, message: String) {
    Toast.makeText(context, message, Toast.LENGTH_SHORT).show()
}
