package com.wxlike.mobile.ui.v2.pages.profile

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.data.model.MeProfileUiModel
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.components.WxTopBar
import com.wxlike.mobile.ui.v2.components.WxAvatar
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStateBody
import com.wxlike.mobile.ui.v2.pages.contacts.ContactsStatus

/**
 * 「我」页共享 UI 基座（D7：profile/ 内复用 contacts/ 的四态容器与分割线，不另起一套）。
 * 设计图 A 版（local-1200x1246.png）：白卡分组、左侧 26dp 细线彩色图标、17sp 文案、右侧灰 chevron、
 * 分割线左缩进对齐文案起点（16+26+14=56dp）。
 */

/** 我页菜单行：细线描边图标（无彩色方块底，区别于通讯录 tile）+ 文案 + 右箭头。 */
@Composable
fun MeMenuRow(
    icon: ImageVector,
    tint: Color,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    showDivider: Boolean = true,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(WxColor.card)
            .clickable(onClick = onClick),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(54.dp)
                .padding(horizontal = WxDimen.pagePad),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = tint,
                modifier = Modifier.size(26.dp),
            )
            Spacer(Modifier.width(14.dp))
            Text(
                text = label,
                style = WxType.rowTitle,
                color = WxColor.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Icon(
                imageVector = WxIcons.Nav.ChevronRight,
                contentDescription = null,
                tint = WxColor.ink4,
                modifier = Modifier.size(WxDimen.chevron),
            )
        }
        if (showDivider) {
            WxDivider(insetStart = 56.dp)
        }
    }
}

/** 我页白卡分组容器（组间由外层 WxColor.page 缝隙隔开）。 */
@Composable
fun MeGroupCard(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(modifier = modifier.fillMaxWidth().background(WxColor.card), content = content)
}

/**
 * 我页头部（头像/昵称区，设计图顶部白卡）：57dp 头像 + 22sp 昵称 + 真实 ID 行 + 右上二维码 + chevron。
 * 昵称/ID 随 [status] 走加载/失败/未就绪/就绪四态；无 wxId 不伪造。
 */
@Composable
fun MeProfileHeader(
    profile: MeProfileUiModel?,
    status: ContactsStatus,
    onRetry: () -> Unit,
    onHeaderClick: () -> Unit,
    onQrClick: () -> Unit,
    errorCode: String? = null,
    errorMessage: String? = null,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .background(WxColor.card)
            .clickable(onClick = onHeaderClick)
            .padding(start = WxDimen.pagePad, end = WxDimen.pagePad, top = 18.dp, bottom = 18.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        WxAvatar(
            name = profile?.displayName ?: "",
            size = WxDimen.avatarLg,
            radius = WxDimen.cardRadius,
        )
        Spacer(Modifier.width(14.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = when (status) {
                    ContactsStatus.LOADING -> "加载中…"
                    ContactsStatus.FAILED -> "资料加载失败"
                    ContactsStatus.UNAVAILABLE -> "核心未就绪"
                    else -> meHeaderName(profile)
                },
                style = WxType.bigTitle,
                color = WxColor.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.height(6.dp))
            when (status) {
                ContactsStatus.FAILED -> Column {
                    Text(
                        text = errorMessage?.takeIf { it.isNotBlank() } ?: "资料加载失败，点按重试",
                        style = WxType.idText,
                        color = WxColor.warmFg,
                        modifier = Modifier.clickable(onClick = onRetry),
                    )
                    if (!errorCode.isNullOrBlank()) {
                        Text(
                            text = "错误码：$errorCode（点按重试）",
                            style = WxType.caption,
                            color = WxColor.red,
                        )
                    }
                }
                ContactsStatus.UNAVAILABLE -> Text(
                    text = "核心连接未就绪，无法读取资料",
                    style = WxType.idText,
                    color = WxColor.ink3,
                )
                ContactsStatus.LOADING -> Text(
                    text = "WxLike ID：—",
                    style = WxType.idText,
                    color = WxColor.ink3,
                )
                else -> Text(
                    text = meHeaderIdLine(profile),
                    style = WxType.idText,
                    color = WxColor.ink3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (status == ContactsStatus.READY && !profile?.signature.isNullOrBlank()) {
                Spacer(Modifier.height(4.dp))
                Text(
                    text = profile!!.signature,
                    style = WxType.rowSub,
                    color = WxColor.ink2,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
        Icon(
            imageVector = WxIcons.Me.ProfileQrLine,
            contentDescription = "我的二维码",
            tint = WxColor.section,
            modifier = Modifier
                .size(24.dp)
                .clickable(onClick = onQrClick)
                .padding(2.dp),
        )
        Spacer(Modifier.width(10.dp))
        Icon(
            imageVector = WxIcons.Nav.ChevronRight,
            contentDescription = null,
            tint = WxColor.ink4,
            modifier = Modifier.size(WxDimen.chevron),
        )
    }
}

/**
 * 我页二级「显式 Unavailable」屏骨架：顶栏 + 复用通讯录四态容器。
 * 终态固定 UNAVAILABLE（缺后端层）；LOADING/FAILED/EMPTY 分支由 [ContactsStateBody] 统一承载。
 */
@Composable
fun MeUnavailableScaffold(
    title: String,
    reason: String,
    status: ContactsStatus,
    onBack: () -> Unit,
    onRetry: () -> Unit,
) {
    Column(modifier = Modifier.fillMaxSize().background(WxColor.page)) {
        WxTopBar(title = title, onBack = onBack)
        Box(modifier = Modifier.weight(1f).fillMaxWidth()) {
            ContactsStateBody(
                status = status,
                onRetry = onRetry,
                unavailableTitle = "该功能暂未接通",
                unavailableReason = reason,
            ) {
                // 终态为 UNAVAILABLE；READY/EMPTY 不渲染伪造内容。
            }
        }
    }
}

/** 我页分组之间的灰色缝隙（设计图约 8–10dp 灰带）。 */
@Composable
fun MeGroupGap() {
    Spacer(Modifier.height(8.dp))
}

/** 供二级屏复用的居中列（保留给未来 READY/EMPTY 内容，当前 Unavailable 由容器渲染）。 */
@Composable
fun MeCenterColumn(content: @Composable ColumnScope.() -> Unit) {
    Column(
        modifier = Modifier.fillMaxSize().padding(WxDimen.pagePad),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
        content = content,
    )
}
