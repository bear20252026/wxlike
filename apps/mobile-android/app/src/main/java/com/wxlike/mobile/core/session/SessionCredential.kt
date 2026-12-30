package com.wxlike.mobile.core.session

/**
 * 进程内会话凭证（内存副本，配合 [SessionTokenHolder]）。
 *
 * 只承载**恢复/展示登录态所必需**的字段：
 *  - [token]：服务端 bearer access token；
 *  - [refreshToken]：服务端不透明 refresh token（一次性轮换、重放吊销整链）；
 *  - [userId]：服务端 16 位 user_id（首屏身份展示与直聊 id）；
 *  - [serverUrl]：登录时的服务端根地址；
 *  - [displayName]：可选昵称（仅用于「我」页首屏占位，权威资料仍以 me() 为准）；
 *  - [savedAtMs]：本次内存副本写入时间戳（诊断用，不参与鉴权）；
 *  - [expiresAtMs]：access token 服务端过期时间（毫秒时间戳），0 表示未知。
 *
 * 持久化由 Rust `Secrets` seam 驱动：本类不负责序列化/加密落盘，是纯 Kotlin 值对象，
 * 不 import android.* / uniffi，可直接在 JVM 单测中构造。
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
    /** 最小完整性校验：access token/userId 非空白，serverUrl 非空白。 */
    fun isValid(): Boolean =
        token.isNotBlank() && userId.isNotBlank() && serverUrl.isNotBlank()
}
