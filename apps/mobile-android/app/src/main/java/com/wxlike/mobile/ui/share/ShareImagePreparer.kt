package com.wxlike.mobile.ui.share

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import java.io.File
import java.io.FileOutputStream

/**
 * 分享图片进入发送链路前的本地准备：把 `content://`（或 `file://`）URI **复制到应用 cache**，
 * 并校验 MIME 与大小上限。复制后的 cache 文件再交给既有
 * [com.wxlike.mobile.data.CoreRepository.sendImage] 走分片上传——**不另造上传栈**。
 *
 * 权限口径：不申请 `READ_EXTERNAL_STORAGE`；分享 intent 携带的
 * `FLAG_GRANT_READ_URI_PERMISSION` 已让本 Activity/进程可经 ContentResolver 读取该 URI。
 */
object ShareImagePreparer {

    /** 单张分享图片大小上限（20 MiB）；超过则在复制前/复制中拒绝，不进入上传。 */
    const val MAX_IMAGE_BYTES: Long = 20L * 1024L * 1024L

    private const val COPY_BUFFER = 64 * 1024

    /** 复制 + 校验结果。 */
    sealed interface Result {
        data class Ok(
            val sourceUri: Uri,
            val cacheFile: File,
            val displayName: String,
            val mime: String,
            val sizeBytes: Long,
        ) : Result

        /** 非图片 MIME / 超大 / 读取失败；[reason] 直接展示给用户，不静默丢图。 */
        data class Invalid(val sourceUri: Uri, val reason: String) : Result
    }

    /**
     * @param index 多图顺序下标，用于生成不冲突的 cache 文件名。
     */
    fun prepare(context: Context, source: Uri, index: Int): Result {
        val resolver = context.contentResolver

        // 1) MIME 校验：优先 ContentResolver.getType，取不到时用扩展名兜底。
        val declaredMime = resolver.getType(source)?.lowercase().orEmpty()
        val extFromPath = source.lastPathSegment
            ?.substringAfterLast('.', "")
            ?.lowercase()
            ?.takeIf { it in IMAGE_EXTENSIONS }
        val mime = when {
            declaredMime.startsWith("image/") -> declaredMime
            extFromPath != null -> MIME_BY_EXT[extFromPath] ?: "image/$extFromPath"
            else -> ""
        }
        if (!mime.startsWith("image/")) {
            return Result.Invalid(
                source,
                "不是图片（MIME=${declaredMime.ifBlank { "未知" }}）；通用文件（PDF/zip 等）" +
                    "需服务端 msg.send 增加 file kind 与落库渲染（BLOCKED），本次不发送。",
            )
        }

        // 2) 大小预检：OpenableColumns.SIZE 可取时先拦，避免把超大文件读进 cache。
        val declaredSize = querySize(context, source)
        if (declaredSize > MAX_IMAGE_BYTES) {
            return Result.Invalid(
                source,
                "图片大小 ${declaredSize / 1024 / 1024}MB 超过上限 20MB，未复制/未上传。",
            )
        }

        // 3) 复制到 cacheDir/share_images，流式拷贝并在超限时中止删除。
        val ext = MIME_TO_EXT[mime] ?: extFromPath ?: "jpg"
        val dir = File(context.cacheDir, "share_images").apply { mkdirs() }
        val target = File(dir, "share_${System.currentTimeMillis()}_${index}_${System.nanoTime()}.$ext")

        var copied = 0L
        try {
            resolver.openInputStream(source).use { input ->
                if (input == null) {
                    return Result.Invalid(source, "无法读取分享图片流（URI 授权可能已失效）。")
                }
                FileOutputStream(target).use { out ->
                    val buf = ByteArray(COPY_BUFFER)
                    while (true) {
                        val n = input.read(buf)
                        if (n <= 0) break
                        copied += n
                        if (copied > MAX_IMAGE_BYTES) {
                            out.flush()
                            target.delete()
                            return Result.Invalid(source, "图片超过 20MB 上限，已中止复制。")
                        }
                        out.write(buf, 0, n)
                    }
                    out.flush()
                }
            }
        } catch (t: Throwable) {
            target.delete()
            return Result.Invalid(source, "复制到缓存失败：${t.message ?: t.javaClass.simpleName}")
        }

        if (copied <= 0L || !target.exists() || target.length() <= 0L) {
            target.delete()
            return Result.Invalid(source, "图片内容为空，未发送。")
        }
        if (target.length() > MAX_IMAGE_BYTES) {
            target.delete()
            return Result.Invalid(source, "图片超过 20MB 上限，未发送。")
        }

        val displayName = source.lastPathSegment?.substringAfterLast('/')?.takeIf { it.isNotBlank() }
            ?: target.name

        return Result.Ok(
            sourceUri = source,
            cacheFile = target,
            displayName = displayName,
            mime = mime,
            sizeBytes = target.length(),
        )
    }

    private fun querySize(context: Context, uri: Uri): Long = runCatching {
        context.contentResolver.query(
            uri, arrayOf(OpenableColumns.SIZE), null, null, null,
        )?.use { c -> if (c.moveToFirst() && !c.isNull(0)) c.getLong(0) else -1L } ?: -1L
    }.getOrDefault(-1L)

    private val IMAGE_EXTENSIONS = setOf("jpg", "jpeg", "png", "webp", "gif", "bmp", "heic", "heif")

    private val MIME_BY_EXT = mapOf(
        "jpg" to "image/jpeg",
        "jpeg" to "image/jpeg",
        "png" to "image/png",
        "webp" to "image/webp",
        "gif" to "image/gif",
        "bmp" to "image/bmp",
        "heic" to "image/heic",
        "heif" to "image/heif",
    )

    private val MIME_TO_EXT = mapOf(
        "image/jpeg" to "jpg",
        "image/png" to "png",
        "image/webp" to "webp",
        "image/gif" to "gif",
        "image/bmp" to "bmp",
        "image/heic" to "heic",
        "image/heif" to "heif",
    )
}
