package com.wxlike.mobile.core.session

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * 会话凭证的 AndroidKeyStore 生产加密实现（AES-256-GCM，主密钥材料不可导出）。
 *
 * 安全模型：
 *  1. AndroidKeyStore 内生成不可导出的 AES-256/GCM 主密钥（别名 [MASTER_KEY_ALIAS]）；
 *  2. 每次加密用随机 12 字节 IV，输出 `iv || ciphertext+tag`；
 *  3. 密文由 [AndroidKeystoreSecretStore] 以 Base64 存入私有 SharedPreferences，
 *     落盘形态始终是密文，**绝不写明文 token**；
 *  4. 解密时 GCM 认证失败（篡改）、主密钥失效（卸载/清数据/密钥被删）统一抛
 *     [SessionDecryptException]，由回调层删除坏条目并降级未登录。
 *
 * 真机/仪器测试状态：NOT_IMPLEMENTED（本云主机无 Android 运行时）。加解密编排与
 * 篡改/失效分支由 JVM 单测用内存假 [SessionCipher] 覆盖；本类需真机 androidTest 复验。
 */
class AndroidKeyStoreSessionCipher : SessionCipher {

    override fun encrypt(plain: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, masterKey())
        val iv = cipher.iv
        val ciphertext = cipher.doFinal(plain)
        return ByteArray(iv.size + ciphertext.size).also { combined ->
            System.arraycopy(iv, 0, combined, 0, iv.size)
            System.arraycopy(ciphertext, 0, combined, iv.size, ciphertext.size)
        }
    }

    override fun decrypt(cipher: ByteArray): ByteArray {
        if (cipher.size <= IV_BYTES) {
            throw SessionDecryptException("会话密文长度非法：${cipher.size} 字节")
        }
        val iv = cipher.copyOfRange(0, IV_BYTES)
        val ciphertext = cipher.copyOfRange(IV_BYTES, cipher.size)
        return try {
            val dec = Cipher.getInstance(TRANSFORMATION)
            dec.init(Cipher.DECRYPT_MODE, masterKey(), GCMParameterSpec(GCM_TAG_BITS, iv))
            dec.doFinal(ciphertext)
        } catch (e: Exception) {
            // AEADBadTagException（篡改）、KeyPermanentlyInvalidatedException（密钥失效）、
            // 其他 GeneralSecurityException 都收敛为显式解密失败，不吞错、不返回明文。
            throw SessionDecryptException("会话凭证解密失败（密文被篡改或 Keystore 密钥失效）", e)
        }
    }

    private fun masterKey(): SecretKey {
        val keyStore = KeyStore.getInstance(ANDROID_KEYSTORE).also { it.load(null) }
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

    private companion object {
        const val ANDROID_KEYSTORE = "AndroidKeyStore"
        const val MASTER_KEY_ALIAS = "wxlike-session-master-v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val MASTER_KEY_BITS = 256
        const val GCM_TAG_BITS = 128
        const val IV_BYTES = 12
    }
}
