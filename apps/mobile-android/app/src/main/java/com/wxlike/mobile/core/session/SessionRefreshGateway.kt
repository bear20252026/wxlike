package com.wxlike.mobile.core.session

/**
 * user 侧 `POST /api/auth/refresh` 的传输端口（纯 JVM，不依赖 Android/native）。
 *
 * 生产实现 [HttpSessionRefreshGateway] 走 HttpURLConnection；JVM 单测用内存假实现
 * 断言单飞、轮换落盘与失败降级，不依赖真机或网络。
 *
 * 安全约束：实现**不得把 refresh_token 写进日志/异常文案**；token 只在请求体里出现。
 */
interface SessionRefreshGateway {
    /**
     * 用本地 refresh_token 换取新的 access + refresh（服务端一次性轮换、重放吊销整链）。
     * 任何传输/业务失败都收敛为 [SessionRefreshResponse.Failure]，绝不抛异常穿透编排。
     */
    suspend fun refresh(refreshToken: String): SessionRefreshResponse
}

/** 刷新响应：成功携带轮换后的令牌对；失败携带可展示原因与是否为服务端明确拒绝。 */
sealed interface SessionRefreshResponse {
    data class Success(
        val accessToken: String,
        val refreshToken: String,
        /** 服务端回执的 access 过期时间（毫秒时间戳，仅诊断用，编排不依赖它）。 */
        val expiresAtMs: Long = 0L,
        val userId: String = "",
    ) : SessionRefreshResponse

    /**
     * @param invalid true=服务端明确拒绝该 refresh（过期/已消费/重放/非 user audience，
     *   HTTP 401 `REFRESH_INVALID`），必须降级为未登录并清密文；false=网络/5xx 等瞬时失败，
     *   编排同样按失败收敛（本次不假装续期成功），但原因文案区分可重试与需重新登录。
     * @param rotated true=**请求已到达服务端并返回了 2xx**，只是响应体没读全/没解析出来。
     *   此时旧 refresh 已按一次性语义被消费，本地绝不能继续把它当有效凭据：
     *   编排必须在服务端宽限窗口内立即重试一次（服务端会补发后继），
     *   而不是把这次失败当成"什么都没发生"。
     */
    data class Failure(
        val reason: String,
        val invalid: Boolean,
        val rotated: Boolean = false,
    ) : SessionRefreshResponse
}
