# 移动端发布支持状态

状态：**不受支持（unsupported）**，自 2026-12-01 起以此文件为准。

## 结论

- 当前没有受支持的 Android/iOS 生产构建，也不产出 APK/AAB/IPA 发布物。
- 已退役的 Flutter 参考壳现归档于 **`archive/flutter-mobile/`**（原 `apps/mobile/`，已整体 `git mv`），
  它不是 native parity 证据，也不是可交付的移动客户端；现行 Android 原生壳为 **`apps/mobile-android`**
  （Kotlin/Gradle，经 `uniffi.wxlike_ffi.*` 消费 UniFFI 绑定，`.github/workflows/mobile-apk.yml` 构建 debug APK）。
- 原生 iOS 壳 **`apps/mobile-ios`** 目前仅有 Swift 源码 + `project.yml` 脚手架（**无 `.xcodeproj`、从未编译/签名/出 IPA**，
  见 `apps/mobile-ios/NOT_BUILT.md`）；Android 壳虽已存在并能出 debug 包，但按本文件政策仍**未达 supported 生产发布标准**
  （无真机推送/重连/升级证据与签名证书指纹闭环），不构成受支持的 APK/AAB/IPA 发布物。
- `flutter`、`android`、`ios`、`android-release`、`ios-release` 均登记在
  `ci/jobs/policy/disabled-jobs.json`，release manifest 不会把它们算作已发布目标。

机器可读状态见 `ci/jobs/policy/mobile-support.json`；缺口登记见
`ci/jobs/policy/known-gaps.json` 的 `MOBILE-NATIVE-SHELLS` 与
`DART-BINDGEN-RETIRED`。

## 为什么退役

第三方 `uniffi-bindgen-dart 0.2.0` 无法为 EventSink 回调接口生成可编译的 Dart
绑定（把回调对象当 int）。ADR-29 D1「−Dart」因此暂停 Flutter 构建，改走官方
Kotlin/Swift 后端；在原生壳、真机推送/重连证据和签名证书指纹齐备之前，移动端
不会回到 supported 列表。

## 重新支持的条件

1. 原生 iOS（XCFramework + Swift 壳）和 Android（Kotlin + cargo-ndk）壳消费共享
   Rust 核心，并在 macOS/Android runner 上构建通过；
2. 记录真机冷启动、推送、重连和升级证据；
3. release manifest 为每个移动 artifact 绑定测试证据与证书指纹（`supported_targets`
   只列真正发布的移动目标；退役作业只留在 `retired_targets`）；
4. 从 `disabled-jobs.json` 删除对应条目，并把本文件状态改为 supported。

在上述条件全部满足前，`main` 上的任何 Flutter/移动构建都只能视为本地实验，
不得写成发布证据，也不得用于关闭 `MOBILE-NATIVE-SHELLS`。
