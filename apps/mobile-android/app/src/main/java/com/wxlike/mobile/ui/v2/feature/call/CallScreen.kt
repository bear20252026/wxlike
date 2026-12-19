package com.wxlike.mobile.ui.v2.feature.call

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
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.data.call.CallKind
import com.wxlike.mobile.ui.v2.LocalCallSignalingGateway
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxIcons

/**
 * 单聊通话页（Phase 1，D7：一页一文件 + [CallViewModel] + [CallUiState]，本文件 ≤600 行）。
 *
 * 一套路由、一个状态模型，三态复用：
 *  - [CallUiState.Ringing] 等待接听（模糊深色背景 + 顶部状态 + 头像/昵称 + 底部控件）；
 *  - [CallUiState.Active] 通话中（语音只显示对方头像；视频远端全屏 + 右上本地小窗）；
 *  - [CallUiState.ActiveLocked] 锁定 + 加人布局。
 *
 * 交互硬要求：
 *  - 语音通话画面区域**只有对方头像**，不出现任何视频大小框；
 *  - 视频默认小框=自己、大框=对方；**点击画面在大小框之间交换内容**（再点切回），
 *    这是内容互换，**不是**翻转摄像头；翻转是独立按钮（[CallActiveControls]）；
 *  - 摄像头关闭/无权限时画面退化为头像占位，不黑屏、不显示假视频；
 *  - 无媒体通道时远端显示“等待媒体通道”占位，时长仅在真实 accepted 后累计。
 *
 * 边界：不 import uniffi.wxlike_ffi.*（D6）；图标只走 [WxIcons]（D9）；
 * 信令走 [CallSignalingGateway]（D10），页面不散落 HTTP/权限代码。
 */
@Composable
fun CallScreen(
    nav: WxNav,
    conversationId: String,
    peerId: String,
    peerName: String,
    peerWxid: String = "",
    kind: CallKind,
    isCaller: Boolean,
    initialCallId: String? = null,
) {
    val toast = LocalWxToast.current
    // 信令网关由 AppContainer 生产装配（共享 IO 调度器 + 统一 401 续期），经 WxApp
    // CompositionLocal 注入；Composable 内不再直接 new HTTP 网关或读取服务端配置。
    val gateway = LocalCallSignalingGateway.current
    val peer = remember(peerId, peerName, peerWxid) { CallPeer(peerId, peerName, peerWxid) }
    val vm: CallViewModel = viewModel(
        factory = object : ViewModelProvider.Factory {
            @Suppress("UNCHECKED_CAST")
            override fun <T : ViewModel> create(modelClass: Class<T>): T =
                CallViewModel(gateway, peer, kind, conversationId, isCaller, initialCallId) as T
        },
    )
    LaunchedEffect(Unit) { vm.start() }
    val state by vm.uiState.collectAsState()

    Box(
        Modifier.fillMaxSize().background(
            Brush.verticalGradient(listOf(Color(0xFF1C1C1F), Color(0xFF070708))),
        ),
    ) {
        when (val s = state) {
            is CallUiState.Ringing -> RingingLayout(s, vm, onBack = { nav.pop() }, onBlocked = { toast(it) })
            is CallUiState.Active -> ActiveLayout(s, vm, onBlocked = { toast(it) })
            is CallUiState.ActiveLocked -> LockedLayout(s, vm, onBlocked = { toast(it) })
            is CallUiState.Ended -> EndedLayout(s.reason, onBack = { nav.pop() })
            is CallUiState.Unavailable -> UnavailableLayout(s.reason, onBack = { nav.pop() })
        }
    }
}

/* ------------------------------------------------------------------ 等待接听 */

@Composable
private fun RingingLayout(
    state: CallUiState.Ringing,
    vm: CallViewModel,
    onBack: () -> Unit,
    onBlocked: (String) -> Unit,
) {
    var showDetail = androidx.compose.runtime.remember { androidx.compose.runtime.mutableStateOf(false) }
    Column(Modifier.fillMaxSize()) {
        // 顶部：状态文案 + 展开。
        Row(
            Modifier.fillMaxWidth().padding(start = 20.dp, end = 20.dp, top = 28.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
        ) {
            Text(state.statusText, color = Color.White, fontSize = 17.sp, fontWeight = FontWeight.Medium)
            Spacer(Modifier.width(6.dp))
            Icon(
                WxIcons.Nav.ChevronDown, contentDescription = "展开", tint = Color.White.copy(alpha = 0.8f),
                modifier = Modifier.size(18.dp).clickable { showDetail.value = !showDetail.value },
            )
        }
        if (showDetail.value) {
            Text(
                "对方账号：${state.peer.wxid.ifBlank { state.peer.id }}",
                color = Color.White.copy(alpha = 0.6f), fontSize = 12.sp,
                modifier = Modifier.fillMaxWidth().padding(top = 6.dp), textAlign = TextAlign.Center,
            )
        }

        // 中部：头像 / 昵称 / 看他的近况。
        Column(
            Modifier.weight(1f).fillMaxWidth(),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.Center,
        ) {
            CallAvatar(state.peer.name, size = 96.dp)
            Spacer(Modifier.height(18.dp))
            Text(state.peer.name, color = Color.White, fontSize = 22.sp, fontWeight = FontWeight.Medium)
            Spacer(Modifier.height(8.dp))
            Text(
                "看他的近况",
                color = Color.White.copy(alpha = 0.65f), fontSize = 14.sp,
                modifier = Modifier.clickable { onBlocked("朋友圈/近况通道未接入（Phase 2），当前不展示伪造动态。") },
            )
        }

        CallRingingControls(
            isCaller = state.isCaller,
            micOn = true,
            speakerOn = true,
            onToggleMic = { vm.toggleMic() },
            onToggleSpeaker = { vm.toggleSpeaker() },
            onCancel = { vm.hangup() },
            onAccept = { vm.accept() },
            onDecline = { vm.decline() },
        )
        Spacer(Modifier.height(8.dp))
    }
}

/* ------------------------------------------------------------------ 通话中 */

@Composable
private fun ActiveLayout(state: CallUiState.Active, vm: CallViewModel, onBlocked: (String) -> Unit) {
    val areaMode = CallVideoLayout.areaMode(state.kind, state.cameraOn, state.cameraPermissionGranted)
    Box(Modifier.fillMaxSize()) {
        if (areaMode == CallVideoAreaMode.VIDEO_SWAP) {
            // 视频：大框=对方/自己（随点击互换），右上小窗=另一方；点击画面交换内容。
            val bigIsSelf = !state.smallIsSelf
            VideoBigBox(
                name = if (bigIsSelf) "我" else state.peer.name,
                isSelf = bigIsSelf,
                modifier = Modifier.fillMaxSize().clickable { vm.swapVideo() },
            )
            VideoSmallBox(
                name = if (state.smallIsSelf) "我" else state.peer.name,
                isSelf = state.smallIsSelf,
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(top = 56.dp, end = 16.dp)
                    .size(width = 96.dp, height = 132.dp)
                    .clickable { vm.swapVideo() },
            )
        } else {
            // 语音：只有对方头像，无任何视频框；视频关闭/无权限：头像占位（不黑屏、不造假视频）。
            Column(
                Modifier.fillMaxSize().padding(top = 96.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                CallAvatar(state.peer.name, size = if (areaMode == CallVideoAreaMode.VOICE_AVATAR_ONLY) 110.dp else 96.dp)
                Spacer(Modifier.height(16.dp))
                Text(state.peer.name, color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.Medium)
                if (areaMode == CallVideoAreaMode.AVATAR_PLACEHOLDER) {
                    Spacer(Modifier.height(8.dp))
                    Text("摄像头已关闭或无权限，已切换为头像占位", color = Color.White.copy(alpha = 0.6f), fontSize = 12.sp)
                }
            }
        }

        // 顶部：时长 + 锁定 + 媒体通道状态。
        Column(Modifier.align(Alignment.TopCenter).fillMaxWidth().padding(top = 20.dp), horizontalAlignment = Alignment.CenterHorizontally) {
            Text(formatCallDuration(state.elapsedMs), color = Color.White, fontSize = 16.sp, fontWeight = FontWeight.Medium)
            Spacer(Modifier.height(6.dp))
            MediaWaitingPill(state.media)
        }
        Box(
            Modifier.align(Alignment.TopStart).padding(top = 18.dp, start = 16.dp)
                .clip(CircleShape).background(Color(0x33FFFFFF)).clickable { vm.lock() }.padding(10.dp),
        ) { Icon(WxIcons.Moments.Lock, "锁定", tint = Color.White, modifier = Modifier.size(20.dp)) }

        // 底部控制栏。
        Column(Modifier.align(Alignment.BottomCenter).fillMaxWidth()) {
            CallActiveControls(
                state = state,
                onToggleMic = { vm.toggleMic() },
                onToggleSpeaker = { vm.toggleSpeaker() },
                onSwitchVoice = { onBlocked("通话中切换语音/视频依赖媒体通道（Phase 2），当前由真实 kind 决定。") },
                onBlur = { onBlocked("背景虚化依赖视频媒体通道（Phase 2），当前不提供假虚化。") },
                onHangup = { vm.hangup() },
                onFlip = { vm.flipCamera() },
            )
        }
    }
}

/* ------------------------------------------------------------------ 锁定 + 加人 */

@Composable
private fun LockedLayout(state: CallUiState.ActiveLocked, vm: CallViewModel, onBlocked: (String) -> Unit) {
    Column(Modifier.fillMaxSize()) {
        CallLockedTopBar(
            onUnlock = { vm.unlock() },
            onAddPerson = { onBlocked("1v1 通话加人/多人房间依赖媒体与房间通道（Phase 2），当前不伪造加人。") },
        )
        Column(Modifier.weight(1f).fillMaxWidth(), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
            CallAvatar(state.peer.name, size = 96.dp)
            Spacer(Modifier.height(14.dp))
            Text(state.peer.name, color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.Medium)
            Spacer(Modifier.height(6.dp))
            Text(formatCallDuration(state.elapsedMs), color = Color.White.copy(alpha = 0.8f), fontSize = 14.sp)
            Spacer(Modifier.height(8.dp))
            MediaWaitingPill(state.media)
        }
        Row(Modifier.fillMaxWidth().padding(bottom = 36.dp), horizontalArrangement = Arrangement.Center) {
            Box(
                Modifier.size(60.dp).clip(CircleShape).background(Color(0xFFFA5151)).clickable { vm.hangup() },
                contentAlignment = Alignment.Center,
            ) { Icon(WxIcons.Call.Hangup, "挂断", tint = Color.White, modifier = Modifier.size(28.dp)) }
        }
    }
}

/* ------------------------------------------------------------------ 结束 / 不可用 */

@Composable
private fun EndedLayout(reason: String, onBack: () -> Unit) {
    Column(Modifier.fillMaxSize().padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Text("通话已结束", color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(10.dp))
        Text(reason, color = Color.White.copy(alpha = 0.65f), fontSize = 14.sp, textAlign = TextAlign.Center)
        Spacer(Modifier.height(28.dp))
        Box(
            Modifier.fillMaxWidth().height(46.dp).clip(RoundedCornerShape(8.dp))
                .background(Color(0xFF07C160)).clickable(onClick = onBack),
            contentAlignment = Alignment.Center,
        ) { Text("返回", color = Color.White, fontSize = 16.sp) }
    }
}

@Composable
private fun UnavailableLayout(reason: String, onBack: () -> Unit) {
    Column(Modifier.fillMaxSize().padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        Text("通话不可用", color = Color.White, fontSize = 20.sp, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(10.dp))
        Text(reason, color = Color.White.copy(alpha = 0.65f), fontSize = 14.sp, textAlign = TextAlign.Center)
        Spacer(Modifier.height(28.dp))
        Box(
            Modifier.fillMaxWidth().height(46.dp).clip(RoundedCornerShape(8.dp))
                .background(Color(0xFF07C160)).clickable(onClick = onBack),
            contentAlignment = Alignment.Center,
        ) { Text("返回", color = Color.White, fontSize = 16.sp) }
    }
}

/* ------------------------------------------------------------------ 通用小件 */

@Composable
private fun MediaWaitingPill(media: MediaChannelStatus) {
    if (media == MediaChannelStatus.WAITING_CHANNEL) {
        Box(
            Modifier.clip(RoundedCornerShape(12.dp)).background(Color(0x33FFFFFF)).padding(horizontal = 10.dp, vertical = 4.dp),
        ) {
            Text("等待媒体通道（无 SFU/TURN）· 画面为占位", color = Color.White.copy(alpha = 0.85f), fontSize = 11.sp)
        }
    }
}

@Composable
private fun CallAvatar(name: String, size: androidx.compose.ui.unit.Dp) {
    val label = name.trim().firstOrNull()?.toString() ?: "?"
    Box(
        Modifier.size(size).clip(CircleShape).background(
            Brush.linearGradient(listOf(Color(0xFF4A4A52), Color(0xFF2A2A30))),
        ),
        contentAlignment = Alignment.Center,
    ) { Text(label, color = Color.White, fontSize = (size.value * 0.4f).sp, fontWeight = FontWeight.Medium) }
}

@Composable
private fun VideoBigBox(name: String, isSelf: Boolean, modifier: Modifier = Modifier) {
    Box(modifier.background(Color(0xFF151517)), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            CallAvatar(name, size = 92.dp)
            Spacer(Modifier.height(12.dp))
            Text(if (isSelf) "我（本地画面占位）" else name, color = Color.White.copy(alpha = 0.85f), fontSize = 15.sp)
            Spacer(Modifier.height(6.dp))
            Text("等待媒体通道 · 点击交换大小框", color = Color.White.copy(alpha = 0.55f), fontSize = 12.sp)
        }
    }
}

@Composable
private fun VideoSmallBox(name: String, isSelf: Boolean, modifier: Modifier = Modifier) {
    Box(
        modifier.clip(RoundedCornerShape(10.dp)).background(Color(0xFF222226)),
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            CallAvatar(name, size = 40.dp)
            Spacer(Modifier.height(4.dp))
            Text(if (isSelf) "我" else name, color = Color.White.copy(alpha = 0.85f), fontSize = 11.sp)
        }
    }
}
