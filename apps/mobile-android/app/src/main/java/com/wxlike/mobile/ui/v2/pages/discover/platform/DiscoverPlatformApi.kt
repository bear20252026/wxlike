package com.wxlike.mobile.ui.v2.pages.discover.platform

import kotlinx.coroutines.flow.StateFlow

/**
 * 发现线系统能力平台接口（D10）。
 *
 * 相机 / 相册 / 定位 / 权限统一走 platform.api，页面不直接散落
 * ActivityResultLauncher、checkSelfPermission、CameraManager、LocationManager 代码。
 * 无能力（无相机、定位关闭、权限拒绝、相册不可用）时返回明确状态，页面渲染 Unavailable/Failed，
 * 不做假成功。
 *
 * 本文件为纯 Kotlin 接口（不 import android.* / compose），便于 JVM 单测；
 * Android 实现在 [AndroidDiscoverPlatform]。
 */

/** 相机能力状态（与 DiscoverLogic.ScanCameraState 对应，避免 UI 直接依赖枚举实现细节）。 */
enum class DiscoverCameraStatus {
    NOT_REQUESTED,
    REQUESTING,
    PERMISSION_DENIED,
    OPENING,
    READY,
    UNAVAILABLE,
}

/** 定位能力状态（与 DiscoverLogic.NearbyLocationState 对应）。 */
enum class DiscoverLocationStatus {
    NOT_REQUESTED,
    REQUESTING,
    GRANTED,
    DENIED,
    DENIED_PERMANENTLY,
    LOCATION_DISABLED,
}

/** 相册选择结果：uri 字符串或 null（用户取消/不可用）。 */
data class DiscoverAlbumResult(val uri: String?)

interface DiscoverCameraApi {
    val status: StateFlow<DiscoverCameraStatus>
    val torchOn: StateFlow<Boolean>
    /** 发起 CAMERA 运行时权限请求；授权后由实现打开预览。 */
    fun requestPermission()
    /** 切换手电（CameraManager.setTorchMode）；无相机/未授权时安全空操作。 */
    fun toggleTorch()
    /** 前后摄切换。 */
    fun flipCamera()
    /** 释放相机资源（页面 onDispose 调用）。 */
    fun release()
}

interface DiscoverLocationApi {
    val status: StateFlow<DiscoverLocationStatus>
    /** 发起 ACCESS_FINE/COARSE_LOCATION 运行时权限请求。 */
    fun requestPermission()
    /** 重新检查系统定位开关与权限（返回后重进页面时调用）。 */
    fun refresh()
}

interface DiscoverAlbumApi {
    /** 打开系统相册（Photo Picker / ACTION_PICK）；回调 uri 或 null。 */
    fun pickImage(onResult: (DiscoverAlbumResult) -> Unit)
}

/** 发现线平台门面：页面只依赖它。 */
interface DiscoverPlatform {
    val camera: DiscoverCameraApi
    val location: DiscoverLocationApi
    val album: DiscoverAlbumApi
}
