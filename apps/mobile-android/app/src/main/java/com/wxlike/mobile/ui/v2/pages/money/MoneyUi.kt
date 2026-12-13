package com.wxlike.mobile.ui.v2.pages.money

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType

/** 本地头像：用昵称首字 + 稳定底色，不加载网络图（无头像媒体通道时不伪造图片）。 */
@Composable
fun MoneyAvatar(name: String, size: androidx.compose.ui.unit.Dp = 48.dp, radius: androidx.compose.ui.unit.Dp = 6.dp) {
    val palette = listOf(
        Color(0xFF5B8FF9), Color(0xFF5AD8A6), Color(0xFFF6BD16),
        Color(0xFFE86452), Color(0xFF6DC8EC), Color(0xFF945FB9),
    )
    val seed = (name.hashCode().toLong() and 0x7FFFFFFF).toInt()
    val bg = palette[seed % palette.size]
    val label = name.trim().firstOrNull()?.toString() ?: "?"
    Box(
        modifier = Modifier.size(size).clip(RoundedCornerShape(radius)).background(bg),
        contentAlignment = Alignment.Center,
    ) {
        Text(label, color = Color.White, fontSize = (size.value * 0.42f).sp, fontWeight = FontWeight.Medium)
    }
}

/** 资金页统一错误条：只展示服务端/真实异常文案，不假装成功。 */
@Composable
fun MoneyErrorBanner(message: String, onRetry: (() -> Unit)? = null) {
    if (message.isBlank()) return
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 8.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(WxColor.red.copy(alpha = 0.10f))
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            message,
            style = WxType.caption.copy(color = WxColor.red, fontSize = 13.sp, lineHeight = 18.sp),
            modifier = Modifier.weight(1f),
        )
        if (onRetry != null) {
            Text(
                "重试",
                style = WxType.caption.copy(color = WxColor.red, fontWeight = FontWeight.Medium),
                modifier = Modifier
                    .clip(RoundedCornerShape(6.dp))
                    .clickable(onClick = onRetry)
                    .padding(horizontal = 10.dp, vertical = 4.dp),
            )
        }
    }
}

/** BLOCKED 能力标注：明确“未接入/服务端无接口”，UI 不假装可用。 */
@Composable
fun MoneyBlockedNotice(title: String, reason: String) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 10.dp)
            .clip(RoundedCornerShape(10.dp))
            .background(WxColor.field)
            .padding(14.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                Modifier
                    .clip(RoundedCornerShape(4.dp))
                    .background(WxColor.ink3)
                    .padding(horizontal = 6.dp, vertical = 2.dp),
            ) {
                Text("BLOCKED", color = Color.White, fontSize = 10.sp, fontWeight = FontWeight.Bold)
            }
            Spacer(Modifier.width(8.dp))
            Text(title, style = WxType.rowTitleSm.copy(fontWeight = FontWeight.Medium))
        }
        Text(
            reason,
            style = WxType.caption.copy(color = WxColor.ink2, lineHeight = 18.sp),
            modifier = Modifier.padding(top = 6.dp),
        )
    }
}

/**
 * 微信风格数字键盘（截图 1）：左 3 列数字/小数点/退格，右侧绿色动作键跨后三行。
 * 按键只回传字符：`0`..`9`、`.`、`back`。
 */
@Composable
fun MoneyKeypad(
    onKey: (String) -> Unit,
    actionLabel: String,
    onAction: () -> Unit,
    actionEnabled: Boolean,
    actionLoading: Boolean = false,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(WxColor.switchOff)
            .height(252.dp),
    ) {
        // 左 3 列数字键（4 行）。
        Column(Modifier.weight(3f).fillMaxHeight()) {
            Row(Modifier.weight(1f).fillMaxWidth()) {
                KeyCell("1", Modifier.weight(1f)) { onKey("1") }
                KeyCell("2", Modifier.weight(1f)) { onKey("2") }
                KeyCell("3", Modifier.weight(1f)) { onKey("3") }
            }
            Row(Modifier.weight(1f).fillMaxWidth()) {
                KeyCell("4", Modifier.weight(1f)) { onKey("4") }
                KeyCell("5", Modifier.weight(1f)) { onKey("5") }
                KeyCell("6", Modifier.weight(1f)) { onKey("6") }
            }
            Row(Modifier.weight(1f).fillMaxWidth()) {
                KeyCell("7", Modifier.weight(1f)) { onKey("7") }
                KeyCell("8", Modifier.weight(1f)) { onKey("8") }
                KeyCell("9", Modifier.weight(1f)) { onKey("9") }
            }
            Row(Modifier.weight(1f).fillMaxWidth()) {
                KeyCell("0", Modifier.weight(1f)) { onKey("0") }
                KeyCell(".", Modifier.weight(1f)) { onKey(".") }
                KeyCell("back", Modifier.weight(1f)) { onKey("back") }
            }
        }
        // 右侧动作键：顶部空出第一行，按钮跨后三行（截图 1 的绿色“转账”）。
        Column(Modifier.weight(1f).fillMaxHeight()) {
            Spacer(Modifier.weight(1f))
            ActionCell(actionLabel, actionEnabled, actionLoading, Modifier.weight(3f), onAction)
        }
    }
}

@Composable
private fun KeyCell(label: String, modifier: Modifier, onClick: () -> Unit) {
    Box(
        modifier = modifier
            .fillMaxHeight()
            .padding(0.5.dp)
            .background(WxColor.white)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        if (label == "back") {
            Text("⌫", fontSize = 22.sp, color = WxColor.ink)
        } else {
            Text(label, fontSize = 24.sp, color = WxColor.ink)
        }
    }
}

@Composable
private fun ActionCell(
    label: String,
    enabled: Boolean,
    loading: Boolean,
    modifier: Modifier,
    onClick: () -> Unit,
) {
    Box(
        modifier = modifier
            .fillMaxHeight()
            .padding(0.5.dp)
            .background(if (enabled) WxColor.switchOn else WxColor.switchOn.copy(alpha = 0.45f))
            .clickable(enabled = enabled && !loading, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        if (loading) {
            CircularProgressIndicator(modifier = Modifier.size(22.dp), color = Color.White, strokeWidth = 2.dp)
        } else {
            Text(label, color = Color.White, fontSize = 17.sp, fontWeight = FontWeight.Medium)
        }
    }
}

/** 底部弹层容器（截图 2 转账说明）：底部圆角白卡 + 遮罩。 */
@Composable
fun MoneyBottomSheet(
    onDismiss: () -> Unit,
    content: @Composable () -> Unit,
) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(WxColor.mask)
            .clickable(onClick = onDismiss),
        contentAlignment = Alignment.BottomCenter,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp))
                .background(WxColor.white)
                .clickable(enabled = false) { },
        ) {
            content()
        }
    }
}
