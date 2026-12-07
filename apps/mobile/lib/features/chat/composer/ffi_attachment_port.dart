/// 图片/语音附件与媒体读取的 **mobile 侧适配层**。
///
/// 分层边界（见 `desktop-bridge-contract.md` 第七节 MOBILE 所有权）：
/// - 业务网络/存储必须走共享 Rust core（`crates/ffi` 的 `WxlikeClient`），
///   本文件**不直接拼 HTTP、不自己写库**。
/// - 第二轮已在 `crates/ffi` 补齐导出：`media_upload_begin/complete`、
///   `send_image`（kind:"image"+media_id）、`media_blob_get`，以及短信
///   `identity_login_challenge/verify/resend`。
/// - 第三轮 `media_upload_part` 已真接：`crates/client` 新增 `Http::upload_chunk`
///   （`PUT /api/v1/uploads/{id}/chunks?offset=N`），`send_image` 并入文本同一条
///   outbox 持久化队列（kind=image，重试复用同一幂等键）。
/// - 本文件的 [FfiMediaCoreGateway] 是默认网关，经 `WxlikeService` 调真实 FFI；
///   UI/输入器只依赖 [AttachmentPort] / [MediaViewPort]，控制器与页面不感知 FFI。
///
/// 诚实口径（硬性）：
/// * 分片上传未闭环时，[FfiAttachmentPort.upload] **绝不伪造 `mediaId`**，
///   而是抛带精确缺失符号的 [G12Failure]，输入器进入"上传失败"态并可重试；
/// * 收到的图片消息经 `media.blob.get` 取字节；取失败时时间线只渲染失败态，
///   不拿假 URL 或本地占位图冒充服务端图片；
/// * 这不是"mock 成功"，而是"上游 FFI/平台通道未闭环"的显式阻塞。
library;

import 'dart:typed_data';

import '../../../shell/contracts.dart';
import '../../../src/service.dart';
import '../../../platform/platform_ports.dart';
import '../../../platform/media_byte_loader.dart';
import 'composer_ports.dart';

/// 从共享 Rust core 取到的媒体字节（`media.blob.get` 的 mobile 侧视图模型）。
class MediaBlob {
  const MediaBlob({
    required this.mediaId,
    required this.mimeType,
    required this.size,
    required this.bytes,
  });

  final String mediaId;
  final String mimeType;
  final int size;
  final Uint8List bytes;
}

/// 已接收图片消息的读取端口（时间线图片气泡用）。
abstract class MediaViewPort {
  /// 按 `media_id` 拉取媒体字节。核心未导出时抛 [G12Failure]，不得返回假图。
  Future<MediaBlob> fetchImage(String mediaId);
}

/// 媒体核心网关：把"上传/发送/播放/读取"四个动作收敛到一个接缝。
///
/// 默认实现 [UnavailableMediaCoreGateway] 明确报缺；Rust core 补齐后，
/// 在 `apps/mobile` 侧新增一个 `FfiMediaCoreGateway implements MediaCoreGateway`
/// （经 `WxlikeService` 调新 FFI 方法）并在组合根注入即可。
abstract class MediaCoreGateway {
  Future<UploadedMedia> upload(
    CapturedMedia media, {
    required String idempotencyKey,
  });

  Future<SendOutcome> sendMedia(
    String conv,
    UploadedMedia media, {
    required String idempotencyKey,
  });

  Future<SendOutcome> sendVoice(
    String conv,
    UploadedMedia media, {
    required int durationMs,
    required String idempotencyKey,
  });

  Future<void> playVoice(String mediaId);

  Future<MediaBlob> fetchImage(String mediaId);
}

/// 核心未导出媒体 FFI 时的默认网关：每个方法都抛**可定位的**阻塞错误。
///
/// 错误码固定 `MEDIA_CORE_NOT_EXPORTED`（`unavailable`，非瞬时网络错误，
/// 重试不会在核心补齐前成功）；message 里写清缺哪个 Rust 符号、补在哪一层。
class UnavailableMediaCoreGateway implements MediaCoreGateway {
  const UnavailableMediaCoreGateway({this.serverBase, this.serverBaseProvider});

  /// 当前服务器基址，仅用于错误上下文（不参与任何网络请求）。
  final String? serverBase;

  /// 懒解析服务器基址：组合根构造本对象时 FFI 客户端可能还没打开，
  /// 不能在构造期同步读 session。
  final String? Function()? serverBaseProvider;

  Never _missing(String missingSymbol, String hint) {
    final base = serverBase ?? serverBaseProvider?.call();
    throw G12Failure(
      G12FailureKind.unavailable,
      'MEDIA_CORE_NOT_EXPORTED',
      '共享 Rust core（wxlike-ffi 985d08d）尚未导出 $missingSymbol；'
          '$hint。当前不会伪造 media_id 或图片内容。'
          '${base == null || base.isEmpty ? '' : '（服务器：$base）'}',
    );
  }

  @override
  Future<UploadedMedia> upload(
    CapturedMedia media, {
    required String idempotencyKey,
  }) async =>
      _missing(
        'media.upload.begin/part/complete（WxlikeClient 无 upload 方法）',
        '需在 crates/ffi 增加媒体上传绑定后由 mobile 适配层接通',
      );

  @override
  Future<SendOutcome> sendMedia(
    String conv,
    UploadedMedia media, {
    required String idempotencyKey,
  }) async =>
      _missing(
        'messaging.send(kind:"image")（WxlikeClient 仅有 send_text）',
        '需先有真实 media_id，再经核心发送图片消息',
      );

  @override
  Future<SendOutcome> sendVoice(
    String conv,
    UploadedMedia media, {
    required int durationMs,
    required String idempotencyKey,
  }) async =>
      _missing(
        'messaging.send(kind:"voice")',
        '语音消息发送需核心导出后接通',
      );

  @override
  Future<void> playVoice(String mediaId) async => _missing(
        'media.blob.get（语音播放）',
        '需核心导出媒体读取绑定',
      );

  @override
  Future<MediaBlob> fetchImage(String mediaId) async => _missing(
        'media.blob.get（图片下载）',
        '需核心导出媒体读取绑定后才能渲染远端图片',
      );
}

/// 真实 FFI 媒体网关：把上传/发送/读取接到 `WxlikeService` 的 FFI 方法。
///
/// 已接通（代码层）：
/// * `upload`：`mediaUploadBegin`（真实建会话）→ 按 `session.partSize` 顺序分片调
///   `mediaUploadPart`（真实 `PUT /chunks?offset=`）→ `mediaUploadComplete`，
///   取回包 `media_id`（服务端 `object_id`，内容寻址 sha256）；
/// * `sendMedia` → `sendImage`：图片并入文本同一条 outbox 持久化队列，
///   离线/失败可重试、重启恢复，重试复用同一幂等键；
/// * `fetchImage` → `mediaBlobGet`（`media.blob.get`，真实取字节）。
///
/// 字节来源（第四轮接通）：[PlatformMediaByteLoader] 优先在 Dart 侧读文件字节并算
/// SHA-256（`crypto`）；`content://` 走原生 `media.readBytes` 通道回传 base64+摘要。
/// 拿不到真实字节时加载器抛明确 [G12Failure]，网关不发空会话、不伪造 media_id。
///
/// 续传（第五轮）：`upload` 前先用 `mediaUploadStatus`（`GET /api/v1/uploads/{id}`）
/// 查状态——`complete` 且带 `object_id` 时直接复用该对象；未完成且 `offset>0` 从该偏移
/// 续传；会话 404 或 offset=0 时回退全新 begin。进程内按 `idempotencyKey` 缓存 upload_id；
/// 应用重启后的 upload_id 持久化需 FFI KV 或输入器落盘（本轮剩余缺口，不伪造跨重启进度）。
///
/// 仍诚实失败（不伪造）：
/// * `content://` 字节通道的 Kotlin 实现需真机构建验证（本机无 Android SDK/NDK）；
/// * 语音发送/播放本轮无 FFI 导出，继续明确报缺。
class FfiMediaCoreGateway implements MediaCoreGateway {
  FfiMediaCoreGateway(this._service, {MediaByteLoader? byteLoader})
      : _byteLoader = byteLoader ?? PlatformMediaByteLoader();

  final WxlikeService _service;
  final MediaByteLoader _byteLoader;

  /// 服务端未回传 chunk_size 时的兜底分片大小（与媒体服务默认 8 MiB 对齐）。
  static const int _fallbackChunkSize = 8 * 1024 * 1024;

  /// 同一 offset 分片瞬时失败（网络/5xx）的最大重试次数；4xx 终态错误不重试。
  static const int _maxPartRetries = 3;

  /// 进程内「幂等键 → 最近 upload_id」续传索引：同一进程内重试同一图片时先查状态。
  /// 应用重启后该索引清空；跨重启续传需调用方显式传 `resumeUploadId` 或 FFI KV 持久化。
  final Map<String, String> _resumeUploadIds = <String, String>{};

  @override
  Future<UploadedMedia> upload(
    CapturedMedia media, {
    required String idempotencyKey,
    String? resumeUploadId,
  }) async {
    final name = media.name.isEmpty ? 'image' : media.name;
    final fallbackMime = media.mimeType.isEmpty ? 'image/jpeg' : media.mimeType;

    // 1. 解析真实字节 + 整文件摘要（Dart 文件读取 / 原生 content:// 通道）。
    //    拿不到就由 loader 抛明确失败，绝不发空会话或伪造摘要。
    final loaded = await _byteLoader.load(media);
    final data = loaded.bytes;
    final digest = loaded.sha256;
    final mime = loaded.mimeType.isNotEmpty ? loaded.mimeType : fallbackMime;

    // 2. 决定 upload_id 与起始 offset：显式 resumeUploadId 优先，其次进程内索引。
    final explicitId = resumeUploadId?.trim();
    final candidateId = (explicitId != null && explicitId.isNotEmpty)
        ? explicitId
        : _resumeUploadIds[idempotencyKey];

    String uploadId;
    var startOffset = 0;
    var chunkSize = _fallbackChunkSize;
    var resumed = false;

    if (candidateId != null && candidateId.isNotEmpty) {
      final decision = await _tryResume(candidateId, data.length);
      if (decision != null) {
        // 2a. 服务端已完成且带 object_id：直接复用，不再重传/complete。
        if (decision.reusedObjectId != null) {
          _resumeUploadIds.remove(idempotencyKey);
          return UploadedMedia(
            mediaId: decision.reusedObjectId!,
            kind: MediaKind.image,
            width: 0,
            height: 0,
            durationMs: 0,
          );
        }
        // 2b. 未完成且 offset>0：从中断偏移续传，复用同一 upload_id。
        uploadId = decision.uploadId;
        startOffset = decision.startOffset;
        chunkSize = decision.chunkSize;
        resumed = true;
      }
    }

    if (!resumed) {
      // 2c. 无候选 / 会话 404 / offset=0：真实新建会话（media.upload.start）。
      //     purpose 传移动端语义别名，Rust 侧归一到服务端合法的 attachment。
      final session = await _service.mediaUploadBegin(
        'chat-image',
        name,
        data.length,
        mime,
        digest,
      );
      uploadId = session.uploadId;
      chunkSize = session.partSize > 0 ? session.partSize : _fallbackChunkSize;
    }
    // 记录进程内索引，供同一 idempotencyKey 的下一次重试续传。
    _resumeUploadIds[idempotencyKey] = uploadId;

    // 3. 从 startOffset 按服务端 chunk_size 顺序分片：PUT /api/v1/uploads/{id}/chunks?offset=N。
    //    以服务端确认的 ack.offset 推进；同一 offset 的瞬时失败有限重试
    //    （服务端对同 offset 同摘要的重放幂等），4xx 终态错误立即抛出。
    var offset = startOffset;
    var attempts = 0;
    while (offset < data.length) {
      final end = (offset + chunkSize).clamp(0, data.length).toInt();
      final chunk = Uint8List.sublistView(data, offset, end);
      try {
        final ack = await _service.mediaUploadPart(
          uploadId,
          offset,
          chunk,
          '', // 分片摘要可选：服务端缺省时自行计算本片 sha256
        );
        offset = ack.offset > offset ? ack.offset : end;
        attempts = 0;
        if (ack.complete) {
          break;
        }
      } catch (error) {
        if (_isTerminalPartError(error) || attempts >= _maxPartRetries) {
          rethrow;
        }
        attempts += 1;
        await Future<void>.delayed(Duration(milliseconds: 200 * attempts));
        // 不推进 offset：下一轮重发同一分片（服务端幂等重放）。
      }
    }

    // 4. complete → object_id（内容寻址 sha256），它就是后续 sendImage 的 media_id。
    final result = await _service.mediaUploadComplete(uploadId, digest);
    final mediaId = result.mediaId;
    if (mediaId.isEmpty) {
      throw G12Failure(
        G12FailureKind.unavailable,
        'MEDIA_COMPLETE_NO_ID',
        '上传会话 $uploadId 已 complete，但响应未带回 media_id/object_id；'
            '不能用 upload_id 冒充 media_id 去发送。原始回包：${result.rawJson}',
        retryable: true,
      );
    }
    _resumeUploadIds.remove(idempotencyKey);
    return UploadedMedia(
      mediaId: mediaId,
      kind: MediaKind.image,
      width: 0,
      height: 0,
      durationMs: 0,
    );
  }

  /// 查服务端上传状态并决定续传动作。
  ///
  /// 返回 `null` 表示应回退全新 begin（会话 404、状态接口不可用、或 offset=0 无已收字节、
  /// 或服务端 offset 超过本地文件长度的不一致场景）；其余错误（网络/401/403/5xx）**直接上抛**，
  /// 不静默重开一个新会话，避免重复上传与掩盖鉴权/网络故障。
  Future<_ResumeDecision?> _tryResume(String uploadId, int dataLength) async {
    try {
      final status = await _service.mediaUploadStatus(uploadId);
      if (status.complete && status.objectId.isNotEmpty) {
        return _ResumeDecision(
          uploadId: uploadId,
          startOffset: dataLength,
          chunkSize: _fallbackChunkSize,
          reusedObjectId: status.objectId,
        );
      }
      if (!status.complete && status.offset > 0 && status.offset <= dataLength) {
        return _ResumeDecision(
          uploadId: status.uploadId.isNotEmpty ? status.uploadId : uploadId,
          startOffset: status.offset,
          chunkSize: status.chunkSize > 0 ? status.chunkSize : _fallbackChunkSize,
        );
      }
      // offset=0（无已收字节）或 offset 越界（本地文件与服务端会话不一致）：重新 begin。
      return null;
    } catch (error) {
      final text = error.toString();
      if (text.contains('(404)') || text.contains('NotImplemented')) {
        return null; // 会话不存在 / 旧绑定无状态接口：回退新建，真实重传。
      }
      rethrow;
    }
  }

  /// 400/401/403/404/409/413 与 FFI 明确终态异常不重试（重试也不会成功）。
  bool _isTerminalPartError(Object error) {
    final text = error.toString();
    if (RegExp(r'\((400|401|403|404|409|413)\)').hasMatch(text)) {
      return true;
    }
    return text.contains('Unauthorized') ||
        text.contains('Permission') ||
        text.contains('Invalid') ||
        text.contains('NotImplemented');
  }

  @override
  Future<SendOutcome> sendMedia(
    String conv,
    UploadedMedia media, {
    required String idempotencyKey,
  }) {
    // media_id 非空已由 FfiAttachmentPort.sendMedia 校验；Rust 侧把图片并入 outbox
    // 持久化队列（kind=image），失败退避/重启补发，重试复用同一幂等键。
    return _service.sendImage(conv, media.mediaId, '', idempotencyKey);
  }

  @override
  Future<SendOutcome> sendVoice(
    String conv,
    UploadedMedia media, {
    required int durationMs,
    required String idempotencyKey,
  }) async {
    throw const G12Failure(
      G12FailureKind.unavailable,
      'VOICE_MEDIA_NOT_EXPORTED',
      '语音消息发送尚未在共享 core 导出（无 media.voice 发送方法），不伪造发送结果。',
    );
  }

  @override
  Future<void> playVoice(String mediaId) async {
    throw const G12Failure(
      G12FailureKind.unavailable,
      'VOICE_MEDIA_NOT_EXPORTED',
      '语音播放尚未在共享 core 导出，不使用本地占位音频冒充服务端语音。',
    );
  }

  @override
  Future<MediaBlob> fetchImage(String mediaId) async {
    final blob = await _service.mediaBlobGet(mediaId, false);
    return MediaBlob(
      mediaId: blob.mediaId,
      mimeType: blob.mime,
      size: blob.size,
      bytes: blob.bytes,
    );
  }
}

/// 续传决策（仅网关内部使用）。
///
/// * [reusedObjectId] 非空：服务端已完成，直接复用该对象，不再上传；
/// * 否则用 [uploadId] 从 [startOffset] 续传，分片大小取 [chunkSize]。
class _ResumeDecision {
  const _ResumeDecision({
    required this.uploadId,
    required this.startOffset,
    required this.chunkSize,
    this.reusedObjectId,
  });

  final String uploadId;
  final int startOffset;
  final int chunkSize;
  final String? reusedObjectId;
}

/// 组合根注入的真实 [AttachmentPort] + [MediaViewPort] 实现。
///
/// 它本身不实现协议，只做：
/// 1. 入参校验（空 ref / 空 media_id 直接 `invalidArgument`，不进网络）；
/// 2. 把动作委托给 [MediaCoreGateway]（默认是真实 FFI 网关 [FfiMediaCoreGateway]，
///    未闭环的分片/语音段由网关抛可定位失败，保留输入器失败态与重试）；
/// 3. 把任意异常统一成 [G12Failure]，控制器只认这一种异常。
///
/// 组合根（`lib/main.dart`）持有一个实例并同时传给 `WxlikeMobileApp` 的
/// `attachments` 与 `mediaView`，保证输入器与时间线用的是同一条媒体通路。
class FfiAttachmentPort implements AttachmentPort, MediaViewPort {
  FfiAttachmentPort(
    WxlikeService service, {
    MediaCoreGateway? gateway,
  }) : _gateway = gateway ?? FfiMediaCoreGateway(service);

  final MediaCoreGateway _gateway;

  @override
  Future<UploadedMedia> upload(
    CapturedMedia media, {
    required String idempotencyKey,
    String? resumeUploadId,
  }) async {
    if (media.ref.trim().isEmpty) {
      throw const G12Failure(
        G12FailureKind.invalidArgument,
        'MEDIA_REF_EMPTY',
        '没有可上传的本地媒体引用（选图/拍照被取消或宿主未返回 ref）',
      );
    }
    if (idempotencyKey.trim().isEmpty) {
      throw const G12Failure(
        G12FailureKind.invalidArgument,
        'IDEMPOTENCY_KEY_MISSING',
        '媒体上传缺少幂等键',
      );
    }
    try {
      return await _gateway.upload(
        media,
        idempotencyKey: idempotencyKey,
        resumeUploadId: resumeUploadId,
      );
    } on G12Failure {
      rethrow;
    } catch (error) {
      throw asG12Failure(error, operation: '上传媒体');
    }
  }

  @override
  Future<SendOutcome> sendMedia(
    String conv,
    UploadedMedia media, {
    required String idempotencyKey,
  }) async {
    if (conv.trim().isEmpty) {
      throw const G12Failure(
        G12FailureKind.invalidArgument,
        'CONV_EMPTY',
        '发送图片缺少会话 id',
      );
    }
    // 没有真实 media_id 绝不允许发送：那等于把"没上传"伪装成"已发送"。
    if (media.mediaId.trim().isEmpty) {
      throw const G12Failure(
        G12FailureKind.invalidArgument,
        'MEDIA_ID_EMPTY',
        '媒体尚未上传成功（缺少 media_id），不能发送图片消息',
      );
    }
    try {
      return await _gateway.sendMedia(conv, media, idempotencyKey: idempotencyKey);
    } on G12Failure {
      rethrow;
    } catch (error) {
      throw asG12Failure(error, operation: '发送图片消息');
    }
  }

  @override
  Future<SendOutcome> sendVoice(
    String conv,
    UploadedMedia media, {
    required int durationMs,
    required String idempotencyKey,
  }) async {
    if (conv.trim().isEmpty || media.mediaId.trim().isEmpty) {
      throw const G12Failure(
        G12FailureKind.invalidArgument,
        'VOICE_MEDIA_INCOMPLETE',
        '语音发送缺少会话或已上传媒体',
      );
    }
    try {
      return await _gateway.sendVoice(
        conv,
        media,
        durationMs: durationMs,
        idempotencyKey: idempotencyKey,
      );
    } on G12Failure {
      rethrow;
    } catch (error) {
      throw asG12Failure(error, operation: '发送语音消息');
    }
  }

  @override
  Future<void> playVoice(String mediaId) async {
    if (mediaId.trim().isEmpty) {
      throw const G12Failure(
        G12FailureKind.invalidArgument,
        'MEDIA_ID_EMPTY',
        '语音消息缺少 media_id',
      );
    }
    try {
      await _gateway.playVoice(mediaId);
    } on G12Failure {
      rethrow;
    } catch (error) {
      throw asG12Failure(error, operation: '播放语音');
    }
  }

  @override
  Future<MediaBlob> fetchImage(String mediaId) async {
    if (mediaId.trim().isEmpty) {
      throw const G12Failure(
        G12FailureKind.invalidArgument,
        'MEDIA_ID_EMPTY',
        '图片消息缺少 media_id',
      );
    }
    try {
      return await _gateway.fetchImage(mediaId);
    } on G12Failure {
      rethrow;
    } catch (error) {
      throw asG12Failure(error, operation: '读取图片');
    }
  }
}

/// 时间线默认的媒体读取端口：核心未接线时明确失败（不渲染假图）。
class UnavailableMediaViewPort implements MediaViewPort {
  const UnavailableMediaViewPort();

  @override
  Future<MediaBlob> fetchImage(String mediaId) =>
      const UnavailableMediaCoreGateway().fetchImage(mediaId);
}
