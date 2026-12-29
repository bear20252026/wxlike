package com.wxlike.mobile.core.session

import android.content.Context
import android.util.Base64
import uniffi.wxlike_ffi.SecretStore

/**
 * Android Keystore → Rust `Secrets` 端口的桥接实现（B3）。
 *
 * 会话凭证的读写时机/格式/轮换由 Rust `WxlikeClient` 状态机决定；本类只做平台加密：
 *  - 写入：AES-256-GCM（[AndroidKeyStoreSessionCipher]，主密钥不可导出）→ Base64 → 私有
 *    SharedPreferences，`commit()` 落盘成功才返回 `true`；
 *  - 读取：Base64 → GCM 解密；损坏/密钥失效时清除坏条目并返回 `null`（由 Rust 按未登录
 *    降级，不把异常抛过 FFI）；
 *  - 删除：同步 `commit()` 删除条目，幂等。
 *
 * 与旧 [EncryptedSessionStore] 使用不同的 SharedPreferences 文件与 key 前缀，升级期间互不覆盖；
 * Rust 端固定只写 `session.credentials.v1` 一条（载荷是 JSON，密文形态落盘，绝不写明文 token）。
 */
class AndroidKeystoreSecretStore(
    context: Context,
    private val cipher: SessionCipher = AndroidKeyStoreSessionCipher(),
) : SecretStore {

    private val prefs = context.applicationContext
        .getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    override fun get(key: String): ByteArray? {
        val encoded = prefs.getString(prefKey(key), null) ?: return null
        val blob = try {
            Base64.decode(encoded, Base64.NO_WRAP)
        } catch (e: IllegalArgumentException) {
            prefs.edit().remove(prefKey(key)).commit()
            return null
        }
        return try {
            cipher.decrypt(blob)
        } catch (e: SessionDecryptException) {
            prefs.edit().remove(prefKey(key)).commit()
            null
        }
    }

    override fun put(key: String, value: ByteArray): Boolean = try {
        val blob = cipher.encrypt(value)
        val encoded = Base64.encodeToString(blob, Base64.NO_WRAP)
        prefs.edit().putString(prefKey(key), encoded).commit()
    } catch (e: Exception) {
        false
    }

    override fun delete(key: String): Boolean =
        prefs.edit().remove(prefKey(key)).commit()

    private fun prefKey(key: String): String = "secret.$key"

    private companion object {
        const val PREFS_NAME = "wxlike_secrets_os_v1"
    }
}
