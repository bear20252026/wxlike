package com.wxlike.mobile.ui.v2.feature.favorites

/**
 * “发送收藏”页纯模型（Phase 1）。
 *
 * 数据真实来源：服务端收藏域 `POST /api/v1/favorites/actions/favorite.list`
 * 与 `favorite.search`（`crates/favorites/src/http.rs`），FFI 侧 `favorite_message`
 * 仅负责“收藏写入”，本页是“读取/选择并发送”，故走 HTTP 网关（D6：UI 不 import FFI）。
 *
 * 边界：本文件不依赖 android.* / androidx，可被 kotlinc + JUnit4 独立编译。
 */

/** 顶部 tab（“最近使用/文件/链接/语音/小程序”）；下拉可切换，客户端按 kind 过滤。 */
enum class FavoriteTab(val label: String) {
    RECENT("最近使用"),
    FILE("文件"),
    LINK("链接"),
    VOICE("语音"),
    MINI("小程序"),
    ;

    companion object {
        fun fromLabel(label: String?): FavoriteTab =
            entries.firstOrNull { it.label == label } ?: RECENT
    }
}

/** 收藏列表行 UiModel（已从服务端 snake_case 记录映射，UI 不接触原始 JSON/FFI）。 */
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

/** 收藏读取网关（真实 HTTP 实现见 AndroidHttpFavoritesGateway）。 */
interface FavoritesGateway {
    /** 最近使用/全量列表：`favorite.list`。 */
    suspend fun list(limit: Int = 50): List<FavoriteItem>

    /** 关键字搜索：`favorite.search`。 */
    suspend fun search(query: String, limit: Int = 50): List<FavoriteItem>
}

/**
 * 收藏发送器（Phase 2 由聊天附件面板注入真实 forwardMessage/msg.send）。
 * Phase 1 独立路由可为 null：此时“发送”明确阻塞，绝不伪造已发送。
 */
interface FavoritesSendSender {
    suspend fun sendToConversation(conversationId: String, item: FavoriteItem): Result<Unit>
}

/** 一页一 UiState（D7）：加载 / 成功 / 空 / 失败 四态齐全。 */
sealed interface FavoritesUiState {
    /** 首次加载或切换 tab/搜索中。 */
    data object Loading : FavoritesUiState

    /** 加载成功（可能为空列表，由页面区分“无数据/分类无结果”）。 */
    data class Ready(
        val items: List<FavoriteItem>,
        val tab: FavoriteTab,
        val query: String,
        val selectedId: String? = null,
    ) : FavoritesUiState

    /** 失败（网络/鉴权/服务端错误），可重试。 */
    data class Failed(val message: String, val tab: FavoriteTab, val query: String) : FavoritesUiState
}
