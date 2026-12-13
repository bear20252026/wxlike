package com.wxlike.mobile.ui.v2.feature.call

import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

/**
 * 通话信令的真实 HTTP 实现（D10：通话走 platform/api；本类位于 feature 层，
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
 * 运行时验收（真机/模拟器 + 有效登录令牌）当前 BLOCKED（无设备）；
 * 编译期只保证本文件 0 error。令牌由接线层（WxNav/Phase 2 聊天面板）从会话注入，
 * Phase 1 独立路由可传 null（服务端 401 → 明确失败，不伪造接通）。
 */
class AndroidHttpCallSignalingGateway(
    private val baseUrl: String,
    private val authToken: String? = null,
) : CallSignalingGateway {

    override suspend fun invite(calleeId: String, kind: CallKind, convId: String?): CallSessionDto {
        val body = JSONObject()
            .put("callee_id", calleeId)
            .put("kind", kind.wire)
        if (!convId.isNullOrBlank()) body.put("conv_id", convId)
        return post("/api/call/invite", body) { parseSession(it) }
    }

    override suspend fun accept(callId: String): CallSessionDto =
        post("/api/call/$callId/accept", JSONObject()) { parseSession(it) }

    override suspend fun decline(callId: String): CallSessionDto =
        post("/api/call/$callId/decline", JSONObject()) { parseSession(it) }

    override suspend fun hangup(callId: String): CallSessionDto =
        post("/api/call/$callId/hangup", JSONObject()) { parseSession(it) }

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

    private inline fun <T> post(path: String, body: JSONObject, parse: (JSONObject) -> T): T =
        request("POST", path, body.toString(), parse)

    private inline fun <T> get(path: String, parse: (JSONObject) -> T): T =
        request("GET", path, null, parse)

    private inline fun <T> request(
        method: String,
        path: String,
        payload: String?,
        parse: (JSONObject) -> T,
    ): T {
        val conn = (URL(baseUrl.trimEnd('/') + path).openConnection() as HttpURLConnection).apply {
            requestMethod = method
            connectTimeout = 8000
            readTimeout = 8000
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
            if (!authToken.isNullOrBlank()) setRequestProperty("Authorization", "Bearer $authToken")
            if (payload != null) {
                doOutput = true
                outputStream.use { it.write(payload.toByteArray(Charsets.UTF_8)) }
            }
        }
        try {
            val code = conn.responseCode
            val stream = if (code in 200..299) conn.inputStream else conn.errorStream
            val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
            if (code !in 200..299) {
                val errCode = runCatching { JSONObject(text).optString("error") }.getOrNull()
                throw CallSignalingException(
                    "信令请求失败（HTTP $code）${errCode?.let { "：$it" } ?: ""}",
                    code = errCode ?: "HTTP_$code",
                )
            }
            return parse(JSONObject(text))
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
}
