package com.wxlike.mobile.ui.v2.pages.settings

import com.wxlike.mobile.ui.v2.domain.outbox.OutboxSummary

/**
 * 设置页纯 Kotlin 逻辑（B-2 从 拆分前的合集文件 下沉；零 Compose、零 uniffi）。
 *
 * 设置页为 PARTIAL：退出登录（真实 logout）、服务器地址只读、连接态只读、发件箱状态读取与手动补发
 * （经 OutboxRepository / SessionRepository 三层，不直接 import FFI）；其余二级页均为 BLOCKED。
 * 本文件承载唯一 [SettingsUiState] 与展示派生纯函数，文案与旧 旧合集·SettingsPage 逐字一致。
 */
data class SettingsUiState(
    val search: String = "",
    val showMatrix: Boolean = false,
    // 发件箱
    val outbox: OutboxSummary? = null,
    val outboxError: String? = null,
    val outboxBusy: Boolean = false,
    val outboxRefresh: Int = 0,
    val flushMsg: String? = null,
    // 登出
    val loggingOut: Boolean = false,
    val logoutError: String? = null,
    // 服务器地址（来自 AppContainer.config.baseUrl，只读）
    val baseUrl: String = "",
)

/** 服务器地址行副文案：空配置显示「未配置」（旧 `baseUrl.ifBlank { "未配置" }`）。 */
fun serverAddressSublabel(baseUrl: String): String = baseUrl.ifBlank { "未配置" }

/**
 * 发件箱行副文案（与旧 SettingsPage 内联 when 逐字一致）：
 * 加载中（忙且尚无数据）→ 错误 → 待发/失败计数 → 暂无状态。
 */
fun outboxSublabel(outbox: OutboxSummary?, busy: Boolean, error: String?): String = when {
    busy && outbox == null -> "加载中…"
    error != null -> "错误：$error"
    outbox != null -> "待发 ${outbox.pending} · 失败 ${outbox.failed}"
    else -> "暂无状态（点击刷新）"
}

/** 补发成功提示（旧 `"已补发：发送 ${report.sent}，重试 ${report.retrying}，失败 ${report.failed}"`）。 */
fun flushOutboxMessage(sent: Long, retrying: Long, failed: Long): String =
    "已补发：发送 $sent，重试 $retrying，失败 $failed"

/** 「立即补发」行副文案：无结果时给操作说明（旧 `flushMsg ?: "将发送队列中的消息重新提交（flushOutbox）"`）。 */
fun flushCellSublabel(flushMsg: String?): String =
    flushMsg ?: "将发送队列中的消息重新提交（flushOutbox）"

/** 「退出登录」行副文案：登出中 / 常态说明（旧内联 when）。 */
fun logoutSublabel(loggingOut: Boolean): String =
    if (loggingOut) "正在退出…" else "repo.logout() 真实登出，成功后返回登录页"

/** 设置搜索框点击 toast（诚实占位：无设置检索 FFI/服务端通道）。 */
const val SETTINGS_SEARCH_UNAVAILABLE_TOAST = "设置项搜索未接入：无设置检索 FFI/服务端路由"

/** 「插件功能」点击 toast（FFI 无插件/扩展方法，服务端无路由）。 */
const val SETTINGS_PLUGIN_UNAVAILABLE_TOAST = "插件功能未接入：FFI 无插件/扩展方法，服务端无路由"
