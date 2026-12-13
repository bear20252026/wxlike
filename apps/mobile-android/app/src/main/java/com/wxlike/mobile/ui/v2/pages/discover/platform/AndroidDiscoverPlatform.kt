package com.wxlike.mobile.ui.v2.pages.discover.platform

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CameraMetadata
import android.hardware.camera2.CaptureRequest
import android.location.LocationManager
import android.os.Handler
import android.os.HandlerThread
import android.view.Surface
import android.view.TextureView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.viewinterop.AndroidView
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

/**
 * 发现线系统能力的真实 Android 实现（D10）。
 *
 * - 相机：CAMERA 运行时权限 + Camera2 预览 / 手电（CameraManager.setTorchMode）/ 前后摄切换；
 * - 定位：ACCESS_FINE/COARSE_LOCATION 运行时权限 + LocationManager 开关检测；
 * - 相册：Photo Picker（ActivityResultContracts.PickVisualMedia）。
 *
 * ActivityResultLauncher 只在 [rememberDiscoverPlatform] 这个 Composable 里注册一次，
 * 页面只通过 [DiscoverPlatform] 接口调用，不直接散落权限/启动器代码。
 * 无能力/被拒/失败时落到对应状态，由页面渲染 Unavailable/Failed，不做假成功。
 *
 * 说明：本文件依赖 android.* 与 androidx.activity/compose，整包 assembleDebug 被并行 FFI
 * 生成物阻塞时，无法在本机出 APK；运行时行为需模拟器/真机验收（见报告 BLOCKED）。
 */
class AndroidDiscoverPlatform(
    private val appContext: Context,
) : DiscoverPlatform {

    // ---- 相机状态 ----
    private val _cameraStatus = MutableStateFlow(DiscoverCameraStatus.NOT_REQUESTED)
    private val _torchOn = MutableStateFlow(false)
    private var cameraManager: CameraManager? = null
    private var cameraDevice: CameraDevice? = null
    private var captureSession: CameraCaptureSession? = null
    private var cameraThread: HandlerThread? = null
    private var cameraHandler: Handler? = null
    private var currentCameraId: String? = null
    private var frontFacing: Boolean = false
    private var previewTexture: TextureView? = null

    // 由 Composable 注入的启动器（避免在普通类里持有 ActivityResultLauncher）
    var launchCameraPermission: () -> Unit = {}
    var launchLocationPermission: () -> Unit = {}
    var launchAlbum: () -> Unit = {}
    private var albumCallback: ((DiscoverAlbumResult) -> Unit)? = null

    // ---- 定位状态 ----
    private val _locationStatus = MutableStateFlow(DiscoverLocationStatus.NOT_REQUESTED)

    override val camera: DiscoverCameraApi = object : DiscoverCameraApi {
        override val status: StateFlow<DiscoverCameraStatus> = _cameraStatus.asStateFlow()
        override val torchOn: StateFlow<Boolean> = _torchOn.asStateFlow()
        override fun requestPermission() = launchCameraPermission()
        override fun toggleTorch() = this@AndroidDiscoverPlatform.toggleTorch()
        override fun flipCamera() = this@AndroidDiscoverPlatform.flipCamera()
        override fun release() = releaseCamera()
    }

    override val location: DiscoverLocationApi = object : DiscoverLocationApi {
        override val status: StateFlow<DiscoverLocationStatus> = _locationStatus.asStateFlow()
        override fun requestPermission() = launchLocationPermission()
        override fun refresh() = refreshLocation()
    }

    override val album: DiscoverAlbumApi = object : DiscoverAlbumApi {
        override fun pickImage(onResult: (DiscoverAlbumResult) -> Unit) {
            albumCallback = onResult
            launchAlbum()
        }
    }

    /* ---------------- 权限结果回调（由启动器调用） ---------------- */

    fun onCameraPermissionResult(granted: Boolean) {
        if (granted) {
            _cameraStatus.value = DiscoverCameraStatus.OPENING
            openCameraIfReady()
        } else {
            _cameraStatus.value = DiscoverCameraStatus.PERMISSION_DENIED
        }
    }

    fun onLocationPermissionResult(granted: Boolean) {
        if (granted) {
            refreshLocation()
        } else {
            _locationStatus.value = DiscoverLocationStatus.DENIED
        }
    }

    fun onAlbumResult(uriString: String?) {
        albumCallback?.invoke(DiscoverAlbumResult(uriString))
        albumCallback = null
    }

    /* ---------------- 定位 ---------------- */

    fun refreshLocation() {
        val fine = appContext.checkSelfPermission(android.Manifest.permission.ACCESS_FINE_LOCATION) ==
            PackageManager.PERMISSION_GRANTED
        val coarse = appContext.checkSelfPermission(android.Manifest.permission.ACCESS_COARSE_LOCATION) ==
            PackageManager.PERMISSION_GRANTED
        if (!fine && !coarse) {
            _locationStatus.value = DiscoverLocationStatus.NOT_REQUESTED
            return
        }
        val lm = appContext.getSystemService(Context.LOCATION_SERVICE) as? LocationManager
        val enabled = lm?.isProviderEnabled(LocationManager.GPS_PROVIDER) == true ||
            lm?.isProviderEnabled(LocationManager.NETWORK_PROVIDER) == true
        _locationStatus.value = if (enabled) DiscoverLocationStatus.GRANTED else DiscoverLocationStatus.LOCATION_DISABLED
    }

    /* ---------------- 相机（Camera2） ---------------- */

    private fun ensureCameraManager(): CameraManager? {
        if (cameraManager == null) {
            cameraManager = appContext.getSystemService(Context.CAMERA_SERVICE) as? CameraManager
        }
        return cameraManager
    }

    private fun hasCameraPermission(): Boolean =
        appContext.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

    private fun openCameraIfReady() {
        val cm = ensureCameraManager() ?: run {
            _cameraStatus.value = DiscoverCameraStatus.UNAVAILABLE
            return
        }
        if (!hasCameraPermission()) {
            _cameraStatus.value = DiscoverCameraStatus.PERMISSION_DENIED
            return
        }
        try {
            val ids = cm.cameraIdList
            if (ids.isEmpty()) {
                _cameraStatus.value = DiscoverCameraStatus.UNAVAILABLE
                return
            }
            val target = pickCameraId(cm, ids)
            currentCameraId = target
            cameraThread = HandlerThread("discover-camera").also { it.start() }
            cameraHandler = Handler(cameraThread!!.looper)
            cm.openCamera(target, object : CameraDevice.StateCallback() {
                override fun onOpened(device: CameraDevice) {
                    cameraDevice = device
                    _cameraStatus.value = DiscoverCameraStatus.READY
                    previewTexture?.let { startPreview(device, it) }
                }

                override fun onDisconnected(device: CameraDevice) {
                    device.close(); cameraDevice = null
                    _cameraStatus.value = DiscoverCameraStatus.UNAVAILABLE
                }

                override fun onError(device: CameraDevice, error: Int) {
                    device.close(); cameraDevice = null
                    _cameraStatus.value = DiscoverCameraStatus.UNAVAILABLE
                }
            }, cameraHandler)
        } catch (_: SecurityException) {
            _cameraStatus.value = DiscoverCameraStatus.PERMISSION_DENIED
        } catch (_: Exception) {
            _cameraStatus.value = DiscoverCameraStatus.UNAVAILABLE
        }
    }

    private fun pickCameraId(cm: CameraManager, ids: Array<String>): String {
        val wantFacing = if (frontFacing) CameraMetadata.LENS_FACING_FRONT else CameraMetadata.LENS_FACING_BACK
        ids.firstOrNull { id ->
            runCatching {
                cm.getCameraCharacteristics(id).get(android.hardware.camera2.CameraCharacteristics.LENS_FACING) == wantFacing
            }.getOrDefault(false)
        }?.let { return it }
        return ids.first()
    }

    /** 由预览 Composable 在 TextureView 就绪后调用。 */
    fun attachPreview(textureView: TextureView) {
        previewTexture = textureView
        if (_cameraStatus.value == DiscoverCameraStatus.READY) {
            cameraDevice?.let { startPreview(it, textureView) }
        } else if (_cameraStatus.value == DiscoverCameraStatus.OPENING) {
            openCameraIfReady()
        }
    }

    private fun startPreview(device: CameraDevice, textureView: TextureView) {
        try {
            val surface = Surface(textureView.surfaceTexture)
            device.createCaptureSession(
                listOf(surface),
                object : CameraCaptureSession.StateCallback() {
                    override fun onConfigured(session: CameraCaptureSession) {
                        captureSession = session
                        val builder = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
                        builder.addTarget(surface)
                        session.setRepeatingRequest(builder.build(), null, cameraHandler)
                    }

                    override fun onConfigureFailed(session: CameraCaptureSession) {
                        _cameraStatus.value = DiscoverCameraStatus.UNAVAILABLE
                    }
                },
                cameraHandler,
            )
        } catch (_: Exception) {
            _cameraStatus.value = DiscoverCameraStatus.UNAVAILABLE
        }
    }

    private fun toggleTorch() {
        val cm = cameraManager ?: return
        val id = currentCameraId ?: return
        try {
            val next = !_torchOn.value
            cm.setTorchMode(id, next)
            _torchOn.value = next
        } catch (_: Exception) {
            // 设备不支持手电或相机占用：安全忽略，不做假成功。
        }
    }

    private fun flipCamera() {
        frontFacing = !frontFacing
        releaseCamera()
        _cameraStatus.value = DiscoverCameraStatus.OPENING
        openCameraIfReady()
    }

    private fun releaseCamera() {
        runCatching { captureSession?.close() }
        runCatching { cameraDevice?.close() }
        captureSession = null
        cameraDevice = null
        currentCameraId = null
        _torchOn.value = false
        cameraThread?.quitSafely()
        cameraThread = null
        cameraHandler = null
    }
}

/**
 * 在 Composable 中注册权限/相册启动器并返回平台门面。
 * ActivityResult 代码只出现在这里（D10）。
 */
@Composable
fun rememberDiscoverPlatform(): DiscoverPlatform {
    val context = LocalContext.current
    val platform = remember { AndroidDiscoverPlatform(context.applicationContext) }

    val cameraPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted -> platform.onCameraPermissionResult(granted) }

    val locationPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted -> platform.onLocationPermissionResult(granted) }

    val albumLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.PickVisualMedia(),
    ) { uri -> platform.onAlbumResult(uri?.toString()) }

    platform.launchCameraPermission = { cameraPermissionLauncher.launch(Manifest.permission.CAMERA) }
    platform.launchLocationPermission = {
        locationPermissionLauncher.launch(Manifest.permission.ACCESS_FINE_LOCATION)
    }
    platform.launchAlbum = {
        albumLauncher.launch(
            androidx.activity.result.PickVisualMediaRequest(
                ActivityResultContracts.PickVisualMedia.ImageOnly,
            ),
        )
    }

    return platform
}

/** 相机预览 Surface（Camera2 + TextureView）；仅在 READY/OPENING 时由页面放置。 */
@Composable
fun DiscoverCameraPreview(platform: DiscoverPlatform, modifier: Modifier = Modifier) {
    val impl = platform as? AndroidDiscoverPlatform ?: return
    AndroidView(
        factory = { ctx -> TextureView(ctx) },
        modifier = modifier,
        update = { textureView -> impl.attachPreview(textureView) },
    )
}
