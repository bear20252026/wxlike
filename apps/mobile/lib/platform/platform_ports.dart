/// 手机硬件与系统能力的唯一入口。
///
/// G13 以及后续页面不允许各自引插件；相机、相册、麦克风、定位、通知、
/// 文件、音频路由都从这里走。端口只有抽象，Android 实现见
/// `method_channel_platform.dart`，iOS 目标当前不在仓库内（见 README）。
library;

import 'dart:typed_data';

enum PlatformPermission { camera, microphone, photos, location, notifications, files }

enum PermissionStatus {
  granted,
  limited,
  denied,
  permanentlyDenied,
  restricted;

  bool get allowsUse => this == granted || this == limited;
}

enum MediaKind { image, video, file, audio }

class CapturedMedia {
  const CapturedMedia({
    required this.ref,
    required this.kind,
    this.name = '',
    this.mimeType = '',
    this.bytes = 0,
    this.durationMs = 0,
    this.data,
    this.sha256,
  });

  /// 平台侧可再次读取的引用（Android 为 content:// 或应用私有文件路径）。
  /// 它不是服务端 media_id；上传必须走 G04。
  final String ref;
  final MediaKind kind;
  final String name;
  final String mimeType;

  /// 媒体字节大小（整数，来自平台通道 map['bytes']），不是字节载荷本身。
  final int bytes;
  final int durationMs;

  /// 可选的原始字节载荷。当前 `method_channel_platform.dart` 只回传大小整数、
  /// 不回传字节，故运行期为 null；网关据此诚实失败（MEDIA_BYTES_UNAVAILABLE），
  /// 绝不拿空字节或 ref 冒充上传成功。平台通道补齐字节回传后即走真实分片序列。
  final Uint8List? data;

  /// 可选的整文件 SHA-256（由平台侧原生计算）。服务端 upload.complete 强制校验
  /// 摘要；mobile 未引入 crypto 包，故由平台通道回传。缺失时网关在分片后明确报错。
  final String? sha256;

  /// 用解析出的字节/摘要派生一份带载荷的副本（其余字段不变）。
  CapturedMedia copyWith({
    Uint8List? data,
    String? sha256,
    int? bytes,
  }) =>
      CapturedMedia(
        ref: ref,
        kind: kind,
        name: name,
        mimeType: mimeType,
        bytes: bytes ?? this.bytes,
        durationMs: durationMs,
        data: data ?? this.data,
        sha256: sha256 ?? this.sha256,
      );
}

/// 选图/拍照后真正拿到的字节载荷 + 整文件摘要（分片上传用）。
class LoadedMediaBytes {
  const LoadedMediaBytes({
    required this.bytes,
    required this.sha256,
    required this.mimeType,
    required this.size,
  });

  final Uint8List bytes;
  final String sha256;
  final String mimeType;
  final int size;
}

/// 媒体字节加载接缝：把 [CapturedMedia] 的 `ref`（真实文件路径或 `content://`）
/// 解析成真实字节 + SHA-256。默认实现见 `media_byte_loader.dart`；测试可注入假实现。
///
/// 实现必须**返回真实字节**；拿不到就抛 [G12Failure]（unavailable/retryable），
/// 绝不允许返回空字节或伪造摘要让网关假装上传成功。
abstract class MediaByteLoader {
  Future<LoadedMediaBytes> load(CapturedMedia media);
}

class LocationFix {
  const LocationFix({
    required this.latitude,
    required this.longitude,
    required this.accuracyMeters,
    required this.capturedAtMs,
  });

  final double latitude;
  final double longitude;
  final double accuracyMeters;
  final int capturedAtMs;
}

enum NetworkStatus { online, offline }

enum PlatformSettingsPage { app, notifications, location }

abstract class SecretStore {
  Future<String?> read(String key);

  Future<void> write(String key, String value);

  Future<void> delete(String key);
}

abstract class PlatformPort implements SecretStore {
  Future<PermissionStatus> permissionStatus(PlatformPermission permission);

  Future<PermissionStatus> requestPermission(PlatformPermission permission);

  Future<void> openSettings(PlatformSettingsPage page);

  /// 用户取消返回 null；权限被拒抛 [G12Failure]（见 `shell/contracts.dart`）。
  Future<CapturedMedia?> pickPhoto();

  Future<CapturedMedia?> takePhoto();

  Future<CapturedMedia?> pickFile();

  Future<void> startVoiceRecording();

  /// 取消录制时返回 null，并保证硬件已释放。
  Future<CapturedMedia?> stopVoiceRecording({required bool cancel});

  Future<void> playAudio(String ref);

  Future<void> stopAudio();

  Future<LocationFix> currentLocation();

  Future<void> setSpeaker(bool on);

  Future<void> saveImageToGallery(String ref);

  Stream<NetworkStatus> networkStatus();
}

class PushToken {
  const PushToken({required this.platform, required this.token});

  final String platform;
  final String token;
}

abstract class PushPort {
  /// 未配置 FCM/APNs 时返回 null（不是空字符串）。
  Future<PushToken?> token();

  /// 退出登录时撤销本机推送。当前服务端没有删除端点，未接线时明确抛错。
  Future<void> revoke();
}

enum AppLifecycleSignal { resumed, inactive, paused, detached }

abstract class LifecyclePort {
  Stream<AppLifecycleSignal> get signals;

  AppLifecycleSignal get current;
}
