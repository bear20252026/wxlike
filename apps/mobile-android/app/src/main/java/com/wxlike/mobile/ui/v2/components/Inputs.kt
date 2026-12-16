package com.wxlike.mobile.ui.v2.components

// 由 WxComponents.kt 按组件类型拆分（issue #528 Batch C3）；同包顶层声明，签名/可见性不变。

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxDimen
import com.wxlike.mobile.ui.v2.WxType

/* ------------------------------------------------------------------ 搜索 */

/** 只读搜索入口（旧页面使用）：白底 34dp、圆角 8dp、居中放大镜 + 提示。 */
@Composable
fun WxSearchBar(
    hint: String = "搜索",
    onClick: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(34.dp)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .background(WxColor.card)
            .clickable(enabled = onClick != null) { onClick?.invoke() },
        contentAlignment = Alignment.Center,
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Icon(WxIcons.Nav.Search, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(15.dp))
            Spacer(Modifier.width(6.dp))
            Text(hint, style = TextStyle(fontSize = 13.sp, color = WxColor.ink3))
        }
    }
}

/** 可输入的搜索框（搜索页用） */
@Composable
fun WxSearchInput(
    value: String,
    onValueChange: (String) -> Unit,
    hint: String = "搜索",
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(34.dp)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .background(WxColor.card),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Spacer(Modifier.width(10.dp))
        Icon(WxIcons.Nav.Search, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(15.dp))
        Spacer(Modifier.width(6.dp))
        WxTextField(
            value = value,
            onValueChange = onValueChange,
            placeholder = hint,
            modifier = Modifier.weight(1f),
            textStyle = TextStyle(fontSize = 14.sp, color = WxColor.ink),
        )
        Spacer(Modifier.width(10.dp))
    }
}

/**
 * 搜索字段（v3）：白底圆角 8dp，居中放大镜 + [hint]，可选右侧 [trailing]（如相机图标）。
 */
@Composable
fun WxSearchField(
    hint: String = "搜索",
    height: Dp = 34.dp,
    trailing: @Composable (() -> Unit)? = null,
    onClick: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(height)
            .clip(RoundedCornerShape(WxDimen.cardRadius))
            .background(WxColor.card)
            .clickable(enabled = onClick != null) { onClick?.invoke() },
        contentAlignment = Alignment.Center,
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Icon(WxIcons.Nav.Search, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(15.dp))
            Spacer(Modifier.width(6.dp))
            Text(hint, style = TextStyle(fontSize = 13.sp, color = WxColor.ink3))
            if (trailing != null) {
                Spacer(Modifier.weight(1f))
                trailing()
            }
        }
    }
}

@Composable
fun WxTextField(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String = "",
    modifier: Modifier = Modifier,
    textStyle: TextStyle = WxType.body,
    singleLine: Boolean = true,
    keyboardType: KeyboardType = KeyboardType.Text,
) {
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        singleLine = singleLine,
        textStyle = textStyle,
        cursorBrush = SolidColor(WxColor.green),
        keyboardOptions = KeyboardOptions(keyboardType = keyboardType),
        modifier = modifier,
        decorationBox = { inner ->
            Box(contentAlignment = Alignment.CenterStart) {
                if (value.isEmpty()) {
                    Text(placeholder, style = textStyle.copy(color = WxColor.ink4), maxLines = 1)
                }
                inner()
            }
        },
    )
}

/* ------------------------------------------------------------------ 状态控件 */

@Composable
fun WxSwitch(checked: Boolean, onCheckedChange: (Boolean) -> Unit) {
    Switch(
        checked = checked,
        onCheckedChange = onCheckedChange,
        colors = SwitchDefaults.colors(
            checkedThumbColor = Color.White,
            checkedTrackColor = WxColor.green,
            checkedBorderColor = WxColor.green,
            uncheckedThumbColor = Color.White,
            uncheckedTrackColor = Color(0xFFDDDDDD),
            uncheckedBorderColor = Color(0xFFDDDDDD),
        ),
    )
}
