package com.wxlike.mobile.data.favorites

/**
 * 收藏读取网关契约与线模型（issue #637 Android 残留：feature 层旁路 HTTP gateway
 * 物理下沉 `data` 层并接生产 DI）。
 *
 * 数据真实来源：服务端收藏域 `POST /api/v1/favorites/actions/favorite.list`
 * 与 `favorite.search`（`crates/favorites/src/http.rs`），FFI 侧 `favorite_message`
 * 仅负责“收藏写入”，本页是“读取/选择并发送”，故走 HTTP 网关（D6：UI 不 import FFI）。
 *
 * 边界：本文件不依赖 android.* / androidx，可被 kotlinc + JUnit4 独立编译。
 * UI 层（`ui.v2.feature.favorites`）只依赖本契约与 [FavoriteItem]；生产实现由
 * `di.AppContainer` 装配，经 CompositionLocal 传给 FavoritesSendScreen/ViewModel，
 * Composable 内不再直接 new HTTP 网关、也不再直接读 `ServerConfig`。
 */

/** 收藏列表行数据（已从服务端 snake_case 记录映射，UI 不接触原始 JSON/FFI）。 */
data class FavoriteItem(
    val id: String,
    val title: String,
    val source: String,
    val sender: String,
    val dateMs: Long,
    val kind: String,
    val mediaId: String = "",
    val sourceConv: String = "",
    val sourceMsgId: String = "",
    val thumbnailLabel: String = "",
)

/** 收藏读取网关（真实 FFI 实现见 [FfiFavoritesGateway]，401 走 SessionExecutor 统一刷新重试）。 */
interface FavoritesGateway {
    /** 最近使用/全量列表：`favorite.list`。 */
    suspend fun list(limit: Int = 50): List<FavoriteItem>

    /** 关键字搜索：`favorite.search`。 */
    suspend fun search(query: String, limit: Int = 50): List<FavoriteItem>
}
