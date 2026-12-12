package com.wxlike.mobile.ui.v2.pages

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxType
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxEmpty
import com.wxlike.mobile.ui.v2.components.WxNavBar
import com.wxlike.mobile.ui.v2.components.WxScreen
import com.wxlike.mobile.ui.v2.components.WxSettingsGroup
import com.wxlike.mobile.ui.v2.components.WxSettingsRow

/**
 * 诚实阻塞态：当前版本在 FFI / 服务端 / 媒体平面缺失时，页面统一渲染本组件。
 *
 * 设计约束（任务要求）：
 *  - 不渲染任何伪造条目（不把演示数据当真实内容）；
 *  - 明确写出具体缺失层（FFI 无方法 / 服务端无路由 / 无媒体平面 / 无设置持久化）；
 *  - 写操作入口禁用并给出原因，禁止 toast 假成功。
 *
 * 视觉沿用 v2 基线：[WxColor] 令牌、12dp 圆角白卡、[WxType] 字号，不引入新配色。
 */
@Composable
fun WxBlockedState(
    missingLayer: String,
    detail: String? = null,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp),
    ) {
        WxEmpty(
            title = "当前版本未接入",
            desc = "该能力在当前 Android 客户端没有真实数据通道，" +
                "不会展示演示条目，也不会产生伪造的成功操作。",
        )
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(12.dp))
                .background(WxColor.card)
                .padding(16.dp),
        ) {
            Text(
                text = "缺失层",
                style = WxType.caption,
                color = WxColor.value,
            )
            Spacer(Modifier.height(4.dp))
            Text(
                text = missingLayer,
                style = WxType.rowTitleSm,
                color = WxColor.ink,
            )
            if (!detail.isNullOrBlank()) {
                Spacer(Modifier.height(10.dp))
                Text(
                    text = detail,
                    style = WxType.section,
                    color = WxColor.attachLabel,
                )
            }
        }
    }
}

/**
 * 整页阻塞骨架：保留 v2 导航栏与页面底色，正文为可滚动的 [WxBlockedState]；
 * 可选 [blockedRows] 以只读「未接入」行列出该页原有的功能入口，点击仅弹出原因，
 * 不执行任何写操作。
 */
@Composable
fun WxBlockedScreen(
    title: String,
    onBack: () -> Unit,
    missingLayer: String,
    detail: String? = null,
    blockedRows: List<Pair<String, String>> = emptyList(),
    navRight: @Composable RowScope.() -> Unit = {},
) {
    WxScreen(bg = WxColor.pageBg) {
        WxNavBar(title = title, onBack = onBack, right = navRight)
        Column(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState()),
        ) {
            Spacer(Modifier.height(8.dp))
            WxBlockedState(missingLayer = missingLayer, detail = detail)
            if (blockedRows.isNotEmpty()) {
                Spacer(Modifier.height(8.dp))
                WxSettingsGroup {
                    blockedRows.forEachIndexed { index, (label, reason) ->
                        WxBlockedSettingsRow(
                            label = label,
                            reason = reason,
                            showDivider = index != blockedRows.lastIndex,
                        )
                    }
                }
            }
            Spacer(Modifier.height(16.dp))
        }
    }
}

/**
 * 阻塞设置行：右侧固定「未接入」，点击只提示具体原因（[reason]），
 * 不切换开关、不写状态、不提示成功。
 */
@Composable
fun WxBlockedSettingsRow(
    label: String,
    reason: String,
    showDivider: Boolean = true,
) {
    val toast = LocalWxToast.current
    WxSettingsRow(
        label = label,
        value = "未接入",
        onClick = { toast(reason) },
        showDivider = showDivider,
    )
}
