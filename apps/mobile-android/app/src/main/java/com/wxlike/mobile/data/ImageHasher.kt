package com.wxlike.mobile.data

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import java.io.File
import java.security.MessageDigest

/**
 * 图片选择后的流式读取与 SHA-256。
 *
 * 硬约束：**常量内存、分块读**，绝不用 `readBytes()` 一次性把大图读进内存。
 * 选图来源是 `ActivityResultContracts.PickVisualMedia` 返回的 `content://` URI，
 * 通过 ContentResolver 流式打开（临时读授权，无需存储权限）。
 */
object ImageHasher {

    private const val HASH_BUFFER = 64 * 1024

    /** 整文件 SHA-256（hex 小写），用于 media.upload.start 的 digest 秒传快路径。 */
    fun sha256(context: Context, uri: Uri): String {
        val digest = MessageDigest.getInstance("SHA-256")
        context.contentResolver.openInputStream(uri).use { input ->
            requireNotNull(input) { "无法打开图片流：$uri" }
            val buf = ByteArray(HASH_BUFFER)
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                digest.update(buf, 0, n)
            }
        }
        return digest.digest().toHex()
    }

    /**
     * 按 [chunkSize] 分块流式读取，每片回调一次（片内字节 + 该片 SHA-256）。
     *
     * @return 实际读取的总字节数。
     */
    suspend fun readChunks(
        context: Context,
        uri: Uri,
        chunkSize: Int,
        onChunk: suspend (offset: Long, bytes: ByteArray, chunkSha256: String) -> Unit,
    ): Long {
        require(chunkSize > 0) { "chunkSize 必须为正" }
        var offset = 0L
        context.contentResolver.openInputStream(uri).use { input ->
            requireNotNull(input) { "无法打开图片流：$uri" }
            val buf = ByteArray(chunkSize)
            while (true) {
                // InputStream.read 可能短读，循环读满一个分片。
                var read = 0
                while (read < chunkSize) {
                    val n = input.read(buf, read, chunkSize - read)
                    if (n < 0) break
                    read += n
                }
                if (read <= 0) break
                val slice = if (read == chunkSize) buf else buf.copyOf(read)
                val chunkDigest = MessageDigest.getInstance("SHA-256").digest(slice).toHex()
                onChunk(offset, slice, chunkDigest)
                offset += read
                if (read < chunkSize) break
            }
        }
        return offset
    }

    /** 查询 content:// 声明的字节大小（取不到返回 -1，由调用方决定是否用流长度）。 */
    fun querySize(context: Context, uri: Uri): Long {
        runCatching {
            context.contentResolver.query(
                uri, arrayOf(OpenableColumns.SIZE), null, null, null,
            )?.use { cursor ->
                if (cursor.moveToFirst() && !cursor.isNull(0)) return cursor.getLong(0)
            }
        }
        // 分享入口会把图片复制到 cache 后以 file:// 上传；file scheme 无 ContentProvider，
        // OpenableColumns 查不到，这里用本地文件长度兜底，避免被误判为“大小为 0”。
        if (uri.scheme == "file") {
            runCatching { uri.path?.let { File(it).length() }?.takeIf { it > 0L } }
                .getOrNull()?.let { return it }
        }
        return -1L
    }

    /** 查询 MIME（PickVisualMedia 通常能给 image 类型；取不到返回 null）。 */
    fun queryMime(context: Context, uri: Uri): String? =
        runCatching { context.contentResolver.getType(uri) }.getOrNull()

    /** 从 content:// 或 file:// 取一个展示用文件名。 */
    fun queryDisplayName(context: Context, uri: Uri): String {
        runCatching {
            context.contentResolver.query(
                uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null,
            )?.use { cursor ->
                if (cursor.moveToFirst() && !cursor.isNull(0)) return cursor.getString(0)
            }
        }
        // file:// cache 文件：直接用路径末段作为上传文件名（保留扩展名）。
        if (uri.scheme == "file") {
            uri.lastPathSegment?.takeIf { it.isNotBlank() }?.let { return it }
        }
        return "image-${System.currentTimeMillis()}.jpg"
    }

    /** 把服务端给的 chunk_size 收敛到安全区间，避免超大缓冲；0/缺失给 512KiB。 */
    fun clampChunkSize(serverChunkSize: Long): Int {
        val fallback = 512 * 1024
        if (serverChunkSize <= 0L) return fallback
        return serverChunkSize.coerceIn(64 * 1024L, 4L * 1024 * 1024L).toInt()
    }

    private fun ByteArray.toHex(): String =
        buildString(size * 2) {
            for (b in this@toHex) {
                val v = b.toInt() and 0xFF
                append(HEX[v ushr 4])
                append(HEX[v and 0x0F])
            }
        }

    private val HEX = "0123456789abcdef".toCharArray()
}
