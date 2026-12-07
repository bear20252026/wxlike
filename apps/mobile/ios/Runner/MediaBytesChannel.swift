import Flutter
import UIKit
import CryptoKit
import UniformTypeIdentifiers

/// iOS 端 `media.readBytes` 平台通道，线协议与 Android `MainActivity.readMediaBytes`
/// 逐条对齐：
///
/// 入参：`{ "ref": String }`（PHPicker / UIDocumentPicker 回传的 `file://` URL 字符串）。
/// 成功回：`{ "data_b64": String, "sha256": String, "mime_type": String, "size": Int64 }`。
/// 失败走 `FlutterError(code:message:details:)`，错误码与 Android / Dart 映射一致：
/// - `INVALID_ARGUMENT`：ref 为空 / 无法解析；
/// - `MEDIA_BYTES_PERMISSION_DENIED`：安全域访问或文件读取被拒；
/// - `MEDIA_BYTES_URI_INVALID`：非 file://、文件不存在、URL 失效；
/// - `MEDIA_BYTES_TOO_LARGE`：超过 `maxBytes`（100 MiB）；
/// - `MEDIA_BYTES_EMPTY`：读到 0 字节；
/// - `MEDIA_BYTES_READ_FAILED`：其它读取失败。
///
/// 诚实标注 **NOT_BUILT**：本仓库在 Linux 云主机上没有 Xcode，从未编译此文件，
/// 也不产出 IPA；这里只做到接口层与线协议对齐。真机需在 macOS + Xcode 构建验证，
/// 并确认 PHPicker/UIDocumentPicker 回传 URL 的安全域访问（start/stopAccessingSecurityScopedResource）。
///
/// 说明：PHPicker 选图默认不要求相册权限（系统选择器在进程外运行）；UIDocumentPicker
/// 走安全域 URL，也不需要 `NSPhotoLibraryUsageDescription`。因此 Info.plist 无需为
/// 本通道新增相册用途描述；若未来改用 `PHAsset` 直接读相册，才需要补该键。
enum MediaBytesChannel {
    static let channelName = "wxlike/platform"
    static let maxBytes: Int64 = 100 * 1024 * 1024 // 100 MiB，与 Android MAX_MEDIA_BYTES 一致

    /// 在 AppDelegate.didFinishLaunching 中用 `controller.binaryMessenger` 注册。
    static func register(with messenger: FlutterBinaryMessenger) {
        let channel = FlutterMethodChannel(name: channelName, binaryMessenger: messenger)
        channel.setMethodCallHandler { call, result in
            guard call.method == "media.readBytes" else {
                result(FlutterMethodNotImplemented)
                return
            }
            guard let args = call.arguments as? [String: Any],
                  let ref = args["ref"] as? String,
                  !ref.isEmpty else {
                result(FlutterError(
                    code: "INVALID_ARGUMENT",
                    message: "media.readBytes 需要非空 ref",
                    details: nil,
                ))
                return
            }
            do {
                let payload = try readBytes(ref: ref)
                result(payload)
            } catch let error as MediaBytesError {
                result(FlutterError(code: error.code, message: error.message, details: nil))
            } catch {
                result(FlutterError(
                    code: "MEDIA_BYTES_READ_FAILED",
                    message: "读取媒体字节失败: \(error.localizedDescription)",
                    details: nil,
                ))
            }
        }
    }

    private static func readBytes(ref: String) throws -> [String: Any] {
        guard let url = URL(string: ref) else {
            throw MediaBytesError(code: "MEDIA_BYTES_URI_INVALID", message: "无法解析 ref: \(ref)")
        }

        // PHPicker / UIDocumentPicker 回传的是安全域 URL；非安全域 URL 调用返回 false。
        let didStartScoped = url.startAccessingSecurityScopedResource()
        defer {
            if didStartScoped {
                url.stopAccessingSecurityScopedResource()
            }
        }

        guard url.isFileURL else {
            // iOS 没有与 Android content:// 对应的统一读取入口；明确报 URI 失效，不伪造字节。
            throw MediaBytesError(
                code: "MEDIA_BYTES_URI_INVALID",
                message: "iOS 仅支持 file:// 引用（PHPicker/UIDocumentPicker 回传 URL）: \(ref)",
            )
        }

        let fileManager = FileManager.default
        guard fileManager.fileExists(atPath: url.path) else {
            throw MediaBytesError(code: "MEDIA_BYTES_URI_INVALID", message: "文件不存在: \(url.path)")
        }

        // 先查声明大小，超限在全量读入前拒绝。
        if let values = try? url.resourceValues(forKeys: [.fileSizeKey]),
           let size = values.fileSize,
           Int64(size) > maxBytes {
            throw MediaBytesError(
                code: "MEDIA_BYTES_TOO_LARGE",
                message: "文件 \(size) 字节超过上限 \(maxBytes)",
            )
        }

        let data: Data
        do {
            data = try Data(contentsOf: url, options: [.mappedIfSafe])
        } catch let error as NSError {
            if error.domain == NSCocoaErrorDomain,
               error.code == NSFileReadNoPermissionError {
                throw MediaBytesError(
                    code: "MEDIA_BYTES_PERMISSION_DENIED",
                    message: "读取媒体被拒绝: \(error.localizedDescription)",
                )
            }
            if error.domain == NSCocoaErrorDomain,
               error.code == NSFileReadNoSuchFileError {
                throw MediaBytesError(
                    code: "MEDIA_BYTES_URI_INVALID",
                    message: "文件无法打开（可能已失效）: \(error.localizedDescription)",
                )
            }
            throw MediaBytesError(
                code: "MEDIA_BYTES_READ_FAILED",
                message: error.localizedDescription,
            )
        }

        if data.isEmpty {
            throw MediaBytesError(code: "MEDIA_BYTES_EMPTY", message: "媒体字节为空: \(ref)")
        }
        if Int64(data.count) > maxBytes {
            throw MediaBytesError(
                code: "MEDIA_BYTES_TOO_LARGE",
                message: "读取字节 \(data.count) 超过上限 \(maxBytes)",
            )
        }

        let digest = SHA256.hash(data: data)
        let sha256 = digest.map { String(format: "%02x", $0) }.joined()
        let mimeType = mimeType(for: url)

        return [
            "data_b64": data.base64EncodedString(options: []),
            "sha256": sha256,
            "mime_type": mimeType,
            "size": Int64(data.count),
        ]
    }

    private static func mimeType(for url: URL) -> String {
        if #available(iOS 14.0, *) {
            return UTType(filenameExtension: url.pathExtension)?.preferredMIMEType ?? ""
        }
        return ""
    }
}

/// 可分类的媒体读取错误；`code` 直接作为 FlutterError.code 跨通道上抛。
struct MediaBytesError: Error {
    let code: String
    let message: String
}
