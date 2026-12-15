package com.wxlike.mobile.core.session

/**
 * 登录会话凭证（壳侧加密落盘的最小身份字段集）。
 *
 * 只承载**恢复登录态所必需**的字段：
 *  - [token]：服务端 bearer token，经 AndroidKeyStore AES-GCM 加密后落盘，绝不写明文；
 *  - [userId]：服务端 16 位 user_id（登录回执 user_id），用于首屏身份展示与直聊 id；
 *  - [serverUrl]：登录时的服务端根地址，恢复时校验与当前配置一致，避免把 A 服务器的
 *    token 注入 B 服务器；
 *  - [displayName]：可选昵称（仅用于「我」页首屏占位，权威资料仍以 me() 为准）；
 *  - [savedAtMs]：落盘时间戳（诊断/过期判定，不参与鉴权）。
 *
 * 本类是纯 Kotlin 值对象，不 import android.* / uniffi，可直接在 JVM 单测中构造。
 */
data class SessionCredential(
    val token: String,
    val userId: String,
    val serverUrl: String,
    val displayName: String = "",
    val savedAtMs: Long = 0L,
) {
    /** 恢复前的最小完整性校验：token/userId 非空白，serverUrl 非空白。 */
    fun isValid(): Boolean =
        token.isNotBlank() && userId.isNotBlank() && serverUrl.isNotBlank()

    /** 日志/诊断用脱敏副本：只保留 token 首尾各 2 字符，绝不打印完整令牌。 */
    fun redactedForLog(): String =
        "SessionCredential(userId=$userId, server=$serverUrl, token=${maskToken(token)})"

    private fun maskToken(value: String): String {
        if (value.length <= 4) return "****"
        return value.take(2) + "****" + value.takeLast(2)
    }
}
