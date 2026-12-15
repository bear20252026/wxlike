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
 * [SessionCredentialCodec] 单测：
 *  - 0.6.1 codec v2 新增 refreshToken；
 *  - 登录永久持久化 follow-up codec v3 再新增 expiresAtMs（access 过期时间，毫秒）；
 *  - 必须与 0.6.0 的 v1、0.6.1 的 v2 密文双向兼容，损坏/未知版本一律返回 null（绝不抛异常）。
 */
class SessionCredentialCodecTest {

    @Test
    fun v3Roundtrip_preservesAllFieldsIncludingRefreshAndExpiry() {
        val credential = SessionCredential(
            token = "access-token-abc",
            userId = "user-16",
            serverUrl = "https://wxlike.example",
            displayName = "昵称",
            savedAtMs = 1_700_000_000_000L,
            refreshToken = "refresh-token-xyz",
            expiresAtMs = 1_700_000_360_000L,
        )

        val decoded = SessionCredentialCodec.decode(SessionCredentialCodec.encode(credential))

        assertNotNull(decoded)
        assertEquals(credential, decoded)
        assertEquals("refresh-token-xyz", decoded!!.refreshToken)
        assertEquals("access-token-abc", decoded.token)
        assertEquals(1_700_000_360_000L, decoded.expiresAtMs)
    }

    @Test
    fun encodedBytes_useVersion3() {
        val bytes = SessionCredentialCodec.encode(
            SessionCredential("t", "u", "https://s", savedAtMs = 1L, refreshToken = "r", expiresAtMs = 2L),
        )
        // magic "WXS1" 占 4 字节，第 5 字节为版本号。
        assertEquals(3, bytes[4].toInt() and 0xFF)
    }

    @Test
    fun v1LegacyBytes_decodeWithEmptyRefreshAndExpiry_compatible() {
        // 手工构造 0.6.0 codec v1 字节：magic + version=1 + 5 个字段（无 refresh/expires）。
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
        // v1 没有 refresh/expires 字段：按空串/0 兼容，不允许崩、不允许伪造。
        assertEquals("", decoded.refreshToken)
        assertEquals(0L, decoded.expiresAtMs)
    }

    @Test
    fun v2LegacyBytes_decodeWithRefreshButZeroExpiry_compatible() {
        // 手工构造 0.6.1 codec v2 字节：magic + version=2 + 6 个字段（有 refresh，无 expires）。
        val v2Bytes = encodeV2(
            token = "v2-access",
            userId = "v2-user",
            serverUrl = "https://v2.example",
            displayName = "v2 昵称",
            savedAtMs = 1_700_000_000_000L,
            refreshToken = "v2-refresh",
        )

        val decoded = SessionCredentialCodec.decode(v2Bytes)

        assertNotNull("v2 旧密文必须仍可解码", decoded)
        assertEquals("v2-access", decoded!!.token)
        assertEquals("v2-refresh", decoded.refreshToken)
        // v2 没有 expiresAtMs：按 0（未知过期）兼容，冷启动不预刷新，运行期 401 兜底。
        assertEquals(0L, decoded.expiresAtMs)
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
    fun v3Decode_rejectsTrailingBytes() {
        val valid = SessionCredentialCodec.encode(
            SessionCredential("t", "u", "https://s", refreshToken = "r", expiresAtMs = 123L),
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

    /** 复刻 0.6.0 v1 编码（5 字段，无 refresh/expires），用于兼容性测试。 */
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

    /** 复刻 0.6.1 v2 编码（6 字段，有 refresh、无 expires），用于兼容性测试。 */
    private fun encodeV2(
        token: String,
        userId: String,
        serverUrl: String,
        displayName: String,
        savedAtMs: Long,
        refreshToken: String,
    ): ByteArray {
        val out = ByteArrayOutputStream()
        DataOutputStream(out).use { dos ->
            dos.writeBytes("WXS1")
            dos.writeByte(2)
            writeField(dos, token)
            writeField(dos, userId)
            writeField(dos, serverUrl)
            writeField(dos, displayName)
            writeField(dos, savedAtMs.toString())
            writeField(dos, refreshToken)
        }
        return out.toByteArray()
    }

    private fun writeField(dos: DataOutputStream, value: String) {
        val raw = value.toByteArray(Charsets.UTF_8)
        dos.writeInt(raw.size)
        dos.write(raw)
    }
}
