package com.wxlike.mobile.ui.components

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.wxlike.mobile.core.ConnectionState
import com.wxlike.mobile.data.CoreRepository

/**
 * 连接状态条：在线/重连中/离线/未登录。
 *
 * 权威状态来自 WxlikeClient.liveInfo 的 LiveState（登录/连接动作后刷新）；
 * CoreHandle 事件帧派生状态作为辅助。**不使用定时器假装在线**：状态只由真实
 * liveInfo/connect 结果与 CoreHandle result/error 帧驱动。
 */
@Composable
fun ConnectionStatusBar(repository: CoreRepository, modifier: Modifier = Modifier) {
    val live by repository.liveState.collectAsStateWithLifecycle()
    val frame by repository.frameConnection.collectAsStateWithLifecycle()
    val state = repository.mapLiveState(live).takeIf { it != ConnectionState.Unknown } ?: frame

    val (label, color) = when (state) {
        ConnectionState.Online -> "在线" to Color(0xFF2EA043)
        ConnectionState.Reconnecting -> "重连中" to Color(0xFFD29922)
        ConnectionState.Offline -> "离线" to Color(0xFFCF222E)
        ConnectionState.Unauthorized -> "未登录" to Color(0xFF8C959F)
        ConnectionState.Unknown -> "连接状态未知" to Color(0xFF8C959F)
    }

    Row(
        modifier = modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.surfaceVariant)
            .padding(horizontal = 12.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(
            modifier = Modifier
                .size(8.dp)
                .clip(CircleShape)
                .background(color),
        )
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (state == ConnectionState.Offline) {
            Text(
                "（消息会进入 core outbox，联网后自动补发）",
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}
