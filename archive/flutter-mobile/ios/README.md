# apps/mobile/ios —— Flutter 旧壳的 iOS 工程骨架（未在本机验证）

> 状态：**骨架 / 未编译 / 不产出 IPA**。
> 本目录是 `apps/mobile`（已退役 Flutter 参考壳，见 `docs/mobile-support.md`
> 与 `apps/mobile/README.md`）的 iOS 侧占位工程。当前审计主机是 Linux 云主机，
> **没有 macOS、Xcode、iOS SDK 与签名证书**，因此这里的 Swift/Podfile 从未被
> 编译，不能声称 `flutter build ios` 通过，也没有任何 IPA 产物。

## 目录内容

| 文件 | 作用 |
| --- | --- |
| `Podfile` | Flutter 标准 CocoaPods 模板（platform iOS 13.0），`flutter create` 后可用 |
| `Runner/Info.plist` | 权限说明（相册/相机/麦克风/位置）、深链 URL scheme `wxlike` |
| `Runner/AppDelegate.swift` | 标准 `FlutterAppDelegate` 入口，注册插件 |
| `Runner/Runner-Bridging-Header.h` | 预留 Rust FFI 桥接头（当前未启用） |
| `Flutter/README.md` | 说明 `Generated.xcconfig` 等生成物由 Flutter 生成、不提交 |
| `.gitignore` | 忽略 Pods、Generated.xcconfig、xcuserdata 等 |
| `../tool/build-rust-ios.sh` | Rust core 交叉编译 iOS 静态库/XCFramework 的脚本骨架（仅 macOS 可跑） |

## 在 macOS 上首次初始化（真实构建前置）

```bash
cd apps/mobile
flutter create --platforms=ios .      # 生成 Runner.xcodeproj、Main/Launch storyboard、Flutter/ 配置
flutter pub get
cd ios && pod install && cd ..
# 用 Xcode 打开 ios/Runner.xcworkspace，配置签名 Team 后：
flutter build ios --release           # 或 flutter run -d <iphone>
```

`flutter create` 会补齐本骨架故意不手写的 `Runner.xcodeproj/project.pbxproj`
与 storyboard（手写 pbxproj 极易损坏，故不伪造）。生成后 `Runner.xcodeproj`
应纳入版本控制（标准 Flutter 工程做法）。

## 共享 Rust core（crates/ffi）如何接入 iOS

当前 Flutter 旧壳的 Dart 侧通过 `dart:ffi` 打开 `libwxlike_ffi.so`（Android）。
iOS 上对应两条路线，**两条都尚未在本壳接通**：

1. **Dart FFI（旧壳路线，已被 ADR-29 D1 退役）**
   - 需要 `libwxlike_ffi.dylib`/framework 被嵌入 Runner；
   - 但 Dart UniFFI 绑定（`lib/src/rust/wxlike_ffi.dart`）因第三方
     `uniffi-bindgen-dart 0.2.0` 不支持 EventSink 而无法生成，`crates/ffi/regenerate.sh`
     默认不再产 Dart 绑定。此路线当前不可用。

2. **原生 Swift 壳路线（`apps/mobile-ios`，尚未落地；`docs/mobile-support.md`
   登记为 `MOBILE-NATIVE-SHELLS` 缺口）**
   - `bash crates/ffi/regenerate.sh release` 会把 Swift 绑定输出到
     `crates/ffi/generated/swift/`（不提交）；
   - 用 `tool/build-rust-ios.sh` 交叉编译 `aarch64-apple-ios` /
     `aarch64-apple-ios-sim` 产物并打 XCFramework；
   - 在 `Runner-Bridging-Header.h` 导入生成的 `WxlikeFFI.h`，由 Swift 调用。
   - 注意：`crates/ffi/Cargo.toml` 当前 `crate-type` 为 `cdylib`/`rlib`，
     产 iOS 静态库 `.a` 还需 `staticlib`（**本任务只读 `crates/ffi`，未改**）；
     `build-rust-ios.sh` 会在缺 `.a` 时明确报出这一缺口，不会伪造 XCFramework。

## 阻塞清单（在本 Linux 主机上）

- 无 macOS / Xcode / iOS SDK：无法 `pod install`、`xcodebuild`、`flutter build ios`。
- 无 Apple 开发者证书与描述文件：无法签名，更不可能产出可安装 IPA。
- Dart UniFFI 绑定生成器退役（`DART-BINDGEN-RETIRED`）：旧 Flutter 壳即使在
  macOS 上也缺 `lib/src/rust/wxlike_ffi.dart`。
- `crates/ffi` 未导出媒体上传/读取与 identity 短信 FFI（详见 `../README.md`）。

以上每一项都需要在真实 macOS/签名环境与 Rust core 侧补齐后才能解除；
本目录只保证源码骨架与配置口径一致，不代表已验证可构建。
