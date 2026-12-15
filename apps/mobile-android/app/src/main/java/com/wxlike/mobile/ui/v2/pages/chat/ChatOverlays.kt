package com.wxlike.mobile.ui.v2.pages.chat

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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxIconsV4

/** 聊天历史加载失败：展示真实错误原因（含 FFI 错误码/服务端 message）与重试。 */
@Composable
internal fun ChatHistoryErrorPane(message: String, onRetry: () -> Unit) {
    Box(
        modifier = Modifier.fillMaxSize().background(WxColor.pageBg),
        contentAlignment = Alignment.Center,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 32.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                "聊天记录加载失败",
                style = WxType.rowTitleSm.copy(fontWeight = FontWeight.Medium, color = WxColor.red),
            )
            Text(
                message.ifBlank { "未知错误" },
                style = WxType.caption.copy(color = WxColor.ink2, lineHeight = 16.sp),
                textAlign = TextAlign.Center,
                modifier = Modifier.padding(top = 10.dp),
            )
            Spacer(Modifier.height(20.dp))
            WxButtons.WxGreenButton(
                text = "重试",
                onClick = onRetry,
                modifier = Modifier.width(140.dp),
            )
        }
    }
}

/* ---------------- v4 聊天页私有控件（组件库未覆盖的稿面布局；颜色一律走 WxColor 令牌） ---------------- */

internal val CHAT_NAV_H = 48.dp
internal val CHAT_NAV_SIDE = 16.dp
internal val CHAT_NAV_BACK_ICON = 20.dp
internal val CHAT_NAV_RIGHT_ICON = 22.dp
internal val CHAT_NAV_TOUCH = 32.dp
internal val CHAT_CAPSULE_W = 46.dp
internal val CHAT_CAPSULE_H = 22.dp
internal val CHAT_CAPSULE_R = 11.dp
internal val CHAT_SPEAKER_ICON = 14.dp
internal val CHAT_HOME_SAFE_H = 20.7.dp
internal val CHAT_INDICATOR_W = 118.dp
internal val CHAT_INDICATOR_H = 4.dp
internal val CHAT_INDICATOR_BOTTOM = 10.dp
internal val CHAT_LIST_V_PAD = 8.dp
internal val CHAT_EMPTY_V_PAD = 40.dp

// 02 附件面板稿面实测：面板总高 319dp、左 padding 33、磁贴 57×57 圆角 16、水平节距 92、行节距 106.7、顶留白 41。
// 原 7 项两行 319dp；追加“转账/红包”后 9 项三行，面板加高以容纳第三行。
internal val ATTACH_PANEL_H = 366.dp
internal val ATTACH_PAD_START = 33.dp
internal val ATTACH_PAD_TOP = 41.dp
internal val ATTACH_TILE = 57.dp
internal val ATTACH_TILE_R = 16.dp
internal val ATTACH_TILE_ICON = 22.dp
internal val ATTACH_GAP_X = 35.dp
internal val ATTACH_GAP_Y = 19.6.dp
internal val ATTACH_LABEL_GAP = 6.dp

internal val ATTACH_ITEMS_V4: List<Pair<String, ImageVector>> = listOf(
    "相册" to WxIconsV4.Attach.Album,
    "拍摄" to WxIconsV4.Attach.Camera,
    "位置" to WxIconsV4.Attach.Location,
    "收藏" to WxIconsV4.Attach.Favorite,
    "个人名片" to WxIconsV4.Attach.ContactCard,
    "文件" to WxIconsV4.Attach.File,
    "音乐" to WxIconsV4.Attach.Music,
    // 资金入口（真实 commerce FFI）：转账面向单聊收款人；红包绑定当前会话。
    "转账" to WxIcons.Wallet.Wallet,
    "红包" to WxIcons.Wallet.Gift,
)

/** 01 空态导航栏：仅左侧返回 + 右侧「…」，无标题、无返回胶囊；48dp 行（状态栏由 WxScreen 提供）。 */
@Composable
internal fun ChatEmptyNavBar(onBack: () -> Unit, onMore: () -> Unit) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(CHAT_NAV_H)
            .background(WxColor.pageBg),
    ) {
        Box(
            modifier = Modifier
                .align(Alignment.CenterStart)
                .padding(start = CHAT_NAV_SIDE)
                .size(CHAT_NAV_TOUCH)
                .clip(CircleShape)
                .clickable(onClick = onBack),
            contentAlignment = Alignment.CenterStart,
        ) {
            Icon(
                WxIconsV4.Nav.ChevronLeft,
                contentDescription = "返回",
                tint = WxColor.ink,
                modifier = Modifier.size(CHAT_NAV_BACK_ICON),
            )
        }
        Box(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = CHAT_NAV_SIDE)
                .size(CHAT_NAV_TOUCH)
                .clip(CircleShape)
                .clickable(onClick = onMore),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                WxIconsV4.Nav.More,
                contentDescription = "更多",
                tint = WxColor.ink,
                modifier = Modifier.size(CHAT_NAV_RIGHT_ICON),
            )
        }
    }
}

/** 04 群聊导航栏：返回 + 未读胶囊（46×22 #EDEDED 13sp）+ 居中标题 + 免打扰小喇叭 + 右侧「…」。 */
@Composable
internal fun ChatGroupNavBar(
    title: String,
    unread: String?,
    muted: Boolean,
    onBack: () -> Unit,
    onTitle: () -> Unit,
    onMore: () -> Unit,
) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(CHAT_NAV_H)
            .background(WxColor.pageBg),
    ) {
        Box(
            modifier = Modifier
                .align(Alignment.CenterStart)
                .padding(start = CHAT_NAV_SIDE)
                .size(CHAT_NAV_TOUCH)
                .clip(CircleShape)
                .clickable(onClick = onBack),
            contentAlignment = Alignment.CenterStart,
        ) {
            Icon(
                WxIconsV4.Nav.ChevronLeft,
                contentDescription = "返回",
                tint = WxColor.ink,
                modifier = Modifier.size(CHAT_NAV_BACK_ICON),
            )
        }
        if (unread != null) {
            Box(
                modifier = Modifier
                    .align(Alignment.CenterStart)
                    .padding(start = CHAT_NAV_TOUCH)
                    .size(width = CHAT_CAPSULE_W, height = CHAT_CAPSULE_H)
                    .clip(RoundedCornerShape(CHAT_CAPSULE_H / 2))
                    .background(WxColor.page),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = unread,
                    fontSize = 13.sp,
                    color = WxColor.ink,
                    maxLines = 1,
                )
            }
        }
        Row(
            modifier = Modifier
                .align(Alignment.Center)
                .padding(horizontal = CHAT_NAV_SIDE * 2)
                .clickable(onClick = onTitle),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Text(
                text = title,
                fontSize = 17.sp,
                fontWeight = FontWeight.SemiBold,
                color = WxColor.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (muted) {
                Spacer(Modifier.width(6.dp))
                Icon(
                    WxIconsV4.Common.Speaker,
                    contentDescription = "消息免打扰",
                    tint = WxColor.value,
                    modifier = Modifier.size(CHAT_SPEAKER_ICON),
                )
            }
        }
        Box(
            modifier = Modifier
                .align(Alignment.CenterEnd)
                .padding(end = CHAT_NAV_SIDE)
                .size(CHAT_NAV_TOUCH)
                .clip(CircleShape)
                .clickable(onClick = onMore),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                WxIconsV4.Nav.More,
                contentDescription = "更多",
                tint = WxColor.ink,
                modifier = Modifier.size(CHAT_NAV_RIGHT_ICON),
            )
        }
    }
}

/** 居中 118×4dp #C8C8C8 home indicator（底距 10dp），可置于任意 #F8F8F8 底部容器。 */
@Composable
internal fun ChatHomeIndicator() {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(CHAT_HOME_SAFE_H),
    ) {
        Box(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .padding(bottom = CHAT_INDICATOR_BOTTOM)
                .width(CHAT_INDICATOR_W)
                .height(CHAT_INDICATOR_H)
                .clip(RoundedCornerShape(CHAT_INDICATOR_H / 2))
                .background(WxColor.memberDash),
        )
    }
}

/** 01/04 底部安全区：20.7dp 高 #F8F8F8 + home indicator。 */
@Composable
internal fun ChatHomeSafeArea() {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.chatBar),
    ) {
        ChatHomeIndicator()
    }
}

/** 02 附件面板（流式置于输入栏之下）：319dp、顶 1px #E5E5E5、七宫格按稿面节距。 */
@Composable
internal fun ChatAttachPanelV4(onDismiss: () -> Unit, onPick: (String) -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .height(ATTACH_PANEL_H)
            .background(WxColor.chatBar)
            .clickable { },
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(WxColor.switchOff),
        )
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .padding(start = ATTACH_PAD_START, top = ATTACH_PAD_TOP),
        ) {
            ATTACH_ITEMS_V4.chunked(4).forEach { rowItems ->
                Row(horizontalArrangement = Arrangement.spacedBy(ATTACH_GAP_X)) {
                    rowItems.forEach { (label, icon) ->
                        AttachTileV4(label, icon) { onPick(label) }
                    }
                }
                Spacer(Modifier.height(ATTACH_GAP_Y))
            }
        }
        // 02 稿面：面板底部仍显示 home indicator（叠在 #F8F8F8 面板上）。
        ChatHomeIndicator()
    }
}

@Composable
internal fun AttachTileV4(label: String, icon: ImageVector, onClick: () -> Unit) {
    Column(
        modifier = Modifier
            .width(ATTACH_TILE)
            .clickable(onClick = onClick),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Box(
            modifier = Modifier
                .size(ATTACH_TILE)
                .clip(RoundedCornerShape(ATTACH_TILE_R))
                .background(WxColor.white),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                icon,
                contentDescription = label,
                tint = WxColor.ink,
                modifier = Modifier.size(ATTACH_TILE_ICON),
            )
        }
        Spacer(Modifier.height(ATTACH_LABEL_GAP))
        Text(
            text = label,
            fontSize = 13.sp,
            color = WxColor.attachLabel,
            maxLines = 1,
        )
    }
}
