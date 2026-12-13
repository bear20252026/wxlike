package com.wxlike.mobile.ui.feature.voice

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioManager
import android.media.MediaPlayer
import java.io.File

/**
 * 语音气泡播放器（android.* 依赖，独立于 Compose，可用 android.jar 单独编译）。
 *
 * 只负责本地临时文件的播放：prepare（阻塞，调用方在 IO 协程）→ play/pause →
 * 进度查询/跳转 → 扬声器/听筒切换 → release。不负责下载（下载由 UI 经
 * CoreRepository.mediaBlob 完成后写临时文件）。
 *
 * 扬声器/听筒：语音走 USAGE_VOICE_COMMUNICATION，配合 AudioManager 模式与
 * isSpeakerphoneOn 切换；release 时恢复普通模式，避免占用音频路由。
 */
class VoicePlayer(private val context: Context) {

    private var player: MediaPlayer? = null
    private val audioManager: AudioManager? =
        context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager

    var speakerOn: Boolean = true
        private set

    var onCompletion: (() -> Unit)? = null
    var onError: ((String) -> Unit)? = null

    val isPlaying: Boolean
        get() = try {
            player?.isPlaying == true
        } catch (_: Throwable) {
            false
        }

    val positionMs: Int
        get() = try {
            player?.currentPosition ?: 0
        } catch (_: Throwable) {
            0
        }

    val durationMs: Int
        get() = try {
            player?.duration ?: 0
        } catch (_: Throwable) {
            0
        }

    /** 准备播放本地文件；重复调用会先释放旧实例。失败回调 [onError] 并返回 false。 */
    fun prepare(file: File): Boolean {
        releasePlayer()
        return try {
            val mp = MediaPlayer()
            mp.setAudioAttributes(
                AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_VOICE_COMMUNICATION)
                    .setContentType(AudioAttributes.CONTENT_TYPE_SPEECH)
                    .build(),
            )
            mp.setDataSource(file.absolutePath)
            mp.setOnCompletionListener { onCompletion?.invoke() }
            mp.setOnErrorListener { _, what, extra ->
                onError?.invoke("播放失败($what/$extra)")
                true
            }
            mp.prepare()
            player = mp
            applySpeakerRouting()
            true
        } catch (t: Throwable) {
            onError?.invoke(t.message ?: t.toString())
            false
        }
    }

    fun play() {
        try {
            player?.start()
        } catch (t: Throwable) {
            onError?.invoke(t.message ?: t.toString())
        }
    }

    fun pause() {
        try {
            if (player?.isPlaying == true) player?.pause()
        } catch (_: Throwable) {
        }
    }

    fun seekTo(ms: Int) {
        try {
            player?.seekTo(ms.coerceAtLeast(0))
        } catch (_: Throwable) {
        }
    }

    /** 切换扬声器/听筒，返回切换后的状态。 */
    fun toggleSpeaker(): Boolean {
        speakerOn = !speakerOn
        applySpeakerRouting()
        return speakerOn
    }

    private fun applySpeakerRouting() {
        val am = audioManager ?: return
        try {
            am.mode = AudioManager.MODE_IN_COMMUNICATION
            am.isSpeakerphoneOn = speakerOn
        } catch (_: Throwable) {
        }
    }

    private fun restoreAudioRouting() {
        val am = audioManager ?: return
        try {
            am.isSpeakerphoneOn = false
            am.mode = AudioManager.MODE_NORMAL
        } catch (_: Throwable) {
        }
    }

    fun release() {
        releasePlayer()
        restoreAudioRouting()
    }

    private fun releasePlayer() {
        try {
            player?.release()
        } catch (_: Throwable) {
        }
        player = null
    }
}
