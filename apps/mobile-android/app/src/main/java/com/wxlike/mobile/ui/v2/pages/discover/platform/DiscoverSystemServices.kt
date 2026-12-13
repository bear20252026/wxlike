package com.wxlike.mobile.ui.v2.pages.discover.platform

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.location.LocationManager

/**
 * D10：发现线系统能力的「纯 android 检查层」。
 *
 * 只依赖 android.* 框架 API（不依赖 Compose / ActivityResult），因此可用
 * android-35 android.jar + kotlin-stdlib 直接 kotlinc 编译校验。
 * 页面（DiscoverScanPage / DiscoverNearbyPage）不散落权限与系统服务代码，
 * 统一经 [DiscoverPlatform] 或本对象获取能力状态；无能力时页面落 Unavailable。
 */
enum class DiscoverLocationAvailability {
    /** 已授权且定位开关开启，可尝试取最后已知位置。 */
    PERMISSION_GRANTED_ENABLED,

    /** 已授权但系统定位总开关关闭。 */
    PERMISSION_GRANTED_DISABLED,

    /** 未授予精/粗定位权限。 */
    PERMISSION_DENIED,
}

object DiscoverSystemServices {

    /** 相机权限（扫一扫预览前置条件）。 */
    fun hasCameraPermission(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

    /** 精或粗定位任一授权即视为有定位权限（附近的人）。 */
    fun hasLocationPermission(context: Context): Boolean =
        context.checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED ||
            context.checkSelfPermission(Manifest.permission.ACCESS_COARSE_LOCATION) == PackageManager.PERMISSION_GRANTED

    /** 定位权限 + 系统定位开关的组合状态，供页面决定「去授权 / 去开定位 / 重试」。 */
    fun locationAvailability(context: Context): DiscoverLocationAvailability {
        if (!hasLocationPermission(context)) return DiscoverLocationAvailability.PERMISSION_DENIED
        val lm = context.getSystemService(Context.LOCATION_SERVICE) as? LocationManager
        val enabled = lm?.isProviderEnabled(LocationManager.GPS_PROVIDER) == true ||
            lm?.isProviderEnabled(LocationManager.NETWORK_PROVIDER) == true
        return if (enabled) DiscoverLocationAvailability.PERMISSION_GRANTED_ENABLED
        else DiscoverLocationAvailability.PERMISSION_GRANTED_DISABLED
    }
}
