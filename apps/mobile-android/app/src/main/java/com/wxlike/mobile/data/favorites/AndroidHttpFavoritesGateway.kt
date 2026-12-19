package com.wxlike.mobile.data.favorites

import com.wxlike.mobile.ui.v2.runCatchingCancellable
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/**
 * 收藏读取的真实 HTTP 实现（D6：data 层不 import FFI；D10：走 platform/api 风格网关）。
 *
 * 契约（`crates/favorites/src/http.rs`，均需 Bearer 鉴权）：
 *  - `POST /api/v1/favorites/actions/favorite.list`  body `{limit}` → `{items:[FavoriteRecord]}`
 *  - `POST /api/v1/favorites/actions/favorite.search` body `{q, limit}` → `{items:[FavoriteRecord]}`
 *
 * 收藏“写入”由 FFI `favorite_message`（`favorite.message.add`）在聊天页完成；本页只读取/选择。
 *
 * 可靠性（issue #637 P1-6 / Android 残留收口）：
 *  - 阻塞 HTTP 统一在注入的 [ioDispatcher]（生产为共享 `Dispatchers.IO`）执行，不卡主线程；
 *  - action 路径段经 RFC 3986 百分号编码；
 *  - 401 时若注入 [refreshHandler] 则续期一次并重试恰好一次，否则明确失败，不伪造数据。
 *
 * 生产接线（`di.AppContainer`）：
 *  - [baseUrlProvider] 每次请求实时读取容器共享 `ServerConfig.baseUrl`；
 *  - [tokenProvider] 读 `SessionTokenHolder` 当前 access token；
 *  - [refreshHandler] 复用容器实现的 `SessionRefreshTrigger` 统一 401 管道
 *    （`SessionRefreshCoordinator` 单飞续期），不绕过会话鉴权/续期。
 *
 * 运行时（真机 + 有效令牌）BLOCKED；编译期保证本文件 0 error。
 */
class AndroidHttpFavoritesGateway(
    private val baseUrlProvider: () -> String,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val tokenProvider: (suspend () -> String?)? = null,
    private val refreshHandler: (suspend () -> String?)? = null,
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

    private suspend fun currentToken(): String? =
        tokenProvider?.invoke()?.takeIf { it.isNotBlank() }

    /**
     * 路径段百分号编码（RFC 3986）：仅保留 unreserved 字符 `A-Za-z0-9-._~`，
     * 其余按 UTF-8 字节编码为 `%XX`（大写）；空格为 `%20`，不使用表单编码的 `+`。
     */
    internal fun encodePathSegment(value: String): String {
        val bytes = value.toByteArray(Charsets.UTF_8)
        val out = StringBuilder(bytes.size * 3)
        for (raw in bytes) {
            val c = raw.toInt() and 0xFF
            val isUnreserved = c in 0x30..0x39 || c in 0x41..0x5A || c in 0x61..0x7A ||
                c == 0x2D || c == 0x2E || c == 0x5F || c == 0x7E
            if (isUnreserved) {
                out.append(c.toChar())
            } else {
                out.append('%')
                out.append("0123456789ABCDEF"[c ushr 4])
                out.append("0123456789ABCDEF"[c and 0x0F])
            }
        }
        return out.toString()
    }

    private suspend fun <T> postAction(action: String, params: JSONObject, parse: (JSONObject) -> T): T {
        var retriedAfter401 = false
        var token = currentToken()
        val encodedAction = encodePathSegment(action)
        while (true) {
            val (code, text) = executeHttp(encodedAction, params, token)
            if (code == HTTP_UNAUTHORIZED && !retriedAfter401 && refreshHandler != null) {
                // 续期协程被取消时必须透传 CancellationException，不能被 runCatching 吞成 null
                // 而继续用失效令牌重试（issue #653 问题 8）。
                val refreshed = runCatchingCancellable { refreshHandler?.invoke() }.getOrNull()
                if (!refreshed.isNullOrBlank()) {
                    token = refreshed
                    retriedAfter401 = true
                    continue
                }
            }
            if (code !in 200..299) {
                val err = runCatching { JSONObject(text).optString("error") }.getOrNull()
                throw IllegalStateException("收藏加载失败（HTTP $code）${err?.let { "：$it" } ?: ""}")
            }
            return parse(JSONObject(text))
        }
    }

    /** 单次阻塞 POST；统一放到注入的 IO 调度器。 */
    private suspend fun executeHttp(
        encodedAction: String,
        params: JSONObject,
        token: String?,
    ): Pair<Int, String> = withContext(ioDispatcher) {
        // 每次请求实时取 baseUrl，避免构造时快照在服务器地址变更后失效。
        val conn = (URL(baseUrlProvider().trimEnd('/') + "/api/v1/favorites/actions/$encodedAction").openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            connectTimeout = 8000
            readTimeout = 8000
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
            if (!token.isNullOrBlank()) setRequestProperty("Authorization", "Bearer $token")
            doOutput = true
            outputStream.use { it.write(params.toString().toByteArray(Charsets.UTF_8)) }
        }
        try {
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            code to text
        } finally {
            conn.disconnect()
        }
    }

    private companion object {
        const val HTTP_UNAUTHORIZED = 401
    }
}
