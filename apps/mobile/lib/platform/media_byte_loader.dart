/// 选图/拍照字节的默认加载器：把 [CapturedMedia.ref] 解析成真实字节 + SHA-256。
///
/// 优先级（**不伪造字节**）：
/// 1. `CapturedMedia.data`/`sha256` 已由平台通道直接回传 → 直接使用；
/// 2. `ref` 是本地文件路径（Android 拍照回传的绝对路径、`file://`）→
///    Dart `File.readAsBytes()` + `package:crypto` 计算整文件 SHA-256；
/// 3. `ref` 是 `content://` 等沙箱 URI（相册选择）→ 走原生 `media.readBytes`
///    通道（[MethodChannelPlatform.readMediaBytes]，Kotlin 侧读 contentResolver
///    并回传 base64 + sha256）；
/// 4. 都拿不到 → 抛可定位的 [G12Failure]（unavailable，可重试），绝不返回空字节
///    或编造摘要让网关假装上传成功。
///
/// 真机行为需 Android/iOS 构建验证：本文件只做 Dart 侧源码级实现，无 SDK 时不声称
/// 已在设备上跑通。
library;

import 'dart:io';
import 'dart:typed_data';

import 'package:crypto/crypto.dart';

import '../shell/contracts.dart';
import 'method_channel_platform.dart';
import 'platform_ports.dart';

class PlatformMediaByteLoader implements MediaByteLoader {
  PlatformMediaByteLoader({MethodChannelPlatform? platform})
      : _platform = platform;

  final MethodChannelPlatform? _platform;

  @override
  Future<LoadedMediaBytes> load(CapturedMedia media) async {
    // 1. 平台通道已直接回传字节 + 摘要。
    final existing = media.data;
    final existingDigest = media.sha256?.trim() ?? '';
    if (existing != null && existing.isNotEmpty && existingDigest.isNotEmpty) {
      return LoadedMediaBytes(
        bytes: existing,
        sha256: existingDigest,
        mimeType: media.mimeType,
        size: existing.length,
      );
    }

    final ref = media.ref.trim();
    if (ref.isEmpty) {
      throw const G12Failure(
        G12FailureKind.invalidArgument,
        'MEDIA_REF_EMPTY',
        '媒体引用为空，无法读取字节',
      );
    }

    // 2. 本地文件路径（拍照绝对路径 / file://）。
    final path = _filesystemPath(ref);
    if (path != null) {
      final file = File(path);
      if (await file.exists()) {
        Uint8List bytes;
        try {
          bytes = await file.readAsBytes();
        } on FileSystemException catch (error) {
          // 文件存在但读取失败（权限/IO）：报具体码，不笼统归 MEDIA_BYTES_UNAVAILABLE。
          throw G12Failure(
            G12FailureKind.unavailable,
            'MEDIA_BYTES_READ_FAILED',
            '文件存在但读取失败：$path（${error.message}）',
            retryable: true,
          );
        } catch (error) {
          throw G12Failure(
            G12FailureKind.unavailable,
            'MEDIA_BYTES_READ_FAILED',
            '文件读取失败：$path（$error）',
            retryable: true,
          );
        }
        if (bytes.isEmpty) {
          throw const G12Failure(
            G12FailureKind.unavailable,
            'MEDIA_BYTES_EMPTY',
            '文件存在但字节为空',
          );
        }
        String digest;
        try {
          digest = sha256.convert(bytes).toString();
        } catch (_) {
          throw const G12Failure(
            G12FailureKind.unavailable,
            'MEDIA_DIGEST_UNAVAILABLE',
            '无法计算文件 SHA-256 摘要',
          );
        }
        return LoadedMediaBytes(
          bytes: bytes,
          sha256: digest,
          mimeType: media.mimeType,
          size: bytes.length,
        );
      }
      // 文件不存在：可能是失效引用，落到原生通道再试一次（原生会给 URI_INVALID）。
    }

    // 3. content:// 等沙箱 URI：必须经原生通道读。
    final platform = _platform;
    if (platform == null) {
      throw G12Failure(
        G12FailureKind.unavailable,
        'MEDIA_BYTES_CHANNEL_UNWIRED',
        '媒体 ref=$ref 不是本地文件路径，且未注入 MethodChannelPlatform；'
            '无法经原生 media.readBytes 读取 content:// 字节。请在组合根注入平台通道。',
        retryable: true,
      );
    }
    try {
      return await platform.readMediaBytes(ref, expectedMime: media.mimeType);
    } on G12Failure {
      rethrow;
    } catch (error) {
      throw G12Failure(
        G12FailureKind.unavailable,
        'MEDIA_BYTES_UNAVAILABLE',
        '读取媒体字节失败（ref=$ref）：$error。请确认原生 media.readBytes 已实现且已授权。',
        retryable: true,
      );
    }
  }

  /// 把 ref 归一成文件系统路径；`content://`/`http(s)://` 等返回 null（走原生通道）。
  static String? _filesystemPath(String ref) {
    if (ref.startsWith('content://') ||
        ref.startsWith('http://') ||
        ref.startsWith('https://')) {
      return null;
    }
    if (ref.startsWith('file://')) {
      return Uri.parse(ref).toFilePath();
    }
    // 裸绝对/相对路径（Android 拍照回传 /data/... 绝对路径）按文件处理。
    if (!ref.contains('://')) {
      return ref;
    }
    return null;
  }
}
