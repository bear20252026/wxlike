import Flutter
import UIKit

/// Flutter 应用入口。
///
/// 说明：当前 `apps/mobile` 是已退役的 Flutter 参考壳（见 docs/mobile-support.md
/// 与 apps/mobile/README.md 顶部）。本文件只提供 `flutter create` 标准骨架，
/// 让 iOS 目录在 macOS 上可被 `flutter build ios` 识别；**本仓库的 Linux 云主机
/// 没有 Xcode，从未编译过此文件，也不产出 IPA**。
///
/// 共享 Rust core 的 iOS 集成有两条路线，当前都未在本壳接通：
/// 1. 旧 Flutter 壳：Dart `dart:ffi` 直接加载 `libwxlike_ffi.dylib`
///    （但 Dart UniFFI 绑定因 EventSink 生成问题已退役，见 crates/ffi/regenerate.sh）；
/// 2. 原生 iOS 壳（未来 `apps/mobile-ios`，尚未落地）：消费
///    `crates/ffi/generated/swift/` 绑定 + XCFramework，经 Swift 桥接调用。
@main
@objc class AppDelegate: FlutterAppDelegate {
  override func application(
    _ application: UIApplication,
    didFinishLaunchingWithOptions launchOptions: [UIApplication.LaunchOptionsKey: Any]?
  ) -> Bool {
    GeneratedPluginRegistrant.register(with: self)
    let launched = super.application(application, didFinishLaunchingWithOptions: launchOptions)
    // media.readBytes 与 Android 同线协议（见 MediaBytesChannel.swift）。
    // NOT_BUILT：本 Linux 云主机无 Xcode，未编译；真机需 macOS 构建验证。
    if let controller = window?.rootViewController as? FlutterViewController {
      MediaBytesChannel.register(with: controller.binaryMessenger)
    }
    return launched
  }
}
