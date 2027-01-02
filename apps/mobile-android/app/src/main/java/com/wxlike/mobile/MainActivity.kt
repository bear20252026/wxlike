package com.wxlike.mobile

import android.Manifest
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import com.wxlike.mobile.ui.v2.WxColor
import com.wxlike.mobile.ui.v2.WxV2Root

/**
 * 入口：UI v2（27 个手机端页面，纯 Compose）。
 *
 * 真实核心仍由 [WxlikeApp] 的 AppContainer 打开；v2 页面通过 LocalWxRepository
 * 拿到带有真实契约的 CoreRepository（会话/消息/登录/outbox），拿不到时退化为
 * 显式标注的演示态。旧的 AppRoot（登录/会话/聊天三页）遗留编译链已在 C-3 删除，
 * 当前唯一入口为 [WxV2Root]。
 */
class MainActivity : ComponentActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        requestNotificationPermissionOnce()
        setContent {
            Surface(
                modifier = Modifier.fillMaxSize(),
                color = WxColor.page,
            ) {
                WxV2Root()
            }
        }
    }

    /** Android 13+ 通知权限：只请求一次，拒绝后不反复打扰；推送仍可注册但静默不展示。 */
    private fun requestNotificationPermissionOnce() {
        if (Build.VERSION.SDK_INT < 33) return
        if (checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED) return
        val prefs = getSharedPreferences("push", MODE_PRIVATE)
        if (prefs.getBoolean("notification_asked", false)) return
        prefs.edit().putBoolean("notification_asked", true).apply()
        requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 1001)
    }
}
