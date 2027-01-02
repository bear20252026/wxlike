package com.wxlike.mobile.push

import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Intent
import android.Manifest
import android.content.pm.PackageManager
import androidx.core.app.NotificationCompat
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage
import com.wxlike.mobile.MainActivity
import com.wxlike.mobile.WxlikeApp

/**
 * FCM 入口：只做两件事——上报 token 给 Rust 核心、把服务端 data-only 消息
 * （from_user / conv_id，不含正文）展示成本地通知。
 *
 * 服务端从不把消息正文放进推送 payload；这里也不自造正文。
 */
class WxlikeFirebaseMessagingService : FirebaseMessagingService() {
    override fun onNewToken(token: String) {
        (application as? WxlikeApp)?.container?.submitPushToken("android", token)
    }

    override fun onMessageReceived(message: RemoteMessage) {
        val data = message.data
        val fromUser = data["from_user"]?.takeIf { it.isNotBlank() } ?: return
        val convId = data["conv_id"].orEmpty()
        if (!canPostNotifications()) return

        val intent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            putExtra("conv_id", convId)
        }
        val pending = PendingIntent.getActivity(
            this,
            convId.hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = NotificationCompat.Builder(this, WxlikeApp.PUSH_CHANNEL_ID)
            .setSmallIcon(android.R.drawable.ic_dialog_email)
            .setContentTitle(fromUser)
            .setContentText("发来一条消息")
            .setAutoCancel(true)
            .setContentIntent(pending)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .build()
        getSystemService(NotificationManager::class.java)
            .notify(convId.hashCode(), notification)
    }

    private fun canPostNotifications(): Boolean {
        if (android.os.Build.VERSION.SDK_INT < 33) return true
        return checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
    }
}
