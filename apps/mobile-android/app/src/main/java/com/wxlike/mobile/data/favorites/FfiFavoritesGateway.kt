package com.wxlike.mobile.data.favorites

import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.data.session.SessionExecutor
import uniffi.wxlike_ffi.FfiFavoriteRecord

/**
 * 收藏读取网关的 FFI 薄适配（issue #685：下线 Android 重复 HTTP 胶水）。
 *
 * 旧实现 `AndroidHttpFavoritesGateway` 在 Kotlin 侧用 HttpURLConnection 重放
 * `favorite.list` / `favorite.search` 并内部自造 401 刷新重试；现统一为：
 *  1. 传输/鉴权/错误分类全部走 Rust FFI（[WxlikeCore.favoriteList]/[WxlikeCore.favoriteSearch]，
 *     `self.http()` 自动带当前 access token，`classify` 保留 HTTP 状态/服务端 error code）；
 *  2. 401 由 [SessionExecutor.withSessionRetry] 捕获 [CoreFailure.Unauthorized] →
 *     AppContainer 统一 FFI `refresh_session()` → 重试原请求恰好一次，**不另造第二套刷新**；
 *  3. FFI 已按 [FavoriteItem] 口径完成字段回退映射（title/source/dateMs/thumbnailLabel），
 *     本类只做 Record → 契约模型的机械转换，UI 零业务改动。
 *
 * 收藏写入仍由 `CoreRepository.favoriteMessage`（`favorite.message.add`）承担，不在本类。
 */
class FfiFavoritesGateway(
    private val wxlikeProvider: () -> WxlikeCore?,
    private val sessionExecutor: SessionExecutor,
) : FavoritesGateway {

    override suspend fun list(limit: Int): List<FavoriteItem> =
        execute { core -> core.favoriteList(limit.toLong()) }

    override suspend fun search(query: String, limit: Int): List<FavoriteItem> =
        execute { core -> core.favoriteSearch(query, limit.toLong()) }

    /**
     * 统一包裹 list/search：SessionExecutor 负责 401→刷新→重试一次；
     * 重试耗尽后的 [CoreFailure] 转成 [IllegalStateException]（与旧网关失败类型一致，
     * UI 既有 catch 无需改动），刷新临时不可用异常原样上抛。
     */
    private suspend fun execute(
        block: suspend (WxlikeCore) -> List<FfiFavoriteRecord>,
    ): List<FavoriteItem> {
        val records = try {
            sessionExecutor.withSessionRetry {
                val core = wxlikeProvider()
                    ?: throw CoreFailure.Unexpected("WxlikeCore 未就绪，无法读取收藏")
                block(core)
            }
        } catch (e: CoreFailure) {
            throw IllegalStateException("收藏加载失败：${e.message ?: e.stableCode()}", e)
        }
        return records.map { it.toItem() }
    }

    private fun FfiFavoriteRecord.toItem(): FavoriteItem = FavoriteItem(
        id = id,
        title = title,
        source = source,
        sender = sender,
        dateMs = dateMs,
        kind = kind,
        mediaId = mediaId,
        sourceConv = sourceConv,
        sourceMsgId = sourceMsgId,
        thumbnailLabel = thumbnailLabel,
    )
}
