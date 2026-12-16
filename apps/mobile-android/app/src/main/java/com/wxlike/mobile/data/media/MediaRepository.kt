package com.wxlike.mobile.data.media

import android.content.Context
import android.net.Uri
import com.wxlike.mobile.core.CoreFailure
import com.wxlike.mobile.core.WxlikeCore
import com.wxlike.mobile.data.ImageHasher
import com.wxlike.mobile.data.VoiceSendResult
import com.wxlike.mobile.data.session.SessionExecutor
import uniffi.wxlike_ffi.FfiMediaBlob
import uniffi.wxlike_ffi.FfiUploadProgress
import uniffi.wxlike_ffi.OutboxState
import uniffi.wxlike_ffi.SendOutcome
import java.io.File
import java.util.UUID

/**
 * 媒体域仓库（issue #528 Batch C2）：图片 / 语音分片上传编排、媒体字节下载与上传进度。
 *
 * 上传阶段（分片）失败时尚无 outbox 任务，需用户重新选图 / 重录，这是上传层重试；
 * 发送阶段失败由 Rust outbox 持久化并由 pump 退避重试，与发送层幂等重试是两件事。
 * 媒体字节读走 [SessionExecutor] 的 401 重试；上传 / 发送为写操作，不做 401 自动重试。
 */
class MediaRepository(
    private val wxlike: WxlikeCore,
    private val appContext: Context,
    private val sessionExecutor: SessionExecutor,
) {
    /**
     * 图片发送编排（常量内存分块）：
     * 选图 content:// → 整文件 SHA-256 → mediaUploadBegin → 按服务端 partSize 分片
     * mediaUploadPart（原始字节 + 片摘要）→ mediaUploadComplete 取真实 media_id
     * → sendImage 把 media_id 并入与文本同一条持久 outbox。
     *
     * [onProgress] 只回传**服务端分片回执确认过**的 `(uploaded,total)` 字节偏移，
     * 不做本地估算；UI 进度条据此渲染。任一步失败都抛 [CoreFailure]（WxlikeException
     * 已分类），不返回假 media_id/假回执。
     *
     * 幂等键在"上传成功、即将入队发送"时生成一次；发送失败由 outbox 持久化任务，
     * UI 点重试走 retryOutbox（复用同一 task_id=幂等键），不会产生第二条消息。
     */
    suspend fun sendImage(
        conv: String,
        uri: Uri,
        text: String = "",
        onProgress: (uploaded: Long, total: Long) -> Unit = { _, _ -> },
        /** 显式 MIME（分享 cache 文件可由 ShareImagePreparer 传入）；缺省按 URI 查询。 */
        mime: String? = null,
        /**
         * 显式幂等键（分享多图重试时复用同一键，避免重复消息）；缺省每次生成 UUID。
         * 该键同时作为 outbox task_id，失败重试由持久队列复用。
         */
        idempotencyKey: String? = null,
    ): SendOutcome {
        val size = ImageHasher.querySize(appContext, uri)
        if (size <= 0L) {
            throw CoreFailure.Invalid("无法从 content:// 读取图片大小，无法声明 media.upload.begin.size")
        }
        val resolvedMime = mime ?: ImageHasher.queryMime(appContext, uri) ?: "image/jpeg"
        val name = ImageHasher.queryDisplayName(appContext, uri)
        val digest = ImageHasher.sha256(appContext, uri)

        val session = wxlike.mediaUploadBegin(
            purpose = "image", name = name, size = size, mime = resolvedMime, digest = digest,
        )
        if (session.uploadId.isEmpty()) {
            throw CoreFailure.Unexpected("media.upload.begin 未返回 upload_id")
        }
        val partSize = ImageHasher.clampChunkSize(session.partSize)
        onProgress(0L, size)

        ImageHasher.readChunks(appContext, uri, partSize) { offset, bytes, chunkSha ->
            // 真实分片上传：WxlikeClient 内部走 PUT /api/v1/uploads/{id}/chunks。
            val ack = wxlike.mediaUploadPart(session.uploadId, offset, bytes, chunkSha)
            // 以服务端确认偏移为准；回执缺字段时退回本地 offset+bytes.size。
            val uploaded = if (ack.offset > 0L) ack.offset else offset + bytes.size
            onProgress(uploaded.coerceAtMost(size), size)
        }

        val completed = wxlike.mediaUploadComplete(session.uploadId, digest)
        if (completed.mediaId.isEmpty()) {
            // 契约明确：不能拿 upload_id 冒充 media_id。
            throw CoreFailure.Unexpected("media.upload.complete 未返回 media_id，拒绝发送图片消息")
        }
        onProgress(size, size)
        val finalKey = idempotencyKey ?: UUID.randomUUID().toString()
        return wxlike.sendImage(conv, completed.mediaId, text, finalKey)
    }

    /**
     * 语音发送编排（录音产物为本地 M4A/AAC 文件）：
     * 文件 SHA-256 → mediaUploadBeginVoice（purpose=voice + 时长/波形）
     * → 按服务端 partSize 分片 mediaUploadPart → mediaUploadCompleteVoice 取真实 media_id
     * → sendVoice 并入与文本/图片同一条持久 outbox（复用幂等键）。
     *
     * 不新造发送队列；上传阶段失败尚无 outbox 任务，需用户重录/重试上传，
     * 发送阶段失败由 Rust outbox 持久化并由 pump 退避重试。任一步失败都抛
     * [CoreFailure]，不返回假 media_id/假成功。
     */
    suspend fun sendVoiceFile(
        conv: String,
        audioFile: File,
        durationMs: Long,
        waveform: List<Int>,
        onProgress: (uploaded: Long, total: Long) -> Unit = { _, _ -> },
        idempotencyKey: String? = null,
    ): VoiceSendResult {
        val size = audioFile.length()
        if (size <= 0L) {
            throw CoreFailure.Invalid("录音文件为空，无法上传语音")
        }
        if (durationMs !in 1..60_000L) {
            throw CoreFailure.Invalid("语音时长必须在 1..60000ms，实际 $durationMs")
        }
        if (waveform.size != 40 || waveform.any { it !in 0..100 }) {
            throw CoreFailure.Invalid("波形必须恰好 40 格 0..100")
        }
        val waveformLong = waveform.map { it.toLong() }
        val digest = sha256Hex(audioFile)
        val mime = "audio/mp4"
        val name = audioFile.name.ifBlank { "voice-${System.currentTimeMillis()}.m4a" }

        val session = wxlike.mediaUploadBeginVoice(
            name = name,
            size = size,
            mime = mime,
            digest = digest,
            durationMs = durationMs,
            waveform = waveformLong,
        )
        if (session.uploadId.isEmpty()) {
            throw CoreFailure.Unexpected("media.upload.begin(voice) 未返回 upload_id")
        }
        val partSize = ImageHasher.clampChunkSize(session.partSize).coerceAtLeast(64 * 1024)
        onProgress(0L, size)

        java.io.FileInputStream(audioFile).use { input ->
            val buf = ByteArray(partSize)
            var offset = 0L
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                val chunk = if (n == buf.size) buf else buf.copyOf(n)
                val chunkSha = sha256Hex(chunk)
                val ack = wxlike.mediaUploadPart(session.uploadId, offset, chunk, chunkSha)
                val uploaded = if (ack.offset > 0L) ack.offset else offset + n
                onProgress(uploaded.coerceAtMost(size), size)
                offset += n.toLong()
            }
        }

        val completed = wxlike.mediaUploadCompleteVoice(
            session.uploadId, digest, durationMs, waveformLong,
        )
        if (completed.mediaId.isEmpty()) {
            throw CoreFailure.Unexpected("media.upload.complete(voice) 未返回 media_id，拒绝发送语音")
        }
        onProgress(size, size)
        val finalKey = idempotencyKey ?: UUID.randomUUID().toString()
        val outcome = wxlike.sendVoice(conv, completed.mediaId, durationMs, waveformLong, finalKey)
        // data 层投影 FFI 状态为 UI 安全结果；FAILED 是真失败（不再自动重试），不得伪装成功。
        return VoiceSendResult(
            success = outcome.state != OutboxState.FAILED,
            msgId = outcome.msgId,
            error = outcome.error,
        )
    }

    /** 分片上传真实进度（复用 mediaUploadStatus）。 */
    suspend fun mediaUploadProgress(uploadId: String): FfiUploadProgress =
        wxlike.mediaUploadProgress(uploadId)

    suspend fun mediaBlob(mediaId: String, thumb: Boolean = false): FfiMediaBlob =
        sessionExecutor.withSessionRetry { wxlike.mediaBlobGet(mediaId, thumb) }

    /**
     * 语音气泡专用：只回字节数组，不把 [FfiMediaBlob] 类型泄漏给 UI（架构 D6）。
     * 播放侧把字节写入 cacheDir 后交给 `com.wxlike.mobile.ui.feature.voice.VoicePlayer`。
     */
    suspend fun voiceMediaBytes(mediaId: String): ByteArray =
        sessionExecutor.withSessionRetry { wxlike.mediaBlobGet(mediaId, false).bytes }
}
