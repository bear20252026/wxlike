package com.wxlike.mobile.ui.v2.feature.call

import com.wxlike.mobile.data.call.CallKind
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.components.WxIcons

/**
 * 通话控制栏（Phase 1）：与 [CallScreen] 拆分，保证单文件 ≤600 行（D7）。
 * 只负责控件视觉与回调，不含状态机；状态来自 [CallUiState]。
 */

private val CallBg = Color(0xFF101010)
private val CallBtnBg = Color(0xFF2C2C2E)
private val CallRed = Color(0xFFFA5151)
private val CallGreen = Color(0xFF07C160)
private val CallWhite = Color(0xFFFFFFFF)

/** 振铃期底部：主叫=麦克风已开/红色取消/扬声器；被叫=拒绝/接听。 */
@Composable
fun CallRingingControls(
    isCaller: Boolean,
    micOn: Boolean,
    speakerOn: Boolean,
    onToggleMic: () -> Unit,
    onToggleSpeaker: () -> Unit,
    onCancel: () -> Unit,
    onAccept: () -> Unit,
    onDecline: () -> Unit,
) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 28.dp, vertical = 28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        if (isCaller) {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                CallToolButton(
                    icon = if (micOn) WxIcons.Voice.Mic else WxIcons.Call.MicOff,
                    label = if (micOn) "麦克风已开" else "麦克风已关",
                    active = micOn,
                    onClick = onToggleMic,
                )
                CallToolButton(
                    icon = WxIcons.Call.Hangup,
                    label = "取消",
                    bg = CallRed,
                    tint = CallWhite,
                    onClick = onCancel,
                )
                CallToolButton(
                    icon = if (speakerOn) WxIcons.Call.Speaker else WxIcons.Call.SpeakerOff,
                    label = if (speakerOn) "扬声器已开" else "扬声器已关",
                    active = speakerOn,
                    onClick = onToggleSpeaker,
                )
            }
        } else {
            Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                CallToolButton(
                    icon = WxIcons.Call.Hangup,
                    label = "拒绝",
                    bg = CallRed,
                    tint = CallWhite,
                    onClick = onDecline,
                )
                CallToolButton(
                    icon = WxIcons.Voice.Mic,
                    label = "接听",
                    bg = CallGreen,
                    tint = CallWhite,
                    onClick = onAccept,
                )
            }
        }
    }
}

/** 通话中底部控制栏：麦克风/扬声器/切语音/模糊/挂断/翻转（翻转仅视频）。 */
@Composable
fun CallActiveControls(
    state: CallUiState.Active,
    onToggleMic: () -> Unit,
    onToggleSpeaker: () -> Unit,
    onSwitchVoice: () -> Unit,
    onBlur: () -> Unit,
    onHangup: () -> Unit,
    onFlip: () -> Unit,
) {
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 18.dp, vertical = 22.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            CallToolButton(
                icon = if (state.micOn) WxIcons.Voice.Mic else WxIcons.Call.MicOff,
                label = if (state.micOn) "麦克风" else "已静音",
                active = state.micOn,
                onClick = onToggleMic,
            )
            CallToolButton(
                icon = if (state.speakerOn) WxIcons.Call.Speaker else WxIcons.Call.SpeakerOff,
                label = if (state.speakerOn) "扬声器" else "已关闭",
                active = state.speakerOn,
                onClick = onToggleSpeaker,
            )
            CallToolButton(
                icon = WxIcons.Call.SwitchVoice,
                label = "切语音",
                active = false,
                onClick = onSwitchVoice,
            )
            CallToolButton(
                icon = WxIcons.Call.Blur,
                label = "模糊",
                active = false,
                onClick = onBlur,
            )
            if (state.kind == CallKind.VIDEO) {
                CallToolButton(
                    icon = WxIcons.DiscoverMore.FlipCamera,
                    label = "翻转",
                    active = false,
                    onClick = onFlip,
                )
            }
            CallToolButton(
                icon = WxIcons.Call.Hangup,
                label = "挂断",
                bg = CallRed,
                tint = CallWhite,
                onClick = onHangup,
            )
        }
    }
}

/** 锁定+加人布局顶部条：锁定态 + 加人入口 + 解锁。 */
@Composable
fun CallLockedTopBar(onUnlock: () -> Unit, onAddPerson: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            Modifier.clip(CircleShape).background(CallBtnBg).clickable(onClick = onUnlock)
                .padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(WxIcons.Moments.Lock, contentDescription = "已锁定", tint = CallWhite, modifier = Modifier.size(16.dp))
            Spacer(Modifier.width(6.dp))
            Text("已锁定", color = CallWhite, fontSize = 13.sp)
        }
        Spacer(Modifier.weight(1f))
        Row(
            Modifier.clip(CircleShape).background(CallBtnBg).clickable(onClick = onAddPerson)
                .padding(horizontal = 14.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(WxIcons.Call.AddPerson, contentDescription = "加人", tint = CallWhite, modifier = Modifier.size(16.dp))
            Spacer(Modifier.width(6.dp))
            Text("加人", color = CallWhite, fontSize = 13.sp)
        }
    }
}

@Composable
private fun CallToolButton(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    active: Boolean = true,
    bg: Color = if (active) CallBtnBg else Color(0xFF3A3A3C),
    tint: Color = CallWhite,
) {
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Box(
            Modifier.size(56.dp).clip(CircleShape).background(bg).clickable(onClick = onClick),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = label, tint = tint, modifier = Modifier.size(26.dp))
        }
        Spacer(Modifier.height(6.dp))
        Text(label, color = CallWhite.copy(alpha = 0.85f), fontSize = 12.sp, fontWeight = FontWeight.Normal)
    }
}
