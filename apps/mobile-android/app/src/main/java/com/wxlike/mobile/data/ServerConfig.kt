package com.wxlike.mobile.data

import android.content.Context
import com.wxlike.mobile.BuildConfig
import java.io.File

/**
 * 服务端地址 / 设备参数 / 两套独立存储路径。
 *
 * 优先级：SharedPreferences（登录页可改）> BuildConfig 缺省值。
 *
 * 存储分工（contracts/mobile/core-config.md §5、ffi-binding.md §6）：
 *  - [dataDir]：CoreHandle.open 的**目录形态**，内含 client.db / client.lock / secrets.tsv；
 *  - [wxlikeDbPath]：WxlikeClient.new 的**单个 SQLite 文件**（outbox + 缓存同库不同表）。
 *  两者必须独立，不能把 dataDir 当 dbPath，也不能指向同一 SQLite 文件。
 *  均放在 context.filesDir（私有、不被系统清理），**不放 cacheDir**。
 */
class ServerConfig(context: Context) {

    private val appContext = context.applicationContext
    private val prefs = appContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    /** 服务端根地址，去掉尾部斜杠；缺省取 BuildConfig 的预填公网地址。 */
    var baseUrl: String
        get() {
            val saved = prefs.getString(KEY_BASE_URL, null)
                ?.trim()
                ?.trimEnd('/')
            // 0.5.0 及更早版本可能把模拟器/本机默认值写进 SharedPreferences；
            // 这类旧默认值不能覆盖 0.5.1 预填的公网地址。用户自填的其他地址保留。
            if (saved.isNullOrBlank() || isLegacyLoopback(saved)) {
                return BuildConfig.DEFAULT_SERVER_URL
            }
            return saved
        }
        set(value) {
            prefs.edit().putString(KEY_BASE_URL, value.trim().trimEnd('/')).apply()
        }

    /** 设备标识：用于短信/QR 登录入参（不来自 CoreHandle 配置）。 */
    var deviceId: String
        get() = prefs.getString(KEY_DEVICE_ID, null)
            ?.takeIf { it.isNotBlank() }
            ?: BuildConfig.DEFAULT_DEVICE_ID
        set(value) {
            prefs.edit().putString(KEY_DEVICE_ID, value.trim()).apply()
        }

    /** CoreHandle data_dir（目录）：filesDir/wxlike-core。 */
    val dataDir: String
        get() = File(appContext.filesDir, "wxlike-core").absolutePath

    /** WxlikeClient dbPath（单文件）：filesDir/wxlike-client.db。 */
    val wxlikeDbPath: String
        get() = File(appContext.filesDir, "wxlike-client.db").absolutePath

    companion object {
        private const val PREFS_NAME = "wxlike_config"
        private const val KEY_BASE_URL = "base_url"
        private const val KEY_DEVICE_ID = "device_id"

        private fun isLegacyLoopback(base: String): Boolean = base.lowercase() in setOf(
            "http://127.0.0.1:8099",
            "http://localhost:8099",
            "http://10.0.2.2:8099",
        )
    }
}
