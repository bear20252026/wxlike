package com.wxlike.mobile.core.session

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.DataInputStream
import java.io.DataOutputStream
import java.io.IOException

/**
 * [SessionCredential] 的二进制序列化（纯 JVM，无 android.util.Base64 / org.json 依赖）。
 *
 * 格式（大端）：
 * ```
 * magic(4) = "WXS1" | version(1)
 * version=1（0.6.0 旧格式）：对 5 个字段依次写 length(4) + UTF-8 bytes
 *   token, userId, serverUrl, displayName, savedAtMs(十进制字符串)
 * version=2（0.6.1 起）：在末尾追加第 6 个字段 refreshToken
 *   token, userId, serverUrl, displayName, savedAtMs, refreshToken
 * version=3（登录永久持久化 follow-up）：在末尾追加第 7 个字段 expiresAtMs
 *   token, userId, serverUrl, displayName, savedAtMs, refreshToken, expiresAtMs
 * ```
 *
 * 为什么不用 SharedPreferences 明文 / JSON 直写：token 必须先经 [SessionCipher] 加密，
 * 序列化只负责把字段稳定地编成字节，密文由存储层落盘。长度前缀编码避免分隔符注入
 * （token 可能含任意 base64url 字符），且损坏时可被显式识别为「反序列化失败」。
 *
 * 版本兼容：
 *  - 编码恒写当前 [VERSION]（v3，含 refreshToken 与 expiresAtMs）；
 *  - 解码同时接受 v1（refreshToken/expiresAtMs 缺省）、v2（expiresAtMs 缺省）与 v3；
 *    未知版本 / 截断 / 魔数错误均返回 null（调用方据此拒绝恢复并降级未登录），
 *    **绝不抛异常穿透到 UI**，也绝不返回半条凭证。
 */
object SessionCredentialCodec {

    private const val MAGIC = "WXS1"
    private const val VERSION: Byte = 3
    private const val VERSION_V1: Byte = 1
    private const val VERSION_V2: Byte = 2

    /** 编码为字节数组；字段顺序固定，便于跨版本演进时按 version 分支。 */
    fun encode(credential: SessionCredential): ByteArray {
        val out = ByteArrayOutputStream()
        DataOutputStream(out).use { dos ->
            dos.writeBytes(MAGIC)
            dos.writeByte(VERSION.toInt())
            writeField(dos, credential.token)
            writeField(dos, credential.userId)
            writeField(dos, credential.serverUrl)
            writeField(dos, credential.displayName)
            writeField(dos, credential.savedAtMs.toString())
            writeField(dos, credential.refreshToken)
            writeField(dos, credential.expiresAtMs.toString())
        }
        return out.toByteArray()
    }

    /**
     * 解码；任何格式错误返回 null（不抛）。调用方必须把 null 视为「密文/数据损坏，拒绝恢复」。
     * 兼容 v1（无 refreshToken/expiresAtMs）、v2（无 expiresAtMs）与 v3。
     */
    fun decode(bytes: ByteArray): SessionCredential? {
        return try {
            val dis = DataInputStream(ByteArrayInputStream(bytes))
            val magic = ByteArray(4)
            dis.readFully(magic)
            if (String(magic, Charsets.US_ASCII) != MAGIC) return null
            val version = dis.readByte()
            when (version) {
                VERSION_V1 -> decodeV1(dis)
                VERSION_V2 -> decodeV2(dis)
                VERSION -> decodeV3(dis)
                else -> null
            }
        } catch (e: IOException) {
            null
        }
    }

    /** v1：5 个字段，refreshToken/expiresAtMs 缺省（旧密文无静默续期凭据与过期时间）。 */
    private fun decodeV1(dis: DataInputStream): SessionCredential? {
        val token = readField(dis) ?: return null
        val userId = readField(dis) ?: return null
        val serverUrl = readField(dis) ?: return null
        val displayName = readField(dis) ?: return null
        // 数值字段缺失/截断/非数字都视为损坏：严格返回 null，绝不静默补 0 放行半条凭证。
        val savedAtMs = readLongField(dis) ?: return null
        // 严格模式：必须恰好读完，尾部多余字节视为损坏（防止拼接/篡改）。
        if (dis.available() != 0) return null
        return SessionCredential(
            token = token,
            userId = userId,
            serverUrl = serverUrl,
            displayName = displayName,
            savedAtMs = savedAtMs,
            refreshToken = "",
            expiresAtMs = 0L,
        )
    }

    /** v2：6 个字段，末位为 refreshToken；expiresAtMs 缺省为 0（未知，运行期 401 兜底）。 */
    private fun decodeV2(dis: DataInputStream): SessionCredential? {
        val token = readField(dis) ?: return null
        val userId = readField(dis) ?: return null
        val serverUrl = readField(dis) ?: return null
        val displayName = readField(dis) ?: return null
        val savedAtMs = readLongField(dis) ?: return null
        val refreshToken = readField(dis) ?: return null
        if (dis.available() != 0) return null
        return SessionCredential(
            token = token,
            userId = userId,
            serverUrl = serverUrl,
            displayName = displayName,
            savedAtMs = savedAtMs,
            refreshToken = refreshToken,
            expiresAtMs = 0L,
        )
    }

    /** v3：7 个字段，末位为 expiresAtMs（毫秒时间戳；0 表示服务端未回传）。 */
    private fun decodeV3(dis: DataInputStream): SessionCredential? {
        val token = readField(dis) ?: return null
        val userId = readField(dis) ?: return null
        val serverUrl = readField(dis) ?: return null
        val displayName = readField(dis) ?: return null
        val savedAtMs = readLongField(dis) ?: return null
        val refreshToken = readField(dis) ?: return null
        val expiresAtMs = readLongField(dis) ?: return null
        if (dis.available() != 0) return null
        return SessionCredential(
            token = token,
            userId = userId,
            serverUrl = serverUrl,
            displayName = displayName,
            savedAtMs = savedAtMs,
            refreshToken = refreshToken,
            expiresAtMs = expiresAtMs,
        )
    }

    private fun writeField(dos: DataOutputStream, value: String) {
        val raw = value.toByteArray(Charsets.UTF_8)
        dos.writeInt(raw.size)
        dos.write(raw)
    }

    private fun readField(dis: DataInputStream): String? {
        return try {
            val len = dis.readInt()
            if (len < 0 || len > MAX_FIELD_BYTES) return null
            val raw = ByteArray(len)
            dis.readFully(raw)
            String(raw, Charsets.UTF_8)
        } catch (e: IOException) {
            null
        }
    }

    /** 数值字段：缺失/截断/非数字一律返回 null（调用方据此拒绝恢复，绝不静默补 0）。 */
    private fun readLongField(dis: DataInputStream): Long? =
        readField(dis)?.toLongOrNull()

    /** 单字段上限 64KiB，防止损坏长度头导致巨型分配。 */
    private const val MAX_FIELD_BYTES = 64 * 1024
}
