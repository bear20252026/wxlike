package com.wxlike.mobile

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
        setContent {
            Surface(
                modifier = Modifier.fillMaxSize(),
                color = WxColor.page,
            ) {
                WxV2Root()
            }
        }
    }
}
