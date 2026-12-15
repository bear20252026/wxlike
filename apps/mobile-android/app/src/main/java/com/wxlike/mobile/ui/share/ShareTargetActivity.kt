package com.wxlike.mobile.ui.share

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.material3.Surface
import androidx.compose.ui.Modifier
import com.wxlike.mobile.MainActivity
import com.wxlike.mobile.WxlikeApp
import com.wxlike.mobile.ui.v2.WxColor

/**
 * 系统分享入口 Activity（独立任务/Activity，**不**复用 MainActivity 的 Compose 导航栈）。
 *
 * 选型理由（见报告）：
 * - 分享是一次性、隔离的交互（接收 → 预览 → 选会话 → 发送 → 关闭），独立 Activity 不会
 *   打断 MainActivity 的登录/导航状态，也无需 `singleTask + onNewIntent` 的复杂状态同步；
 * - 与主进程共享同一个 [WxlikeApp.container]（CoreRepository/登录态），不另建核心；
 * - 发送完成后 `finish()` 回到来源 App，符合系统分享的预期。
 *
 * 仅注册三类 intent-filter（见 AndroidManifest）：text/plain、image 通配单图、image 通配多图。
 * 通用文件（application 通配）刻意不注册，进入后由 [ShareIntentParser] 给出 BLOCKED 提示。
 */
class ShareTargetActivity : ComponentActivity() {

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()

        val input = extractInput(intent)
        val container = (applicationContext as WxlikeApp).container

        setContent {
            Surface(modifier = Modifier.fillMaxSize(), color = WxColor.page) {
                ShareTargetScreen(
                    input = input,
                    container = container,
                    onClose = { finish() },
                    onOpenMain = {
                        startActivity(Intent(this, MainActivity::class.java))
                        finish()
                    },
                )
            }
        }
    }

    /** 从 [Intent] 抽取纯数据 [ShareIntentInput]；Android 类型转换只发生在这里。 */
    private fun extractInput(intent: Intent?): ShareIntentInput {
        if (intent == null) return ShareIntentInput(action = null, type = null)

        val action = intent.action
        val type = intent.type
        val extraText = intent.getStringExtra(Intent.EXTRA_TEXT)
        val singleStream = intent.getParcelableExtra<Uri>(Intent.EXTRA_STREAM)

        // SEND_MULTIPLE 的 EXTRA_STREAM 是 ArrayList<Uri>；部分分享方也会把多项放进 ClipData。
        val multiStreams = @Suppress("DEPRECATION", "UNCHECKED_CAST")
            (intent.getParcelableArrayListExtra<Uri>(Intent.EXTRA_STREAM) ?: emptyList())

        val clipItems = buildList {
            intent.clipData?.let { clip ->
                for (i in 0 until clip.itemCount) {
                    val uri = clip.getItemAt(i).uri ?: continue
                    add(ShareClipItem(uri.toString(), contentResolver.getType(uri)))
                }
            }
            multiStreams.forEach { uri ->
                // buildList 接收者即 MutableList<ShareClipItem>，直接用 none{} 去重；
                // 不能在初始化器里引用尚未赋值的局部 val clipItems（自引用未解析）。
                if (none { it.uriString == uri.toString() }) {
                    add(ShareClipItem(uri.toString(), contentResolver.getType(uri)))
                }
            }
        }
        val clipText = intent.clipData?.takeIf { it.itemCount > 0 }
            ?.getItemAt(0)?.text?.toString()

        return ShareIntentInput(
            action = action,
            type = type,
            extraText = extraText,
            streamUri = singleStream?.toString(),
            clipItems = clipItems,
            clipText = clipText,
        )
    }
}
