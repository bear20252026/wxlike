package com.wxlike.mobile.ui.v2.pages.status

/**
 * 「我的状态」页纯 Kotlin 逻辑（B-2 从 拆分前的合集文件 下沉；零 Compose、零 uniffi）。
 *
 * 本页为诚实阻塞态（BLOCKED）：status.* 无 FFI 方法、服务端无路由、无图片/视频媒体平面，
 * 不渲染任何伪造状态条目。UiState 只承载阻塞说明文案与只读功能行，文案与旧 旧合集·StatusPage 逐字一致。
 */
data class StatusPageUiState(
    val title: String,
    val missingLayer: String,
    val detail: String,
    val blockedRows: List<Pair<String, String>>,
)

/** 构造「状态」页阻塞态（纯函数，便于 JVM 单测断言文案与行数）。 */
fun statusPageUiState(): StatusPageUiState = StatusPageUiState(
    title = "状态",
    missingLayer = "FFI 无 status.* 方法（发布/可见范围/朋友状态均未导出）；服务端无状态路由；无图片/视频媒体平面。",
    detail = "当前版本不渲染任何演示状态，也不提供发布、点赞等写操作。",
    blockedRows = listOf(
        "发布新状态" to "发布缺 FFI status.create 与媒体平面，当前不可用",
        "朋友状态" to "状态列表缺 FFI status.list 与服务端路由，当前不可用",
    ),
)
