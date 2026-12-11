package com.wxlike.mobile.core

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import java.security.KeyStore
import java.security.SecureRandom
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Q-23 生产实现：用 **AndroidKeyStore** 保护 32 字节 cache-key 的静态存储。
 *
 * 为什么是"包裹"而不是直接从 Keystore 导出密钥：AndroidKeyStore 里的 AES 主密钥
 * 材料不可导出（`setIsStrongBoxBacked`/硬件支持由设备决定），而 FFI `open_with_secrets`
 * 需要的是 32 字节原始 cache-key 的 hex。因此采用与 androidx.security.crypto 相同的
 * 标准模型：
 *  1. 应用层用 [SecureRandom] 生成 32 字节 cache-key；
 *  2. 用 AndroidKeyStore 内不可导出的 AES-256/GCM 主密钥（别名 [MASTER_KEY_ALIAS]）
 *     对 cache-key 做 AES-GCM 加密；
 *  3. 密文（iv || ciphertext）Base64 后存入私有 SharedPreferences；
 *  4. 每次启动读取密文并用 Keystore 主密钥解密，得到同一把 cache-key，hex 注入 FFI。
 *
 * 这样 cache-key 落盘形态始终是密文，Android 生产路径不再产生明文 `secrets.tsv`
 * （FFI 走内存 `MemSecrets`）。
 *
 * **真机验证状态：NOT_IMPLEMENTED**。本环境为 Linux 云主机，无 Android 模拟器/真机，
 * AndroidKeyStore 的密钥生成、AES-GCM 加解密与 SharedPreferences 持久化无法在本地 JVM
 * 单测执行（android.jar 桩在 JVM 单测中会抛 "not mocked"）。可在 JVM 验证的注入编排
 * （生成/读取替身、hex 编码、secrets_json、调用参数）见 [SecretsInjection] 与
 * `SecretsInjectionTest`；本类需在真机或 `androidTest` 仪器测试复验，建议覆盖：
 * 首次生成并落盘、二次读取字节一致、篡改密文被拒、Keystore 主密钥失效后的失败行为。
 */
class AndroidKeyStoreCacheKeyProvider(context: Context) : KeyStoreProvider {

    private val prefs =
        context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    override fun getOrCreateCacheKey(): ByteArray {
        val existingBlob = prefs.getString(KEY_CACHE_KEY_BLOB, null)
        if (existingBlob != null) {
            return decrypt(existingBlob)
        }
        val raw = ByteArray(SecretsInjection.CACHE_KEY_BYTES)
        SecureRandom().nextBytes(raw)
        val blob = encrypt(raw)
        prefs.edit().putString(KEY_CACHE_KEY_BLOB, blob).apply()
        return raw
    }

    /** 取或建 AndroidKeyStore 内的 AES-256/GCM 主密钥（不可导出）。 */
    private fun masterKey(): SecretKey {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).apply { load(null) }
        (keyStore.getKey(MASTER_KEY_ALIAS, null) as? SecretKey)?.let { return it }
        val generator = KeyGenerator.getInstance(
            KeyProperties.KEY_ALGORITHM_AES,
            ANDROID_KEYSTORE,
        )
        generator.init(
            KeyGenParameterSpec.Builder(
                MASTER_KEY_ALIAS,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(MASTER_KEY_BITS)
                .build(),
        )
        return generator.generateKey()
    }

    private fun encrypt(plain: ByteArray): String {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, masterKey())
        val iv = cipher.iv
        val ciphertext = cipher.doFinal(plain)
        val combined = ByteArray(iv.size + ciphertext.size)
        System.arraycopy(iv, 0, combined, 0, iv.size)
        System.arraycopy(ciphertext, 0, combined, iv.size, ciphertext.size)
        return Base64.encodeToString(combined, Base64.NO_WRAP)
    }

    private fun decrypt(blobBase64: String): ByteArray {
        val combined = Base64.decode(blobBase64, Base64.NO_WRAP)
        require(combined.size > IV_BYTES) { "cache-key 密文长度非法" }
        val iv = combined.copyOfRange(0, IV_BYTES)
        val ciphertext = combined.copyOfRange(IV_BYTES, combined.size)
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, masterKey(), GCMParameterSpec(GCM_TAG_BITS, iv))
        val plain = cipher.doFinal(ciphertext)
        require(plain.size == SecretsInjection.CACHE_KEY_BYTES) {
            "cache-key 解密后长度非法：${plain.size} 字节"
        }
        return plain
    }

    private companion object {
        const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val MASTER_KEY_ALIAS = "wxlike-cache-key-master-v1"
        const val PREFS_NAME = "wxlike_core_secrets"
        const val KEY_CACHE_KEY_BLOB = "cache_key_enc_v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val MASTER_KEY_BITS = 256
        const val GCM_TAG_BITS = 128
        const val IV_BYTES = 12
    }
}
