package com.wxlike.mobile.core.session

/**
 * 登录会话凭证（壳侧加密落盘的最小身份字段集）。
 *
 * 只承载**恢复登录态所必需**的字段：
 *  - [token]：服务端 bearer access token，经 AndroidKeyStore AES-GCM 加密后落盘，绝不写明文；
 *  - [refreshToken]：服务端不透明 refresh token（一次性轮换、重放吊销整链），同样加密落盘；
 *    access 过期（401/EXPIRED）时由 AppContainer 经 FFI `refresh_session()` 调权威端点
 *    `/api/sessions/refresh` 静默续期，轮换后的新 refresh 必须覆盖旧值；旧版本（codec v1）
 *    落盘的凭证没有该字段，
 *    反序列化时按空串兼容，首次 401 无法静默续期时如实降级重新登录；
 *  - [userId]：服务端 16 位 user_id（登录回执 user_id），用于首屏身份展示与直聊 id；
 *  - [serverUrl]：登录时的服务端根地址，恢复时校验与当前配置一致，避免把 A 服务器的
 *    token 注入 B 服务器；
 *  - [displayName]：可选昵称（仅用于「我」页首屏占位，权威资料仍以 me() 为准）；
 *  - [savedAtMs]：落盘时间戳（诊断/过期判定，不参与鉴权）；
 *  - [expiresAtMs]：access token 的服务端过期时间（毫秒时间戳）。冷启动据此决定是否先
 *    静默刷新再注入；0 表示未知（老密文 v1/v2 或服务端未回传，如密码登录），此时不做
 *    冷启动预刷新，改由运行期 401 触发续期（见 SessionRequestRetry）。
 *
 * 本类是纯 Kotlin 值对象，不 import android.* / uniffi，可直接在 JVM 单测中构造。
 */
data class SessionCredential(
    val token: String,
    val userId: String,
    val serverUrl: String,
    val displayName: String = "",
    val savedAtMs: Long = 0L,
    val refreshToken: String = "",
    val expiresAtMs: Long = 0L,
) {
    /** 恢复前的最小完整性校验：access token/userId 非空白，serverUrl 非空白。 */
    fun isValid(): Boolean =
        token.isNotBlank() && userId.isNotBlank() && serverUrl.isNotBlank()

    /** 是否持有可用于静默续期的 refresh token（v1 旧凭证可能为空）。 */
    fun hasRefreshToken(): Boolean = refreshToken.isNotBlank()

    /**
     * access 是否已过期（含 [skewMs] 提前量，避免临界时钟差导致注入即 401）。
     * [expiresAtMs] <= 0 表示过期时间未知：**不**判定为过期（保守直接注入，运行期 401 兜底），
     * 绝不能因为缺字段就误判过期而把用户踢去重登。
     */
    fun isExpired(nowMs: Long, skewMs: Long = DEFAULT_EXPIRY_SKEW_MS): Boolean =
        expiresAtMs > 0L && nowMs + skewMs >= expiresAtMs

    /**
     * 刷新成功后构造新凭证：access/refresh 整体替换为服务端轮换值，其余身份字段保留，
     * 落盘时间戳更新为本次轮换时间。旧 refresh 不得残留（调用方整体覆盖写密文）。
     * [newExpiresAtMs] 为服务端轮换回执的新过期时间；<=0 时保留旧值（服务端未回传）。
     */
    fun withRefreshedTokens(
        newAccessToken: String,
        newRefreshToken: String,
        nowMs: Long,
        newExpiresAtMs: Long = 0L,
    ): SessionCredential = copy(
        token = newAccessToken,
        refreshToken = newRefreshToken,
        savedAtMs = nowMs,
        expiresAtMs = if (newExpiresAtMs > 0L) newExpiresAtMs else expiresAtMs,
    )

    /** 日志/诊断用脱敏副本：只保留 token/refresh 首尾各 2 字符，绝不打印完整令牌。 */
    fun redactedForLog(): String =
        "SessionCredential(userId=$userId, server=$serverUrl, " +
            "token=${maskToken(token)}, refresh=${maskToken(refreshToken)})"

    private fun maskToken(value: String): String {
        if (value.isBlank()) return "<none>"
        if (value.length <= 4) return "****"
        return value.take(2) + "****" + value.takeLast(2)
    }

    companion object {
        /**
         * 登录成功落盘凭证的统一映射工厂：access/refresh/身份字段在此收口，
         * AppContainer 生产路径与纯 JVM 单测共用同一套字段映射，避免测试自证与生产不一致。
         * [refreshToken] 为登录回执里的刷新令牌（QR 回执字段或短信/密码经访问器取得）；
         * 为空时凭证仍可恢复 access，但首次 401 无法静默续期，由协调器如实降级重登。
         */
        fun fromLogin(
            accessToken: String,
            refreshToken: String,
            userId: String,
            serverUrl: String,
            displayName: String = "",
            savedAtMs: Long,
            expiresAtMs: Long = 0L,
        ): SessionCredential = SessionCredential(
            token = accessToken,
            userId = userId,
            serverUrl = serverUrl,
            displayName = displayName,
            savedAtMs = savedAtMs,
            refreshToken = refreshToken,
            expiresAtMs = expiresAtMs,
        )

        /** 冷启动判定过期时的提前量：避免在过期临界点注入后立刻 401。 */
        const val DEFAULT_EXPIRY_SKEW_MS: Long = 60_000L
    }
}
