package com.wxlike.mobile.core.session

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * 会话加密存储编排的纯 JVM 单测（不依赖 AndroidKeyStore/native）。
 *
 * 覆盖验收四条 + Keystore 不可用降级：
 *  1. token 加密落盘 → 反序列化恢复；
 *  2. 密文被篡改 → 拒绝恢复并清除坏密文；
 *  3. 退出清除密文；
 *  4. 密钥失效（解密抛错）→ 拒绝恢复并带原因；
 *  5. Keystore 不可用 → 显式降级未登录且上报原因；
 *  另含空存储、非法凭证不落盘。
 */
class EncryptedSessionStoreTest {

    private val credential = SessionCredential(
        token = "tok-abc-1234567890",
        userId = "wxid_10001",
        serverUrl = "https://wxlike.example",
        displayName = "测试用户",
        savedAtMs = 1_700_000_000_000L,
    )

    /**
     * 可逆假密码：前缀 + 逐字节 XOR + 4 字节校验和（模拟 AES-GCM 认证标签）。
     * 密文任意字节被改都会导致校验和不符并抛 [SessionDecryptException]，与真实
     * AndroidKeyStore GCM「篡改即认证失败」一致；[decryptThrows] 模拟主密钥失效。
     */
    private class FakeCipher : SessionCipher {
        var decryptThrows = false
        var encryptCalls = 0
        var decryptCalls = 0
        private val key = byteArrayOf(0x5A, 0x3C, 0x11, 0x7F)

        override fun encrypt(plain: ByteArray): ByteArray {
            encryptCalls++
            val xored = ByteArray(plain.size) { i ->
                (plain[i].toInt() xor key[i % key.size].toInt()).toByte()
            }
            val tag = checksum(plain)
            val out = ByteArray(MAGIC.size + xored.size + tag.size)
            MAGIC.copyInto(out, 0)
            xored.copyInto(out, MAGIC.size)
            tag.copyInto(out, MAGIC.size + xored.size)
            return out
        }

        override fun decrypt(cipher: ByteArray): ByteArray {
            decryptCalls++
            if (decryptThrows) throw SessionDecryptException("Keystore 主密钥失效（模拟）")
            val minLen = MAGIC.size + TAG_SIZE
            if (cipher.size < minLen || !cipher.copyOfRange(0, MAGIC.size).contentEquals(MAGIC)) {
                throw SessionDecryptException("GCM 认证失败：密文被篡改（模拟）")
            }
            val bodyLen = cipher.size - MAGIC.size - TAG_SIZE
            val body = cipher.copyOfRange(MAGIC.size, MAGIC.size + bodyLen)
            val tag = cipher.copyOfRange(MAGIC.size + bodyLen, cipher.size)
            val plain = ByteArray(body.size) { i ->
                (body[i].toInt() xor key[i % key.size].toInt()).toByte()
            }
            if (!tag.contentEquals(checksum(plain))) {
                throw SessionDecryptException("GCM 认证失败：密文被篡改（模拟）")
            }
            return plain
        }

        private fun checksum(data: ByteArray): ByteArray {
            var acc = 0L
            data.forEach { b -> acc = (acc * 31L + (b.toInt() and 0xFF)) and 0xFFFFFFFFL }
            return byteArrayOf(
                ((acc ushr 24) and 0xFF).toByte(),
                ((acc ushr 16) and 0xFF).toByte(),
                ((acc ushr 8) and 0xFF).toByte(),
                (acc and 0xFF).toByte(),
            )
        }
    }

    private class FakeBlobStore : SessionBlobStore {
        var blob: ByteArray? = null
        var clearCalls = 0
        var writeCalls = 0

        override fun readBlob(): ByteArray? = blob
        override fun writeBlob(blob: ByteArray) {
            writeCalls++
            this.blob = blob.copyOf()
        }
        override fun clear() {
            clearCalls++
            blob = null
        }
    }

    @Test
    fun saveThenLoad_encryptsToDiskAndRestoresExactCredential() {
        val cipher = FakeCipher()
        val blobs = FakeBlobStore()
        val store = EncryptedSessionStore(cipher, blobs)

        val save = store.save(credential)
        assertTrue(save is SessionSaveResult.Saved)
        assertEquals(1, cipher.encryptCalls)
        assertEquals(1, blobs.writeCalls)
        // 落盘形态必须是密文（含假密码前缀），绝不能等于明文 token 字节。
        val onDisk = blobs.blob!!
        assertFalse("密文不得包含明文 token", onDisk.toString(Charsets.UTF_8).contains("tok-abc"))
        assertArrayEquals(MAGIC, onDisk.copyOfRange(0, MAGIC.size))

        val restored = store.load()
        assertTrue(restored is SessionRestoreResult.Restored)
        val got = (restored as SessionRestoreResult.Restored).credential
        assertEquals(credential, got)
        assertEquals(1, cipher.decryptCalls)
    }

    @Test
    fun load_tamperedCiphertext_rejectsAndWipesBlob() {
        val cipher = FakeCipher()
        val blobs = FakeBlobStore()
        val store = EncryptedSessionStore(cipher, blobs)
        store.save(credential)
        // 篡改密文中间字节（保持长度与前缀）。
        val tampered = blobs.blob!!.copyOf()
        tampered[tampered.size / 2] = (tampered[tampered.size / 2].toInt() xor 0xFF).toByte()
        blobs.blob = tampered

        val result = store.load()
        assertTrue("篡改必须拒绝恢复", result is SessionRestoreResult.Rejected)
        val reason = (result as SessionRestoreResult.Rejected).reason
        assertTrue("拒绝原因必须可上报：$reason", reason.contains("解密失败") || reason.contains("篡改"))
        assertNull("坏密文必须被清除，避免反复撞同一坏数据", blobs.blob)
        assertEquals(1, blobs.clearCalls)
    }

    @Test
    fun load_keyInvalidated_rejectsWithReasonAndWipes() {
        val cipher = FakeCipher()
        val blobs = FakeBlobStore()
        val store = EncryptedSessionStore(cipher, blobs)
        store.save(credential)
        cipher.decryptThrows = true // 模拟 Keystore 密钥被清除/失效

        val result = store.load()
        assertTrue(result is SessionRestoreResult.Rejected)
        assertTrue((result as SessionRestoreResult.Rejected).reason.contains("密钥失效"))
        assertNull(blobs.blob)
    }

    @Test
    fun clear_removesCiphertextAndLoadReturnsEmpty() {
        val cipher = FakeCipher()
        val blobs = FakeBlobStore()
        val store = EncryptedSessionStore(cipher, blobs)
        store.save(credential)
        assertEquals(1, blobs.writeCalls)

        store.clear()
        assertEquals(1, blobs.clearCalls)
        assertNull(blobs.blob)

        val result = store.load()
        assertEquals(SessionRestoreResult.Empty, result)
    }

    @Test
    fun unavailableKeystore_loadRejectedAndSaveFailed_withReportableReason() {
        val store = UnavailableSessionStore("AndroidKeyStore 不可用：no keystore")

        val load = store.load()
        assertTrue(load is SessionRestoreResult.Rejected)
        assertTrue((load as SessionRestoreResult.Rejected).reason.contains("AndroidKeyStore"))

        val save = store.save(credential)
        assertTrue(save is SessionSaveResult.Failed)
        assertTrue((save as SessionSaveResult.Failed).reason.contains("AndroidKeyStore"))

        // clear 为幂等 no-op，不抛异常。
        store.clear()
    }

    @Test
    fun save_blankToken_failsWithoutWriting() {
        val cipher = FakeCipher()
        val blobs = FakeBlobStore()
        val store = EncryptedSessionStore(cipher, blobs)
        val bad = credential.copy(token = "  ")

        val result = store.save(bad)
        assertTrue(result is SessionSaveResult.Failed)
        assertEquals(0, blobs.writeCalls)
        assertEquals(0, cipher.encryptCalls)
    }

    @Test
    fun load_emptyBlob_returnsEmptyWithoutDecrypt() {
        val cipher = FakeCipher()
        val blobs = FakeBlobStore()
        val store = EncryptedSessionStore(cipher, blobs)

        assertEquals(SessionRestoreResult.Empty, store.load())
        assertEquals(0, cipher.decryptCalls)
    }

    @Test
    fun load_blobStoreThrows_rejectsAndWipes() {
        val cipher = FakeCipher()
        val blobs = object : SessionBlobStore {
            var cleared = false
            override fun readBlob(): ByteArray? =
                throw SessionDecryptException("会话密文 Base64 编码损坏（模拟）")
            override fun writeBlob(blob: ByteArray) = Unit
            override fun clear() {
                cleared = true
            }
        }
        val store = EncryptedSessionStore(cipher, blobs)

        val result = store.load()
        assertTrue("存储层损坏必须显式拒绝", result is SessionRestoreResult.Rejected)
        assertTrue(
            "拒绝原因必须可上报：${(result as SessionRestoreResult.Rejected).reason}",
            result.reason.contains("读取失败"),
        )
        assertTrue("坏密文必须被清除", blobs.cleared)
    }

    private companion object {
        val MAGIC = byteArrayOf(0x45, 0x4E, 0x43, 0x31) // "ENC1"
        const val TAG_SIZE = 4
    }
}
