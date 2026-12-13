package com.wxlike.mobile.ui.v2.pages.favorites

/**
 * 「收藏」页纯 Kotlin 逻辑（B-2 从 拆分前的合集文件 下沉；零 Compose、零 uniffi）。
 *
 * 本页为诚实阻塞态（BLOCKED）：favorite.* 无 FFI 方法、服务端无路由、无收藏媒体平面，
 * 不渲染任何伪造收藏条目。UiState 只承载阻塞说明文案与只读功能行，文案与旧 旧合集·FavoritesPage 逐字一致。
 */
data class FavoritesPageUiState(
    val title: String,
    val missingLayer: String,
    val detail: String,
    val blockedRows: List<Pair<String, String>>,
)

/** 构造「收藏」页阻塞态（纯函数，便于 JVM 单测断言文案与行数）。 */
fun favoritesPageUiState(): FavoritesPageUiState = FavoritesPageUiState(
    title = "收藏",
    missingLayer = "FFI 无 favorite.* 方法（列表/新增/删除均未导出）；服务端无收藏路由；无收藏媒体平面。",
    detail = "当前版本不渲染任何演示收藏条目，也不提供收藏、删除等写操作。",
    blockedRows = listOf(
        "收藏文章/图片" to "收藏缺 FFI favorite.create 与媒体平面，当前不可用",
        "删除收藏" to "删除缺 FFI favorite.delete 与服务端路由，当前不可用",
    ),
)
