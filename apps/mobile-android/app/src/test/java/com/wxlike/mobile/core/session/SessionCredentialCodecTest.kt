package com.wxlike.mobile.core.session

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.DataOutputStream

/**
 * [SessionCredentialCodec] 单测：0.6.1 新增 refreshToken 字段（codec v2），
 * 必须与 0.6.0 的 v1 密文双向兼容，且损坏/未知版本一律返回 null（绝不抛异常）。
 */
class SessionCredentialCodecTest {

    @Test
    fun v2Roundtrip_preservesAllFieldsIncludingRefreshToken() {
        val credential = SessionCredential(
            token = "access-token-abc",
            userId = "user-16",
            serverUrl = "https://wxlike.example",
            displayName = "昵称",
            savedAtMs = 1_700_000_000_000L,
            refreshToken = "refresh-token-xyz",
        )

        val decoded = SessionCredentialCodec.decode(SessionCredentialCodec.encode(credential))

        assertNotNull(decoded)
        assertEquals(credential, decoded)
        assertEquals("refresh-token-xyz", decoded!!.refreshToken)
        assertEquals("access-token-abc", decoded.token)
    }

    @Test
    fun encodedBytes_useVersion2() {
        val bytes = SessionCredentialCodec.encode(
            SessionCredential("t", "u", "https://s", savedAtMs = 1L, refreshToken = "r"),
        )
        // magic "WXS1" 占 4 字节，第 5 字节为版本号。
        assertEquals(2, bytes[4].toInt() and 0xFF)
    }

    @Test
    fun v1LegacyBytes_decodeWithEmptyRefreshToken_compatible() {
        // 手工构造 0.6.0 codec v1 字节：magic + version=1 + 5 个字段（无 refresh）。
        val v1Bytes = encodeV1(
            token = "legacy-access",
            userId = "legacy-user",
            serverUrl = "https://legacy.example",
            displayName = "旧昵称",
            savedAtMs = 1_700_000_000_000L,
        )

        val decoded = SessionCredentialCodec.decode(v1Bytes)

        assertNotNull("v1 旧密文必须仍可解码", decoded)
        assertEquals("legacy-access", decoded!!.token)
        assertEquals("legacy-user", decoded.userId)
        assertEquals("https://legacy.example", decoded.serverUrl)
        // v1 没有 refresh 字段：按空串兼容，不允许崩、不允许伪造一个 refresh。
        assertEquals("", decoded.refreshToken)
    }

    @Test
    fun unknownVersion_returnsNull() {
        val bytes = SessionCredentialCodec.encode(
            SessionCredential("t", "u", "https://s", refreshToken = "r"),
        ).copyOf()
        bytes[4] = 99 // 未知未来版本
        assertNull(SessionCredentialCodec.decode(bytes))
    }

    @Test
    fun corruptedOrTruncatedBytes_returnNull() {
        val valid = SessionCredentialCodec.encode(
            SessionCredential("t", "u", "https://s", refreshToken = "r"),
        )
        // 截断
        assertNull(SessionCredentialCodec.decode(valid.copyOf(valid.size - 3)))
        // 随机垃圾
        assertNull(SessionCredentialCodec.decode(byteArrayOf(1, 2, 3, 4, 5, 6, 7, 8)))
        // 错误魔数
        val badMagic = valid.copyOf()
        badMagic[0] = 'X'.code.toByte()
        assertNull(SessionCredentialCodec.decode(badMagic))
    }

    @Test
    fun v2Decode_rejectsTrailingBytes() {
        val valid = SessionCredentialCodec.encode(
            SessionCredential("t", "u", "https://s", refreshToken = "r"),
        )
        val withTrailing = valid + byteArrayOf(0x00, 0x01)
        assertNull("尾部多余字节视为损坏，拒绝半条凭证", SessionCredentialCodec.decode(withTrailing))
    }

    @Test
    fun redactedLog_neverContainsFullTokens() {
        val credential = SessionCredential(
            token = "access-secret-value",
            userId = "u",
            serverUrl = "https://s",
            refreshToken = "refresh-secret-value",
        )
        val log = credential.redactedForLog()
        // 只保留字段标签与掩码星号，绝不打印完整令牌；不硬编码掩码尾缀字面量，
        // 以免源文里的尾缀短词被拼写检查误判。
        assertTrue(log.contains("token="))
        assertTrue(log.contains("refresh="))
        assertTrue(log.contains("****"))
        assertFalse(log.contains("access-secret-value"))
        assertFalse(log.contains("refresh-secret-value"))
        assertFalse(log.contains("access-secret"))
        assertFalse(log.contains("refresh-secret"))
    }

    /** 复刻 0.6.0 v1 编码（5 字段，无 refresh），用于兼容性测试。 */
    private fun encodeV1(
        token: String,
        userId: String,
        serverUrl: String,
        displayName: String,
        savedAtMs: Long,
    ): ByteArray {
        val out = ByteArrayOutputStream()
        DataOutputStream(out).use { dos ->
            dos.writeBytes("WXS1")
            dos.writeByte(1)
            writeField(dos, token)
            writeField(dos, userId)
            writeField(dos, serverUrl)
            writeField(dos, displayName)
            writeField(dos, savedAtMs.toString())
        }
        return out.toByteArray()
    }

    private fun writeField(dos: DataOutputStream, value: String) {
        val raw = value.toByteArray(Charsets.UTF_8)
        dos.writeInt(raw.size)
        dos.write(raw)
    }
}
