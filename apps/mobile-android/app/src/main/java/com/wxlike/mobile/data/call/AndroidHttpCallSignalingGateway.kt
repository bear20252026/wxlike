package com.wxlike.mobile.data.call

import com.wxlike.mobile.ui.v2.runCatchingCancellable
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/**
 * 通话信令的真实 HTTP 实现（D10：通话走 platform/api；本类位于 `data` 层，
 * **不 import uniffi.wxlike_ffi.***，只用 JDK HttpURLConnection + org.json）。
 *
 * 契约（`crates/platform/src/call_signaling.rs`，均需 `Authorization: Bearer <token>`）：
 *  - `POST /api/call/invite`            `{callee_id, kind, conv_id?}` → CallSessionView
 *  - `POST /api/call/{id}/accept`       被叫接听
 *  - `POST /api/call/{id}/decline`      被叫拒绝
 *  - `POST /api/call/{id}/hangup`       任一方挂断
 *  - `GET  /api/call/ice`               `{enabled, reason?, uris?}`
 *
 * 无媒体通道（SFU/TURN/DTLS-SRTP）：本类只负责信令；ICE 返回 enabled=false 时
 * VM 保持“等待媒体通道”占位，绝不编造 turn: 地址或假视频。
 *
 * 可靠性（issue #637 P1-6 / Android 残留收口）：
 *  - 所有阻塞 HTTP 都在注入的 [ioDispatcher]（生产为共享 `Dispatchers.IO`）执行，
 *    禁止在主线程/ViewModel 协程上阻塞；
 *  - 路径段（callId）经 RFC 3986 百分号编码，避免注入 `?`/`#`/`/` 改变路由；
 *  - 401 时若注入了 [refreshHandler]，触发一次续期并用新 token 重试恰好一次；
 *    未注入续期钩子则明确抛 HTTP_401，不伪造接通。
 *
 * 生产接线（`di.AppContainer`）：
 *  - [baseUrlProvider] 每次请求实时读取容器共享 `ServerConfig.baseUrl`；
 *  - [tokenProvider] 读 `SessionTokenHolder` 当前 access token（与续期协调器同一份内存副本）；
 *  - [refreshHandler] 复用容器实现的 `SessionRefreshTrigger` 统一 401 管道
 *    （`SessionRefreshCoordinator` 单飞续期），不绕过会话鉴权/续期。
 *
 * 运行时验收（真机/模拟器 + 有效登录令牌）当前 BLOCKED（无设备）；
 * 编译期只保证本文件 0 error。
 */
class AndroidHttpCallSignalingGateway(
    private val baseUrlProvider: () -> String,
    private val ioDispatcher: CoroutineDispatcher = Dispatchers.IO,
    private val tokenProvider: (suspend () -> String?)? = null,
    private val refreshHandler: (suspend () -> String?)? = null,
) : CallSignalingGateway {

    override suspend fun invite(calleeId: String, kind: CallKind, convId: String?): CallSessionDto {
        val body = JSONObject()
            .put("callee_id", calleeId)
            .put("kind", kind.wire)
        if (!convId.isNullOrBlank()) body.put("conv_id", convId)
        return post("/api/call/invite", body) { parseSession(it) }
    }

    override suspend fun accept(callId: String): CallSessionDto =
        post("/api/call/${encodePathSegment(callId)}/accept", JSONObject()) { parseSession(it) }

    override suspend fun decline(callId: String): CallSessionDto =
        post("/api/call/${encodePathSegment(callId)}/decline", JSONObject()) { parseSession(it) }

    override suspend fun hangup(callId: String): CallSessionDto =
        post("/api/call/${encodePathSegment(callId)}/hangup", JSONObject()) { parseSession(it) }

    override suspend fun ice(): CallIceInfo = get("/api/call/ice") { obj ->
        CallIceInfo(
            enabled = obj.optBoolean("enabled", false),
            reason = obj.optString("reason").ifBlank { null },
            uris = obj.optJSONArray("uris")?.let { arr ->
                buildList { for (i in 0 until arr.length()) add(arr.optString(i)) }
            } ?: emptyList(),
            credentialEndpoint = obj.optString("credential_endpoint").ifBlank { null },
        )
    }

    /* ------------------------------------------------------------ HTTP 基础设施 */

    private suspend fun <T> post(path: String, body: JSONObject, parse: (JSONObject) -> T): T =
        request("POST", path, body.toString(), parse)

    private suspend fun <T> get(path: String, parse: (JSONObject) -> T): T =
        request("GET", path, null, parse)

    /**
     * 路径段百分号编码（RFC 3986）；callId 来自服务端/路由参数，不能裸拼进 URL。
     * 仅保留 unreserved 字符 `A-Za-z0-9-._~`，其余按 UTF-8 字节编码为 `%XX`（大写）；
     * 空格编码为 `%20`，不使用 `URLEncoder.encode` 的表单编码（其空格为 `+`，路径段语义错误）。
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

    private suspend fun currentToken(): String? =
        tokenProvider?.invoke()?.takeIf { it.isNotBlank() }

    private suspend fun <T> request(
        method: String,
        path: String,
        payload: String?,
        parse: (JSONObject) -> T,
    ): T {
        var retriedAfter401 = false
        var token = currentToken()
        while (true) {
            val (code, text) = executeHttp(method, path, payload, token)
            if (code == HTTP_UNAUTHORIZED && !retriedAfter401 && refreshHandler != null) {
                // 401 → 续期一次；成功则用新 token 重试原请求恰好一次（与 SessionRequestRetry 同口径）。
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
                val errCode = runCatching { JSONObject(text).optString("error") }.getOrNull()
                throw CallSignalingException(
                    "信令请求失败（HTTP $code）${errCode?.let { "：$it" } ?: ""}",
                    code = errCode ?: "HTTP_$code",
                )
            }
            return parse(JSONObject(text))
        }
    }

    /** 单次阻塞 HTTP 执行；统一放到注入的 IO 调度器，返回状态码与响应体文本。 */
    private suspend fun executeHttp(
        method: String,
        path: String,
        payload: String?,
        token: String?,
    ): Pair<Int, String> = withContext(ioDispatcher) {
        // 每次请求实时取 baseUrl，避免构造时快照在服务器地址变更后失效。
        val conn = (URL(baseUrlProvider().trimEnd('/') + path).openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 8000
            readTimeout = 8000
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
            if (!token.isNullOrBlank()) setRequestProperty("Authorization", "Bearer $token")
            if (payload != null) {
                doOutput = true
                outputStream.use { it.write(payload.toByteArray(Charsets.UTF_8)) }
            }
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

    private fun parseSession(obj: JSONObject): CallSessionDto = CallSessionDto(
        id = obj.optString("id"),
        convId = obj.optString("conv_id"),
        callerId = obj.optString("caller_id"),
        calleeId = obj.optString("callee_id"),
        kind = CallKind.fromWire(obj.optString("kind")),
        state = obj.optString("state"),
        createdAtMs = obj.optLong("created_at", 0L),
        endedAtMs = obj.optLong("ended_at", 0L),
    )

    private companion object {
        const val HTTP_UNAUTHORIZED = 401
    }
}
