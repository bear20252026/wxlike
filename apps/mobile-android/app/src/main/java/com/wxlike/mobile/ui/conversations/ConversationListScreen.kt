package com.wxlike.mobile.ui.conversations

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Logout
import androidx.compose.material.icons.filled.Inbox
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Badge
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.data.CoreRepository
import com.wxlike.mobile.ui.components.ConnectionStatusBar
import com.wxlike.mobile.ui.components.OutboxPanel
import kotlinx.coroutines.launch
import uniffi.wxlike_ffi.ConversationRow

private const val PAGE_SIZE = 20

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ConversationListScreen(
    repository: CoreRepository,
    onOpenConversation: (conv: String, title: String) -> Unit,
    onLogout: () -> Unit,
) {
    val scope = rememberCoroutineScope()
    var rows by remember { mutableStateOf<List<ConversationRow>>(emptyList()) }
    var fromCache by remember { mutableStateOf(false) }
    var loading by remember { mutableStateOf(true) }
    var refreshing by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var visibleCount by remember { mutableStateOf(PAGE_SIZE) }
    var showOutbox by remember { mutableStateOf(false) }

    fun load(isRefresh: Boolean) {
        scope.launch {
            if (isRefresh) refreshing = true else loading = true
            error = null
            try {
                val page = repository.conversations()
                rows = page.conversations
                fromCache = page.fromCache
                visibleCount = PAGE_SIZE
            } catch (e: CoreFailure) {
                error = e.message ?: e.toString()
            } catch (t: Throwable) {
                error = t.message ?: t.toString()
            } finally {
                loading = false
                refreshing = false
            }
        }
    }

    LaunchedEffect(Unit) { load(false) }

    Scaffold(
        topBar = {
            TopAppBar(
                title = { Text("会话") },
                actions = {
                    IconButton(onClick = { showOutbox = true }) {
                        Icon(Icons.Default.Inbox, contentDescription = "本地 outbox")
                    }
                    IconButton(onClick = {
                        scope.launch { runCatching { repository.logout() } }
                        onLogout()
                    }) {
                        Icon(Icons.AutoMirrored.Filled.Logout, contentDescription = "退出登录")
                    }
                },
            )
        },
    ) { padding ->
        Column(Modifier.padding(padding).fillMaxSize()) {
            ConnectionStatusBar(repository)
            if (fromCache) {
                Text(
                    "当前为本地缓存会话（离线兜底）",
                    style = MaterialTheme.typography.labelSmall,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                )
            }

            when {
                loading && rows.isEmpty() -> Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                    CircularProgressIndicator()
                }

                error != null && rows.isEmpty() -> ErrorState(error!!) { load(false) }

                rows.isEmpty() -> EmptyState()

                else -> PullToRefreshBox(
                    isRefreshing = refreshing,
                    onRefresh = { load(true) },
                    modifier = Modifier.fillMaxSize(),
                ) {
                    val visible = rows.take(visibleCount)
                    LazyColumn(Modifier.fillMaxSize()) {
                        items(visible, key = { it.conv }) { row ->
                            ConversationRowItem(row) { onOpenConversation(row.conv, row.title) }
                        }
                        if (visibleCount < rows.size) {
                            item {
                                OutlinedButton(
                                    onClick = { visibleCount += PAGE_SIZE },
                                    modifier = Modifier.fillMaxWidth().padding(8.dp),
                                ) { Text("加载更多（${rows.size - visibleCount}）") }
                            }
                        }
                    }
                }
            }
        }
    }

    if (showOutbox) {
        AlertDialog(
            onDismissRequest = { showOutbox = false },
            title = { Text("本地缓存 / outbox") },
            text = { OutboxPanel(repository) },
            confirmButton = { TextButton(onClick = { showOutbox = false }) { Text("关闭") } },
        )
    }
}

@Composable
private fun ConversationRowItem(row: ConversationRow, onClick: () -> Unit) {
    Card(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 12.dp, vertical = 4.dp)
            .clickable(onClick = onClick),
    ) {
        Row(
            Modifier.padding(12.dp).fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(Modifier.weight(1f)) {
                Text(row.title.ifEmpty { row.conv }, style = MaterialTheme.typography.titleSmall)
                Text(
                    "${row.kind} · ${row.members} 成员",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            if (row.pending > 0) {
                Badge { Text("${row.pending} 待发") }
            }
            when {
                row.unread < 0 -> Text("未读未知", style = MaterialTheme.typography.labelSmall)
                row.unread > 0 -> Badge { Text("${row.unread}") }
            }
        }
    }
}

@Composable
private fun EmptyState() {
    Box(Modifier.fillMaxSize().padding(24.dp), contentAlignment = Alignment.Center) {
        Text("暂无会话。若已登录仍为空，请检查服务端与网络；离线时会显示本地缓存。")
    }
}

@Composable
private fun ErrorState(message: String, onRetry: () -> Unit) {
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        verticalArrangement = Arrangement.Center,
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text("加载失败", style = MaterialTheme.typography.titleMedium)
        Text(message, style = MaterialTheme.typography.bodyMedium, modifier = Modifier.padding(vertical = 8.dp))
        OutlinedButton(onClick = onRetry) { Text("重试") }
    }
}
