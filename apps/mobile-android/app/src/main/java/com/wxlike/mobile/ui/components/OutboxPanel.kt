package com.wxlike.mobile.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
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
import com.wxlike.mobile.ui.v2.data.outbox.OutboxRepositoryAdapter
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxEntry
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxEntryState
import com.wxlike.mobile.ui.v2.domain.outbox.OutboxSummary
import com.wxlike.mobile.ui.v2.domain.outbox.canRetry
import com.wxlike.mobile.ui.v2.domain.outbox.displayLabel
import com.wxlike.mobile.ui.v2.domain.outbox.summaryText
import kotlinx.coroutines.launch

/**
 * 本地缓存 / outbox 面板：直接读 WxlikeClient 的持久 outbox（Rust SQLite），
 * 不另造第二套发送队列。支持刷新、立即补发、单条重试/丢弃。
 * 重启后由 Rust 恢复队列，Kotlin 只做展示与操作。
 */
@Composable
fun OutboxPanel(repository: CoreRepository, modifier: Modifier = Modifier) {
    val scope = rememberCoroutineScope()
    // 发件箱走 outbox domain 接口（A-2）：保留 CoreRepository 外部签名（ui/conversations
    // 的 ConversationListScreen 具名传参，C-3 并行代理在改、不能动调用方），组件内部派生 adapter。
    val outbox = remember(repository) { OutboxRepositoryAdapter(repository) }
    var summary by remember { mutableStateOf<OutboxSummary?>(null) }
    var loading by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    var actionMsg by remember { mutableStateOf<String?>(null) }

    fun refresh() {
        scope.launch {
            loading = true
            error = null
            try {
                summary = outbox.status()
            } catch (e: CoreFailure) {
                error = e.message ?: e.toString()
            } catch (t: Throwable) {
                error = t.message ?: t.toString()
            } finally {
                loading = false
            }
        }
    }

    LaunchedEffect(Unit) { refresh() }

    Card(modifier = modifier.fillMaxWidth()) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("本地 outbox（core 持久队列）", style = MaterialTheme.typography.titleSmall)
                if (loading) CircularProgressIndicator(modifier = Modifier.heightIn(min = 16.dp).padding(2.dp))
                androidx.compose.foundation.layout.Spacer(Modifier.weight(1f))
                OutlinedButton(onClick = { refresh() }) { Text("刷新") }
                Button(onClick = {
                    scope.launch {
                        try {
                            val report = outbox.flush()
                            actionMsg = report.summaryText()
                            refresh()
                        } catch (e: CoreFailure) {
                            error = e.message
                        }
                    }
                }) { Text("立即补发") }
            }

            val s = summary
            if (s != null) {
                Text(
                    "待发送 ${s.pending} · 失败 ${s.failed} · CoreHandle 工作队列 ${outbox.coreHandlePendingJobs()}",
                    style = MaterialTheme.typography.bodySmall,
                )
                if (s.entries.isEmpty()) {
                    Text("队列为空（消息发送后由 Rust 持久化，重启自动恢复）。", style = MaterialTheme.typography.bodySmall)
                } else {
                    LazyColumn(modifier = Modifier.heightIn(max = 260.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                        items(s.entries, key = { it.taskId }) { entry ->
                            OutboxEntryRow(
                                entry = entry,
                                onRetry = {
                                    scope.launch {
                                        try {
                                            summary = outbox.retry(entry.taskId)
                                            actionMsg = "已重试 ${entry.taskId}"
                                        } catch (e: CoreFailure) {
                                            error = e.message
                                        }
                                    }
                                },
                                onDrop = {
                                    scope.launch {
                                        try {
                                            outbox.drop(entry.taskId)
                                            actionMsg = "已丢弃 ${entry.taskId}"
                                            refresh()
                                        } catch (e: CoreFailure) {
                                            error = e.message
                                        }
                                    }
                                },
                            )
                        }
                    }
                }
            }

            error?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
            actionMsg?.let { Text(it, style = MaterialTheme.typography.bodySmall) }
        }
    }
}

@Composable
private fun OutboxEntryRow(
    entry: OutboxEntry,
    onRetry: () -> Unit,
    onDrop: () -> Unit,
) {
    Card(modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.padding(8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    entry.state.displayLabel(),
                    style = MaterialTheme.typography.labelMedium,
                    color = when (entry.state) {
                        OutboxEntryState.FAILED -> MaterialTheme.colorScheme.error
                        OutboxEntryState.SENT -> MaterialTheme.colorScheme.primary
                        OutboxEntryState.PENDING -> MaterialTheme.colorScheme.onSurface
                    },
                )
                Text(entry.kind, style = MaterialTheme.typography.labelSmall)
                androidx.compose.foundation.layout.Spacer(Modifier.weight(1f))
                Text("尝试 ${entry.attempts}", style = MaterialTheme.typography.labelSmall)
            }
            Text("会话 ${entry.conv} · ${entry.text.take(60)}", style = MaterialTheme.typography.bodySmall)
            if (entry.lastError.isNotEmpty()) {
                Text("错误：${entry.lastError}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (entry.state.canRetry()) {
                    OutlinedButton(onClick = onRetry) { Text("重试") }
                }
                OutlinedButton(onClick = onDrop) { Text("丢弃") }
            }
        }
    }
}
