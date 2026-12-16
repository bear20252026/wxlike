package com.wxlike.mobile.data.media

import java.io.File

/**
 * 媒体上传摘要助手（issue #528 Batch C2 从 [MediaRepository] 抽出，保持域文件 ≤200 行）。
 *
 * SHA-256 hex 小写：整文件摘要用于 `mediaUploadBegin(Voice)`，分片摘要用于 `mediaUploadPart`。
 * 与 `com.wxlike.mobile.data.ImageHasher`（content:// URI 侧）互补：这里处理本地 File 与字节块。
 */
internal fun sha256Hex(file: File): String {
    val md = java.security.MessageDigest.getInstance("SHA-256")
    java.io.FileInputStream(file).use { input ->
        val buf = ByteArray(64 * 1024)
        while (true) {
            val n = input.read(buf)
            if (n <= 0) break
            md.update(buf, 0, n)
        }
    }
    return md.digest().joinToString("") { "%02x".format(it) }
}

/** 字节数组 SHA-256（hex 小写），用于单片摘要。 */
internal fun sha256Hex(bytes: ByteArray): String =
    java.security.MessageDigest.getInstance("SHA-256").digest(bytes)
        .joinToString("") { "%02x".format(it) }
