package com.wxlike.mobile.ui.feature.voice

import android.content.Context
import android.media.MediaMetadataRetriever
import android.media.MediaRecorder
import android.os.Build
import java.io.File

/**
 * 语音录音器（android.* 依赖，独立于 Compose，可用 android.jar 单独编译验证）。
 *
 * 输出 AAC/M4A、单声道、44.1kHz、64kbps 到应用缓存目录；真实时长用
 * [MediaMetadataRetriever] 读容器元数据（不按采样数估算）。
 *
 * 安全红线：来电 / 退后台 / 录音中断 / 用户上滑取消都必须走 [cancel] 或 [stop]
 * 释放 [MediaRecorder] 并删除临时文件——**不允许后台偷录、不允许麦克风泄漏**。
 */
class VoiceRecorder(private val context: Context) {

    private var recorder: MediaRecorder? = null
    private var outputFile: File? = null
    private var startedAtMs: Long = 0L

    val isRecording: Boolean get() = recorder != null

    /** 开始录音；成功返回输出文件，失败返回 null（已清理半成品）。 */
    fun start(): File? {
        if (recorder != null) return outputFile
        val dir = File(context.cacheDir, "voice").apply { mkdirs() }
        val file = File(dir, "voice-${System.currentTimeMillis()}.m4a")
        return try {
            val r = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                MediaRecorder(context)
            } else {
                @Suppress("DEPRECATION")
                MediaRecorder()
            }
            r.setAudioSource(MediaRecorder.AudioSource.MIC)
            r.setOutputFormat(MediaRecorder.OutputFormat.MPEG_4)
            r.setAudioEncoder(MediaRecorder.AudioEncoder.AAC)
            r.setAudioEncodingBitRate(64_000)
            r.setAudioSamplingRate(44_100)
            r.setAudioChannels(1)
            r.setOutputFile(file.absolutePath)
            r.prepare()
            r.start()
            recorder = r
            outputFile = file
            startedAtMs = System.currentTimeMillis()
            file
        } catch (t: Throwable) {
            releaseQuietly()
            file.delete()
            null
        }
    }

    /** 读取当前最大振幅（0..32767）；未录音或异常返回 0。UI 协程按 ~100ms 轮询。 */
    fun pollAmplitude(): Int = try {
        recorder?.maxAmplitude ?: 0
    } catch (_: Throwable) {
        0
    }

    /**
     * 停止录音并返回产物（含真实时长）。停止失败 / 文件为空 / 时长非法时返回 null
     * 并删除临时文件，绝不返回假录音。
     */
    fun stop(): RecordedVoice? {
        val r = recorder ?: return null
        val file = outputFile
        return try {
            r.stop()
            r.release()
            recorder = null
            val durationMs = readDurationMs(file)
            if (file == null || !file.exists() || file.length() <= 0L || durationMs <= 0L) {
                file?.delete()
                null
            } else {
                RecordedVoice(file, durationMs)
            }
        } catch (t: Throwable) {
            releaseQuietly()
            file?.delete()
            null
        } finally {
            recorder = null
        }
    }

    /** 取消：停止、释放、删除临时文件（上滑取消 / 来电 / 退后台 / 中断）。 */
    fun cancel() {
        try {
            recorder?.stop()
        } catch (_: Throwable) {
            // 未 start 或已出错时 stop 会抛，忽略后仍要 release+删文件。
        }
        releaseQuietly()
        outputFile?.delete()
        outputFile = null
    }

    private fun releaseQuietly() {
        try {
            recorder?.release()
        } catch (_: Throwable) {
        }
        recorder = null
    }

    /** 读 M4A 容器真实时长（毫秒）；失败回退墙钟时长，再不行返回 0。 */
    private fun readDurationMs(file: File?): Long {
        if (file == null || !file.exists()) return 0L
        val retriever = MediaMetadataRetriever()
        return try {
            retriever.setDataSource(file.absolutePath)
            val raw = retriever.extractMetadata(MediaMetadataRetriever.METADATA_KEY_DURATION)
            raw?.toLongOrNull()
                ?: (System.currentTimeMillis() - startedAtMs).coerceAtLeast(0L)
        } catch (_: Throwable) {
            (System.currentTimeMillis() - startedAtMs).coerceAtLeast(0L)
        } finally {
            try {
                retriever.release()
            } catch (_: Throwable) {
            }
        }
    }
}

/** 一次成功录音的产物：本地文件 + 真实时长（毫秒）。 */
data class RecordedVoice(val file: File, val durationMs: Long)
