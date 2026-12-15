package com.wxlike.mobile.ui.v2.feature.favorites

import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/**
 * 收藏读取的真实 HTTP 实现（D6：feature 层不 import FFI；D10：走 platform/api 风格网关）。
 *
 * 契约（`crates/favorites/src/http.rs`，均需 Bearer 鉴权）：
 *  - `POST /api/v1/favorites/actions/favorite.list`  body `{limit}` → `{items:[FavoriteRecord]}`
 *  - `POST /api/v1/favorites/actions/favorite.search` body `{q, limit}` → `{items:[FavoriteRecord]}`
 *
 * 收藏“写入”由 FFI `favorite_message`（`favorite.message.add`）在聊天页完成；本页只读取/选择。
 * 运行时（真机 + 有效令牌）BLOCKED；编译期保证本文件 0 error。
 */
class AndroidHttpFavoritesGateway(
    private val baseUrl: String,
    private val authToken: String? = null,
) : FavoritesGateway {

    override suspend fun list(limit: Int): List<FavoriteItem> =
        postAction("favorite.list", JSONObject().put("limit", limit)) { obj -> parseItems(obj) }

    override suspend fun search(query: String, limit: Int): List<FavoriteItem> =
        postAction(
            "favorite.search",
            JSONObject().put("q", query).put("limit", limit),
        ) { obj -> parseItems(obj) }

    private fun parseItems(obj: JSONObject): List<FavoriteItem> {
        val arr = obj.optJSONArray("items") ?: return emptyList()
        return buildList {
            for (i in 0 until arr.length()) {
                val r = arr.optJSONObject(i) ?: continue
                val kind = r.optString("kind")
                val text = r.optString("text")
                val label = r.optString("snapshot_label")
                add(
                    FavoriteItem(
                        id = r.optString("id"),
                        title = text.ifBlank { label.ifBlank { kind.ifBlank { "未命名收藏" } } },
                        source = r.optString("source_conv").ifBlank { r.optString("source_kind") },
                        sender = r.optString("sender"),
                        dateMs = r.optLong("sent_at_ms", r.optLong("created_at", 0L)),
                        kind = kind,
                        mediaId = r.optString("media_id"),
                        sourceConv = r.optString("source_conv"),
                        sourceMsgId = r.optString("source_msg_id"),
                        thumbnailLabel = kind.ifBlank { "收藏" },
                    ),
                )
            }
        }
    }

    private inline fun <T> postAction(action: String, params: JSONObject, parse: (JSONObject) -> T): T {
        val conn = (URL(baseUrl.trimEnd('/') + "/api/v1/favorites/actions/$action").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            connectTimeout = 8000
            readTimeout = 8000
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
            if (!authToken.isNullOrBlank()) setRequestProperty("Authorization", "Bearer $authToken")
            doOutput = true
            outputStream.use { it.write(params.toString().toByteArray(Charsets.UTF_8)) }
        }
        try {
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            if (code !in 200..299) {
                val err = runCatching { JSONObject(text).optString("error") }.getOrNull()
                throw IllegalStateException("收藏加载失败（HTTP $code）${err?.let { "：$it" } ?: ""}")
            }
            return parse(JSONObject(text))
        } finally {
            conn.disconnect()
        }
    }
}
