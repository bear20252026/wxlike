package com.wxlike.mobile.ui.v2.feature.media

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
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.wxlike.mobile.ui.v2.WxNav
import com.wxlike.mobile.ui.v2.components.LocalWxToast
import com.wxlike.mobile.ui.v2.components.WxIcons
import com.wxlike.mobile.ui.v2.pages.discover.platform.DiscoverCameraPreview
import com.wxlike.mobile.ui.v2.pages.discover.platform.DiscoverCameraStatus
import com.wxlike.mobile.ui.v2.pages.discover.platform.rememberDiscoverPlatform

/**
 * 拍摄页（Phase 1，D7：一页一文件）。
 *
 * 视觉按原图：全屏相机预览 + 左上关闭 + 底部闪光 / 快门 / 翻转。
 * 相机实现**复用** `discover/platform` 的 Camera2 预览、手电（setTorchMode）、前后摄翻转，
 * 不建第二套 Camera2/ActivityResult（D10）。
 *
 * 回传契约：拍完通过 [onCaptured] 把**文件 uri** 回传给调用方，本页**不直接发送**。
 *
 * 诚实 BLOCKED：当前 `DiscoverCameraApi` 只暴露预览/手电/翻转，**未暴露 still capture
 * （ImageReader + JPEG 落盘）**，因此快门在 Phase 1 不生成假文件，只给出明确阻塞提示；
 * 待 Phase 2 在同一 platform 上追加 `takePicture` 后，快门调用 [onCaptured]。
 * 无相机/权限被拒时显示明确状态，不黑屏、不造假预览。
 */
@Composable
fun CameraCaptureScreen(
    nav: WxNav,
    onCaptured: (String) -> Unit = {},
) {
    val toast = LocalWxToast.current
    val platform = rememberDiscoverPlatform()
    val status by platform.camera.status.collectAsState()
    val torchOn by platform.camera.torchOn.collectAsState()

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        // 预览：READY/OPENING 时放置 Camera2 TextureView。
        if (status == DiscoverCameraStatus.READY || status == DiscoverCameraStatus.OPENING) {
            DiscoverCameraPreview(platform, Modifier.fillMaxSize())
        }

        // 左上关闭。
        Box(
            Modifier.align(Alignment.TopStart).padding(16.dp).size(40.dp).clip(CircleShape)
                .background(Color(0x55000000)).clickable { nav.pop() },
            contentAlignment = Alignment.Center,
        ) { Icon(WxIcons.Nav.Close, contentDescription = "关闭", tint = Color.White, modifier = Modifier.size(24.dp)) }

        // 权限/不可用遮罩。
        when (status) {
            DiscoverCameraStatus.PERMISSION_DENIED -> CameraBlockedPanel(
                title = "相机权限被拒绝",
                desc = "请在系统设置中允许 WxLike 使用相机后重试；当前不会显示假预览。",
                actionLabel = "重新请求权限",
                onAction = { platform.camera.requestPermission() },
            )
            DiscoverCameraStatus.UNAVAILABLE -> CameraBlockedPanel(
                title = "相机不可用",
                desc = "设备无可用相机或被占用（Camera2 打开失败）。",
                actionLabel = "重试",
                onAction = { platform.camera.requestPermission() },
            )
            DiscoverCameraStatus.NOT_REQUESTED -> CameraBlockedPanel(
                title = "开启相机",
                desc = "拍摄需要 CAMERA 运行时权限。",
                actionLabel = "允许并开启",
                onAction = { platform.camera.requestPermission() },
            )
            else -> Unit
        }

        // 底部控制：闪光 / 快门 / 翻转。
        Row(
            Modifier.align(Alignment.BottomCenter).fillMaxWidth().padding(bottom = 40.dp, top = 24.dp),
            horizontalArrangement = Arrangement.SpaceEvenly,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            BottomCircle(
                icon = WxIcons.Nav.Flashlight,
                label = if (torchOn) "闪光开" else "闪光",
                onClick = { platform.camera.toggleTorch() },
            )
            Box(
                Modifier.size(72.dp).clip(CircleShape).background(Color.White)
                    .clickable {
                        // Phase 1：platform 未暴露 takePicture，明确阻塞，不回传假路径。
                        toast("拍照落盘未接入：相机预览/手电/翻转已复用，still capture 待 Phase 2 扩展；未生成文件。")
                    },
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(60.dp).clip(CircleShape).background(Color.Black))
                Box(Modifier.size(52.dp).clip(CircleShape).background(Color.White))
            }
            BottomCircle(
                icon = WxIcons.DiscoverMore.FlipCamera,
                label = "翻转",
                onClick = { platform.camera.flipCamera() },
            )
        }
    }
}

@Composable
private fun BottomCircle(icon: androidx.compose.ui.graphics.vector.ImageVector, label: String, onClick: () -> Unit) {
    Column(horizontalAlignment = Alignment.CenterHorizontally) {
        Box(
            Modifier.size(48.dp).clip(CircleShape).background(Color(0x55FFFFFF)).clickable(onClick = onClick),
            contentAlignment = Alignment.Center,
        ) { Icon(icon, contentDescription = label, tint = Color.White, modifier = Modifier.size(24.dp)) }
        Spacer(Modifier.height(6.dp))
        Text(label, color = Color.White.copy(alpha = 0.85f), fontSize = 12.sp)
    }
}

@Composable
private fun CameraBlockedPanel(title: String, desc: String, actionLabel: String, onAction: () -> Unit) {
    Column(
        Modifier.fillMaxSize().padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text(title, color = Color.White, fontSize = 18.sp, fontWeight = FontWeight.Medium)
        Spacer(Modifier.height(8.dp))
        Text(desc, color = Color.White.copy(alpha = 0.7f), fontSize = 13.sp, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
        Spacer(Modifier.height(18.dp))
        Box(Modifier.clip(RoundedCornerShape(8.dp)).background(Color(0xFF07C160)).clickable(onClick = onAction).padding(horizontal = 24.dp, vertical = 10.dp)) {
            Text(actionLabel, color = Color.White, fontSize = 14.sp)
        }
    }
}
