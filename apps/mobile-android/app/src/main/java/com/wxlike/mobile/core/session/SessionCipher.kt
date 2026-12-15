package com.wxlike.mobile.core.session

/**
 * 会话凭证加解密端口（可替换实现，便于 JVM 单测用内存假实现）。
 *
 * 生产实现 [AndroidKeyStoreSessionCipher] 用 AndroidKeyStore 内不可导出的 AES-256/GCM
 * 主密钥加密；测试用内存假实现模拟「加密→解密」「篡改」「密钥失效」。
 *
 * 契约：
 *  - [encrypt] 返回 `iv || ciphertext+tag` 的原始字节（IV 每次随机，由实现前置）；
 *  - [decrypt] 对篡改密文 / 错误密钥 / 密钥失效必须抛 [SessionDecryptException]，
 *    **不得返回 null 或半截明文**；
 *  - 实现不得把明文写入日志或磁盘。
 */
interface SessionCipher {
    fun encrypt(plain: ByteArray): ByteArray

    fun decrypt(cipher: ByteArray): ByteArray
}

/**
 * 解密失败的显式异常：密文被篡改、GCM 认证失败、Keystore 主密钥失效/被清除等。
 * 上层 [EncryptedSessionStore] 捕获它并转成 [SessionRestoreResult.Rejected]，
 * 绝不静默吞错、绝不崩溃。
 */
class SessionDecryptException(
    message: String,
    cause: Throwable? = null,
) : Exception(message, cause)
