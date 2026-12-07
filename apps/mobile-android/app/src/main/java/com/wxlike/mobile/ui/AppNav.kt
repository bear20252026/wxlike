package com.wxlike.mobile.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.wxlike.mobile.WxlikeApp
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.data.ServerConfig
import com.wxlike.mobile.di.CoreState
import com.wxlike.mobile.di.toDisplayText
import com.wxlike.mobile.ui.chat.ChatScreen
import com.wxlike.mobile.ui.conversations.ConversationListScreen
import com.wxlike.mobile.ui.login.LoginScreen

/** 顶层导航：核心未就绪时显示加载/真实错误；就绪后在 登录/会话/聊天 间切换。 */
@Composable
fun AppRoot() {
    val context = LocalContext.current
    val container = (context.applicationContext as WxlikeApp).container
    val coreState by container.coreState.collectAsStateWithLifecycle()

    when (val state = coreState) {
        is CoreState.Loading -> CoreLoadingScreen()
        is CoreState.Failed -> CoreErrorScreen(
            message = state.error.toDisplayText(),
            onRetry = { container.openCore() },
        )
        is CoreState.Ready -> {
            val repository = container.repository
            if (repository == null) {
                CoreErrorScreen("核心已就绪但仓库为空，请重试。", onRetry = { container.openCore() })
            } else {
                AppNav(repository, container.config, onReopenCore = { container.openCore() })
            }
        }
    }
}

@Composable
private fun CoreLoadingScreen() {
    Column(
        modifier = Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        CircularProgressIndicator()
        Text("正在打开 WxLike 核心…", modifier = Modifier.padding(top = 12.dp))
    }
}

@Composable
private fun CoreErrorScreen(message: String, onRetry: () -> Unit) {
    Column(
        modifier = Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("核心无法启动", style = MaterialTheme.typography.titleMedium)
        Text(
            message,
            style = MaterialTheme.typography.bodyMedium,
            modifier = Modifier.padding(vertical = 12.dp),
        )
        Text(
            "常见原因：未生成 UniFFI 绑定（crates/ffi/generated/kotlin）、" +
                "未用 scripts/build-rust.sh 产出 libwxlike_ffi.so，或 ABI 不匹配。",
            style = MaterialTheme.typography.bodySmall,
        )
        Button(onClick = onRetry, modifier = Modifier.padding(top = 16.dp)) {
            Text("重试打开核心")
        }
    }
}

private sealed interface Screen {
    data object Login : Screen
    data object Conversations : Screen
    data class Chat(val conv: String, val title: String) : Screen
}

@Composable
private fun AppNav(
    repository: CoreRepository,
    config: ServerConfig,
    onReopenCore: () -> Unit,
) {
    var screen by remember { mutableStateOf<Screen>(Screen.Login) }

    when (val current = screen) {
        is Screen.Login -> LoginScreen(
            repository = repository,
            config = config,
            onLoggedIn = { screen = Screen.Conversations },
            onReopenCore = onReopenCore,
        )

        is Screen.Conversations -> ConversationListScreen(
            repository = repository,
            onOpenConversation = { conv, title -> screen = Screen.Chat(conv, title) },
            onLogout = { screen = Screen.Login },
        )

        is Screen.Chat -> ChatScreen(
            repository = repository,
            conv = current.conv,
            title = current.title,
            onBack = { screen = Screen.Conversations },
        )
    }
}
