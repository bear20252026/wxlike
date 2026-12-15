package com.wxlike.mobile.core.session

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.IOException
import java.net.HttpURLConnection
import java.net.URL

/**
 * `POST /api/auth/refresh` 的真实 HTTP 实现（纯 JVM HttpURLConnection，不引第三方库）。
 *
 * 契约（server/src/identity_mount.rs `auth_refresh`）：
 *  - 请求体 `{"refresh_token":"..."}`（公开端点，**不带** Authorization 头）；
 *  - 200：`{access_token, refresh_token, expires_at, audience, user_id, sid}`，
 *    旧 refresh 被一次性消费、新 refresh 轮换签发；
 *  - 401 `{"error":"REFRESH_INVALID"}`：过期/已消费/重放/非 user audience，必须重新登录；
 *  - 5xx `REFRESH_FAILED` 或网络异常：瞬时失败，编排按失败收敛但不伪造成功。
 *
 * 安全：refresh_token 只写入请求体，**绝不**进入日志、异常 message 或返回文案。
 */
class HttpSessionRefreshGateway(
    private val baseUrl: String,
) : SessionRefreshGateway {

    override suspend fun refresh(refreshToken: String): SessionRefreshResponse =
        withContext(Dispatchers.IO) {
            if (refreshToken.isBlank()) {
                return@withContext SessionRefreshResponse.Failure(
                    reason = "本地缺少 refresh_token，无法静默续期",
                    invalid = true,
                )
            }
            val conn = try {
                (URL(baseUrl.trimEnd('/') + PATH).openConnection() as HttpURLConnection).apply {
                    requestMethod = "POST"
                    connectTimeout = CONNECT_TIMEOUT_MS
                    readTimeout = READ_TIMEOUT_MS
                    setRequestProperty("Content-Type", "application/json; charset=utf-8")
                    setRequestProperty("Accept", "application/json")
                    doOutput = true
                    outputStream.use { out ->
                        out.write(JSONObject().put("refresh_token", refreshToken).toString().toByteArray(Charsets.UTF_8))
                    }
                }
            } catch (e: IOException) {
                return@withContext SessionRefreshResponse.Failure(
                    reason = "刷新登录态时网络异常：${e.javaClass.simpleName}",
                    invalid = false,
                )
            }

            // responseCode 本身能拿到 = 请求已经到达服务端；此后读体失败**不代表服务端
            // 没开销**。下面的 IOException 分支必须把 rotated 标成 true，否则调用方会
            // 拿一枚已被消费的 refresh 继续重试，最终撞上服务端重放吊销。
            var code = 0
            try {
                code = conn.responseCode
                val stream = if (code in 200..299) conn.inputStream else conn.errorStream
                val text = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
                when {
                    code in 200..299 -> parseSuccess(text)
                    code == HTTP_UNAUTHORIZED -> SessionRefreshResponse.Failure(
                        reason = "登录态已失效（refresh 被拒绝：${parseErrorCode(text) ?: "REFRESH_INVALID"}），请重新登录",
                        invalid = true,
                    )
                    else -> SessionRefreshResponse.Failure(
                        reason = "刷新登录态失败（HTTP $code）${parseErrorCode(text)?.let { "：$it" } ?: ""}",
                        invalid = false,
                    )
                }
            } catch (e: IOException) {
                SessionRefreshResponse.Failure(
                    reason = "读取刷新响应时网络异常：${e.javaClass.simpleName}",
                    invalid = false,
                    // 2xx 已回但体没读全：服务端很可能已经轮换，旧票已被消费。
                    rotated = code in 200..299,
                )
            } finally {
                conn.disconnect()
            }
        }

    private fun parseSuccess(text: String): SessionRefreshResponse {
        val obj = try {
            JSONObject(text)
        } catch (e: Exception) {
            // 2xx 但体解析不出来：旧票已被服务端消费，必须让编排在宽限窗口内重试。
            return SessionRefreshResponse.Failure(
                "刷新响应不是合法 JSON，拒绝假装续期成功",
                invalid = false,
                rotated = true,
            )
        }
        val access = obj.optString("access_token")
        val refresh = obj.optString("refresh_token")
        if (access.isBlank() || refresh.isBlank()) {
            return SessionRefreshResponse.Failure(
                "刷新成功但回执缺少 access/refresh token，拒绝假装续期成功",
                invalid = false,
                rotated = true,
            )
        }
        return SessionRefreshResponse.Success(
            accessToken = access,
            refreshToken = refresh,
            expiresAtMs = obj.optLong("expires_at", 0L),
            userId = obj.optString("user_id"),
        )
    }

    /** 服务端错误体为 `{"error":"CODE"}`（mount_common.err_response）；兼容对象形态。 */
    private fun parseErrorCode(text: String): String? {
        if (text.isBlank()) return null
        return try {
            val obj = JSONObject(text)
            obj.optString("error").takeIf { it.isNotBlank() }
                ?: obj.optJSONObject("error")?.optString("code")?.takeIf { it.isNotBlank() }
        } catch (e: Exception) {
            null
        }
    }

    private companion object {
        const val PATH = "/api/auth/refresh"
        const val CONNECT_TIMEOUT_MS = 10_000
        const val READ_TIMEOUT_MS = 10_000
        const val HTTP_UNAUTHORIZED = 401
    }
}
