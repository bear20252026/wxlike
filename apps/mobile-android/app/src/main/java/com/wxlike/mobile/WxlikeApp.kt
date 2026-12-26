package com.wxlike.mobile

import android.app.Application
import android.app.NotificationChannel
import android.app.NotificationManager
import com.google.firebase.FirebaseApp
import com.google.firebase.FirebaseOptions
import com.wxlike.mobile.di.AppContainer

/** Application：持有全局 [AppContainer]（唯一 WxlikeCore 单核生命周期）。 */
class WxlikeApp : Application() {
    lateinit var container: AppContainer
        private set

    override fun onCreate() {
        super.onCreate()
        createMessageChannel()
        initFirebaseIfConfigured()
        container = AppContainer(this)
    }

    /** 通知渠道必须先建，Android 8+ 本地通知才会显示。 */
    private fun createMessageChannel() {
        val manager = getSystemService(NotificationManager::class.java)
        val channel = NotificationChannel(
            PUSH_CHANNEL_ID,
            "新消息",
            NotificationManager.IMPORTANCE_HIGH,
        ).apply { description = "好友消息与通话提醒" }
        manager.createNotificationChannel(channel)
    }

    /**
     * FCM 初始化：BuildConfig 的四个环境注入项全部非空才初始化 FirebaseApp；
     * 缺省时不调用 Firebase（不产生无效 token，也不伪造推送已开启）。
     */
    private fun initFirebaseIfConfigured() {
        if (FirebaseApp.getApps(this).isNotEmpty()) return
        val appId = BuildConfig.FCM_APPLICATION_ID
        val apiKey = BuildConfig.FCM_API_KEY
        val projectId = BuildConfig.FCM_PROJECT_ID
        val senderId = BuildConfig.FCM_SENDER_ID
        if (appId.isBlank() || apiKey.isBlank() || projectId.isBlank() || senderId.isBlank()) return
        val options = FirebaseOptions.Builder()
            .setApplicationId(appId)
            .setApiKey(apiKey)
            .setProjectId(projectId)
            .setGcmSenderId(senderId)
            .build()
        FirebaseApp.initializeApp(this, options)
    }

    companion object {
        const val PUSH_CHANNEL_ID = "wxlike_messages"
    }
}
