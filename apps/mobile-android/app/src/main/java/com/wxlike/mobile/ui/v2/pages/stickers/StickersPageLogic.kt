package com.wxlike.mobile.ui.v2.pages.stickers

/**
 * 「表情」页纯 Kotlin 逻辑（B-2 从 拆分前的合集文件 下沉；零 Compose、零 uniffi）。
 *
 * 表情来自本地内置表情包（BuiltInEmoji，不依赖 sticker.* / 服务端资源路由）。
 * 本文件只承载 UiState 与展示文案/计数派生；图片资源加载与 Context 相关逻辑留在 Screen/Widgets。
 * 文案与旧 旧合集·StickersPage 逐字一致。
 */
data class StickersPageUiState(
    /** 全部内置表情数量（BuiltInEmoji.items.size）。 */
    val emojiCount: Int = 0,
    /** 最近使用表情数量（BuiltInEmoji.recent.size）。 */
    val recentCount: Int = 0,
)

/** 表情网格列数（旧实现固定 6 列）。 */
const val STICKERS_GRID_COLUMNS = 6

/** 顶部标题后缀：「 · N 个 · 已随安装包内置」。 */
fun stickersBuiltInSuffix(total: Int): String = " · $total 个 · 已随安装包内置"

/** 「所有表情」标题后缀：「 · N 个」。 */
fun stickersAllSuffix(total: Int): String = " · $total 个"

const val STICKERS_RECENT_TITLE = "最近使用"
const val STICKERS_RECENT_EMPTY_HINT = "在聊天里点选表情后会出现在这里"
const val STICKERS_ALL_TITLE = "所有表情"
const val STICKERS_FOOTER =
    "在聊天输入栏点表情按钮，可连续选择多个；发送时合并为一条表情消息，不依赖网络下载。"
