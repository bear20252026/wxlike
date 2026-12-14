package com.wxlike.mobile.core.session

/**
 * 会话凭证存储端口（壳侧唯一持久化抽象）。
 *
 * 生产实现 [EncryptedSessionStore] 走 AndroidKeyStore AES-GCM 加密 + 私有 SharedPreferences
 * 密文落盘；Keystore 不可用时由 [UnavailableSessionStore] 显式降级。JVM 单测用内存假实现。
 */
interface SessionStore {
    /** 冷启动恢复：成功 / 无凭证 / 被拒绝（篡改、密钥失效、损坏）三态，绝不抛异常。 */
    fun load(): SessionRestoreResult

    /** 登录成功后加密落盘；失败返回 [SessionSaveResult.Failed]，不假装已持久化。 */
    fun save(credential: SessionCredential): SessionSaveResult

    /** 退出登录：彻底删除密文（调用方还须清内存副本与核心 token）。 */
    fun clear()
}

/** 冷启动恢复结果。[Rejected] 必须被 UI/容器显式呈现为「会话失效，需重新登录」。 */
sealed interface SessionRestoreResult {
    data class Restored(val credential: SessionCredential) : SessionRestoreResult
    data object Empty : SessionRestoreResult

    /** 密文被篡改 / 密钥失效 / 反序列化失败 / 字段不完整：拒绝恢复并降级未登录。 */
    data class Rejected(val reason: String) : SessionRestoreResult
}

/** 登录后持久化结果。 */
sealed interface SessionSaveResult {
    data object Saved : SessionSaveResult
    data class Failed(val reason: String) : SessionSaveResult
}

/**
 * 加密会话存储编排（纯逻辑，不依赖 Android API）：
 * 序列化 → [SessionCipher] 加密 → [SessionBlobStore] 落盘；读取反向。
 *
 * 安全规则：
 *  - 任何解密/解码/校验失败都**清除损坏密文**并返回 [SessionRestoreResult.Rejected]，
 *    不静默吞错、不返回半条凭证、不崩溃；
 *  - [save] 捕获加密/写盘异常并返回 [SessionSaveResult.Failed]，调用方据此提示
 *    「本次登录在重启后可能需要重新登录」，绝不假成功。
 */
class EncryptedSessionStore(
    private val cipher: SessionCipher,
    private val blobStore: SessionBlobStore,
    private val codec: SessionCredentialCodec = SessionCredentialCodec,
) : SessionStore {

    override fun load(): SessionRestoreResult {
        val blob = try {
            blobStore.readBlob()
        } catch (e: SessionDecryptException) {
            // 存储层损坏（如密文 Base64 被外部改写）：显式拒绝并清坏密文，不静默当作「无会话」。
            blobStore.clear()
            return SessionRestoreResult.Rejected("会话密文读取失败，已拒绝恢复：${e.message ?: "存储损坏"}")
        }
        if (blob == null || blob.isEmpty()) return SessionRestoreResult.Empty

        val plain = try {
            cipher.decrypt(blob)
        } catch (e: SessionDecryptException) {
            // 篡改 / 密钥失效：密文已不可信，删除后显式拒绝，避免每次启动重复撞同一坏密文。
            blobStore.clear()
            return SessionRestoreResult.Rejected("会话密文解密失败，已拒绝恢复：${e.message ?: "密钥失效或密文被篡改"}")
        }

        val credential = codec.decode(plain)
        if (credential == null) {
            blobStore.clear()
            return SessionRestoreResult.Rejected("会话凭证反序列化失败，已拒绝恢复（密文结构损坏）")
        }
        if (!credential.isValid()) {
            blobStore.clear()
            return SessionRestoreResult.Rejected("会话凭证字段不完整，已拒绝恢复")
        }
        return SessionRestoreResult.Restored(credential)
    }

    override fun save(credential: SessionCredential): SessionSaveResult {
        if (!credential.isValid()) {
            return SessionSaveResult.Failed("会话凭证字段不完整，拒绝落盘")
        }
        return try {
            val encoded = codec.encode(credential)
            val encrypted = cipher.encrypt(encoded)
            blobStore.writeBlob(encrypted)
            SessionSaveResult.Saved
        } catch (e: Exception) {
            // Keystore 不可用 / 加密失败 / 写盘失败：明确失败，不写明文、不假装持久化。
            SessionSaveResult.Failed("会话加密落盘失败：${e.message ?: e.javaClass.simpleName}")
        }
    }

    override fun clear() {
        blobStore.clear()
    }
}

/**
 * Keystore / 加密存储不可用时的显式降级实现：
 * [load] 恒为 [SessionRestoreResult.Rejected] 并携带可上报原因，[save] 恒失败，
 * [clear] 为空操作。调用方据此把用户停在未登录态并上报原因，绝不静默当作「已恢复」。
 */
class UnavailableSessionStore(
    private val reason: String,
) : SessionStore {

    override fun load(): SessionRestoreResult = SessionRestoreResult.Rejected(reason)

    override fun save(credential: SessionCredential): SessionSaveResult =
        SessionSaveResult.Failed(reason)

    override fun clear() = Unit
}
