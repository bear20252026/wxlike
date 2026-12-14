package com.wxlike.mobile.ui.v2.pages.contacts

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.components.WxButtons
import com.wxlike.mobile.ui.v2.components.WxDivider
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxPrimaryButton
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.WxDimen
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** 通讯录页面统一四态（架构 R10/D10）：加载 / 就绪 / 空 / 失败 / 能力缺失。 */
enum class ContactsStatus { LOADING, READY, EMPTY, FAILED, UNAVAILABLE }

/** 每页一个不可变 UiState + 一个 StateHolder（D7）；基类只负责 StateFlow 收拢。 */
abstract class ContactsStateHolder<S>(initial: S) {
    private val _state = MutableStateFlow(initial)
    val state: StateFlow<S> = _state
    protected val current: S get() = _state.value
    protected fun update(transform: S.() -> S) {
        _state.value = _state.value.transform()
    }
}

/**
 * 四态容器：LOADING 转圈；FAILED 重试；UNAVAILABLE 写清缺哪层；READY/EMPTY 交给 [content]
 * （EMPTY 由各页渲染诚实空态，例如标签页仍展示「未设置标签 (0)」白卡）。
 */
@Composable
fun ContactsStateBody(
    status: ContactsStatus,
    onRetry: () -> Unit,
    unavailableTitle: String,
    unavailableReason: String,
    errorCode: String? = null,
    errorMessage: String? = null,
    content: @Composable () -> Unit,
) {
    when (status) {
        ContactsStatus.LOADING -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
            CircularProgressIndicator(color = WxColor.green)
        }
        ContactsStatus.FAILED -> Column(
            Modifier.fillMaxSize().padding(WxDimen.pagePad),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            WxEmpty(
                title = "加载失败",
                desc = errorMessage?.takeIf { it.isNotBlank() } ?: "请确认核心连接正常后重试。",
            )
            if (!errorCode.isNullOrBlank()) {
                Spacer(Modifier.height(6.dp))
                Text(
                    text = "错误码：$errorCode",
                    style = WxType.caption,
                    color = WxColor.red,
                )
            }
            Spacer(Modifier.height(12.dp))
            WxPrimaryButton(text = "重试", onClick = onRetry, modifier = Modifier.fillMaxWidth(0.6f))
        }
        ContactsStatus.UNAVAILABLE -> WxEmpty(title = unavailableTitle, desc = unavailableReason)
        ContactsStatus.READY, ContactsStatus.EMPTY -> content()
    }
}

/** 彩色纯色底板 + 白色实心剪影 tile（平涂、更方、圆角更小；颜色走 WxColor token）。 */
@Composable
fun ContactsTile(
    icon: ImageVector,
    bg: Color,
    size: androidx.compose.ui.unit.Dp = 42.dp,
    radius: androidx.compose.ui.unit.Dp = 5.dp,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .size(size)
            .clip(RoundedCornerShape(radius))
            .background(bg),
        contentAlignment = Alignment.Center,
    ) {
        Icon(icon, contentDescription = null, tint = WxColor.white, modifier = Modifier.size(size * 0.58f))
    }
}

/** 通讯录页白色搜索框（复用 WxButtons.WxSearchFieldV3，高度 40dp）。 */
@Composable
fun ContactsSearchBar(
    value: String,
    onValueChange: (String) -> Unit,
    hint: String,
    modifier: Modifier = Modifier,
    height: androidx.compose.ui.unit.Dp = 40.dp,
) {
    WxButtons.WxSearchFieldV3(
        value = value,
        onValueChange = onValueChange,
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = WxDimen.pagePad, vertical = 8.dp),
        hint = hint,
        height = height,
        bg = WxColor.card,
    )
}

/** 右侧 A-Z 字母索引（仅含有数据的分组；点击回调由页面滚动到对应分组）。 */
@Composable
fun ContactsAlphabetIndex(
    letters: List<String>,
    onSelect: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier.padding(end = 5.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        letters.forEach { letter ->
            Box(
                Modifier
                    .padding(vertical = 0.5.dp)
                    .clickable { onSelect(letter) }
                    .padding(horizontal = 5.dp, vertical = 1.dp),
            ) {
                androidx.compose.material3.Text(
                    text = letter,
                    fontSize = 10.sp,
                    color = WxColor.ink2,
                )
            }
        }
    }
}

/** 底部操作栏：顶部 0.5dp 内缩分隔线 + 白底 + 系统手势区。 */
@Composable
fun ContactsBottomBar(
    modifier: Modifier = Modifier,
    content: @Composable RowScope.() -> Unit,
) {
    Column(modifier.fillMaxWidth().background(WxColor.card)) {
        WxDivider(color = WxColor.hair)
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(56.dp)
                .navigationBarsPadding()
                .padding(horizontal = WxDimen.pagePad),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
            content = content,
        )
    }
}

/** 列表底部居中计数（如「6个群聊」「0个朋友」）。 */
@Composable
fun ContactsCountFooter(text: String) {
    Box(Modifier.fillMaxWidth().padding(vertical = 22.dp), contentAlignment = Alignment.Center) {
        androidx.compose.material3.Text(text = text, style = WxType.rowSub, color = WxColor.ink3)
    }
}

/** 主页功能入口行：42dp 纯色 tile + 名称 + 内缩分隔线。 */
@Composable
fun ContactsFunctionRow(
    icon: ImageVector,
    bg: Color,
    label: String,
    modifier: Modifier = Modifier,
    showDivider: Boolean = true,
    onClick: () -> Unit,
) {
    Column(modifier.fillMaxWidth().background(WxColor.card).clickable(onClick = onClick)) {
        Row(
            Modifier
                .fillMaxWidth()
                .height(62.dp)
                .padding(horizontal = WxDimen.pagePad),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            ContactsTile(icon = icon, bg = bg)
            Spacer(Modifier.width(12.dp))
            androidx.compose.material3.Text(text = label, style = WxType.rowTitle)
        }
        if (showDivider) {
            WxDivider(insetStart = WxDimen.pagePad + 42.dp + 12.dp)
        }
    }
}

/** 通用通讯录列表行：左侧头像槽 + 名称/副文案 + 右侧槽 + 内缩分隔线。 */
@Composable
fun ContactsListRow(
    avatar: @Composable () -> Unit,
    name: String,
    modifier: Modifier = Modifier,
    sub: String? = null,
    trailing: @Composable (() -> Unit)? = null,
    onClick: (() -> Unit)? = null,
    showDivider: Boolean = true,
    dividerInset: androidx.compose.ui.unit.Dp = 70.dp,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(WxColor.card)
            .then(if (onClick != null) Modifier.clickable(onClick = onClick) else Modifier),
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .height(64.dp)
                .padding(horizontal = WxDimen.pagePad),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            avatar()
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                androidx.compose.material3.Text(
                    text = name,
                    style = WxType.rowTitle,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (!sub.isNullOrBlank()) {
                    Spacer(Modifier.height(2.dp))
                    androidx.compose.material3.Text(
                        text = sub,
                        style = WxType.rowSub,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (trailing != null) {
                Spacer(Modifier.width(8.dp))
                trailing()
            }
        }
        if (showDivider) WxDivider(insetStart = dividerInset)
    }
}

/** 白卡容器（标签页等）。 */
@Composable
fun ContactsWhiteCard(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(modifier.fillMaxWidth().background(WxColor.card), content = content)
}

/** 页面级浅灰分组带（近三天 / 群聊 / 公司名 / 首字母）。 */
@Composable
fun ContactsSectionBand(text: String, modifier: Modifier = Modifier) {
    WxButtons.WxSectionBandV3(text = text, modifier = modifier)
}
