package com.wxlike.mobile.ui.v2.pages.discover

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
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.State
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.lifecycle.ViewModel
import androidx.lifecycle.viewmodel.compose.viewModel
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.pages.discover.platform.DiscoverCameraStatus
import com.wxlike.mobile.ui.v2.pages.discover.platform.DiscoverCameraPreview
import com.wxlike.mobile.ui.v2.pages.discover.platform.rememberDiscoverPlatform

data class DiscoverScanUiState(
    /** AI 识别/翻译/记住此刻/记住朋友无服务接口，恒 false，按钮禁用。 */
    val aiAvailable: Boolean = false,
)

class DiscoverScanViewModel : ViewModel() {
    private val _uiState = mutableStateOf(DiscoverScanUiState())
    val uiState: State<DiscoverScanUiState> = _uiState
}

/**
 * 扫一扫（视觉基准 05-scan.jpg）。
 * 深色全屏相机；左上关闭、右上「我的/更多」、中间「轻触照亮」、
 * 底部相册 + 胶囊「拍照给 AI NEW（识别、翻译、记住此刻、记住朋友）」+ 翻转镜头。
 * 真实 CAMERA 权限 / Camera2 预览 / 手电 / 相册（D10 走 platform.api）；
 * AI 识别无接口时胶囊明确不可用，不做假成功。
 */
@Composable
fun DiscoverScanPage(nav: WxNav) {
    val vm: DiscoverScanViewModel = viewModel()
    val ui = vm.uiState.value
    val context = LocalContext.current
    val platform = rememberDiscoverPlatform()
    val camStatus by platform.camera.status.collectAsState()
    val torchOn by platform.camera.torchOn.collectAsState()

    androidx.compose.runtime.LaunchedEffect(Unit) {
        if (camStatus == DiscoverCameraStatus.NOT_REQUESTED) platform.camera.requestPermission()
    }

    Box(modifier = Modifier.fillMaxSize().background(WxColor.ink)) {
        when (camStatus) {
            DiscoverCameraStatus.READY -> DiscoverCameraPreview(platform, Modifier.fillMaxSize())
            DiscoverCameraStatus.OPENING, DiscoverCameraStatus.REQUESTING -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text("正在打开相机…", color = WxColor.ink3, fontSize = 13.sp)
            }
            DiscoverCameraStatus.PERMISSION_DENIED -> ScanPermissionDenied(
                onRequest = { platform.camera.requestPermission() },
            )
            DiscoverCameraStatus.UNAVAILABLE -> DiscoverStateBody(
                state = DiscoverUiState.Unavailable(DiscoverPageKey.SCAN.missingLayer),
                icon = WxIcons.Nav.Camera,
                title = "扫一扫",
                dark = true,
            )
            DiscoverCameraStatus.NOT_REQUESTED -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text("等待相机权限…", color = WxColor.ink3, fontSize = 13.sp)
            }
        }

        // 顶部控制层
        ScanTopOverlay(
            onClose = { nav.pop() },
            onMine = { discoverToast(context, "「我的」扫码记录未接入：无扫码历史通道") },
            onMore = { discoverToast(context, "「更多」菜单未接入") },
        )

        // 轻触照亮（手电）
        if (camStatus == DiscoverCameraStatus.READY) {
            Column(
                modifier = Modifier.align(Alignment.Center).padding(bottom = 120.dp)
                    .clickable { platform.camera.toggleTorch() },
                horizontalAlignment = Alignment.CenterHorizontally,
            ) {
                Icon(
                    WxIcons.Nav.Flashlight,
                    contentDescription = "轻触照亮",
                    tint = if (torchOn) WxColor.yellowRec else WxColor.white,
                    modifier = Modifier.size(30.dp),
                )
                Spacer(Modifier.height(6.dp))
                Text("轻触照亮", color = WxColor.white, fontSize = 12.sp)
            }
        }

        // 底部控制层
        ScanBottomOverlay(
            modifier = Modifier.align(Alignment.BottomCenter),
            aiAvailable = ui.aiAvailable,
            onAlbum = {
                platform.album.pickImage { result ->
                    if (result.uri != null) {
                        discoverToast(context, "已选择相册图片；AI 识别未接入，仅返回相册 uri")
                    }
                }
            },
            onAi = { discoverToast(context, "AI 识别/翻译/记住此刻/记住朋友服务未接入，按钮不可用") },
            onFlip = { platform.camera.flipCamera() },
        )
    }
}

@Composable
private fun ScanTopOverlay(onClose: () -> Unit, onMine: () -> Unit, onMore: () -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .height(52.dp)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier.size(38.dp).clip(CircleShape).background(WxColor.ink.copy(alpha = 0.20f)).clickable(onClick = onClose),
            contentAlignment = Alignment.Center,
        ) { Icon(WxIcons.Nav.Close, contentDescription = "关闭", tint = WxColor.white, modifier = Modifier.size(22.dp)) }
        Spacer(Modifier.weight(1f))
        Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.clickable(onClick = onMine).padding(horizontal = 8.dp)) {
            Icon(WxIcons.Me.QrCode, contentDescription = "我的", tint = WxColor.white, modifier = Modifier.size(24.dp))
            Text("我的", color = WxColor.white, fontSize = 11.sp)
        }
        Spacer(Modifier.width(14.dp))
        Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.clickable(onClick = onMore).padding(horizontal = 8.dp)) {
            Icon(WxIcons.Nav.More, contentDescription = "更多", tint = WxColor.white, modifier = Modifier.size(24.dp))
            Text("更多", color = WxColor.white, fontSize = 11.sp)
        }
    }
}

@Composable
private fun ScanBottomOverlay(
    modifier: Modifier = Modifier,
    aiAvailable: Boolean,
    onAlbum: () -> Unit,
    onAi: () -> Unit,
    onFlip: () -> Unit,
) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = 22.dp, vertical = 28.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        Box(
            modifier = Modifier.size(48.dp).clip(CircleShape).background(WxColor.white.copy(alpha = 0.20f)).clickable(onClick = onAlbum),
            contentAlignment = Alignment.Center,
        ) { Icon(WxIcons.Nav.Album, contentDescription = "相册", tint = WxColor.white, modifier = Modifier.size(24.dp)) }

        // AI 胶囊：无接口时禁用（alpha 降低 + 点击提示），不做假识别。
        Row(
            modifier = Modifier
                .weight(1f)
                .padding(horizontal = 14.dp)
                .clip(RoundedCornerShape(24.dp))
                .background(WxColor.ink.copy(alpha = 0.80f))
                .clickable(enabled = aiAvailable, onClick = onAi)
                .padding(horizontal = 16.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text("••", color = WxColor.white, fontSize = 14.sp, fontWeight = FontWeight.Bold)
            Spacer(Modifier.width(8.dp))
            Column(modifier = Modifier.weight(1f)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text("拍照给 AI", color = WxColor.white, fontSize = 14.sp, fontWeight = FontWeight.SemiBold)
                    Spacer(Modifier.width(6.dp))
                    Box(modifier = Modifier.clip(RoundedCornerShape(4.dp)).background(WxColor.red).padding(horizontal = 4.dp, vertical = 1.dp)) {
                        Text("NEW", color = WxColor.white, fontSize = 9.sp, fontWeight = FontWeight.Bold)
                    }
                }
                Text("识别、翻译、记住此刻、记住朋友", color = WxColor.ink3, fontSize = 10.sp, maxLines = 1)
            }
        }

        Box(
            modifier = Modifier.size(48.dp).clip(CircleShape).background(WxColor.white.copy(alpha = 0.20f)).clickable(onClick = onFlip),
            contentAlignment = Alignment.Center,
        ) { Icon(WxIcons.DiscoverMore.FlipCamera, contentDescription = "翻转镜头", tint = WxColor.white, modifier = Modifier.size(24.dp)) }
    }
}

@Composable
private fun ScanPermissionDenied(onRequest: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxSize().padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Icon(WxIcons.Nav.Camera, contentDescription = null, tint = WxColor.ink3, modifier = Modifier.size(52.dp))
        Spacer(Modifier.height(14.dp))
        Text("需要相机权限", color = WxColor.white, fontSize = 16.sp, fontWeight = FontWeight.SemiBold)
        Spacer(Modifier.height(8.dp))
        Text("扫一扫需要使用相机进行预览与识别；未授权时不会显示假取景画面。", color = WxColor.ink3, fontSize = 12.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        Spacer(Modifier.height(18.dp))
        Box(
            modifier = Modifier.clip(RoundedCornerShape(20.dp)).background(WxColor.green).clickable(onClick = onRequest).padding(horizontal = 22.dp, vertical = 9.dp),
        ) { Text("开启相机权限", color = WxColor.white, fontSize = 14.sp, fontWeight = FontWeight.Medium) }
    }
}
