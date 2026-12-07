// Runner-Bridging-Header.h
//
// 预留的 Objective-C/Swift 桥接头。
//
// 当前 Flutter 旧壳通过 Dart `dart:ffi` 加载 libwxlike_ffi，不需要这里的桥接。
// 未来原生 iOS 壳（apps/mobile-ios）或在 Runner 内直接链接 Rust XCFramework 时，
// 可在此导入 UniFFI 生成的 Swift/ObjC 头，例如：
//
//   #import "WxlikeFFI.h"
//
// 注意：`crates/ffi/regenerate.sh` 默认把 Swift 绑定输出到
// `crates/ffi/generated/swift/`（不提交），需先在 macOS 上跑
// `bash crates/ffi/regenerate.sh release` 并把产物加入 Xcode target。
#ifndef Runner_Bridging_Header_h
#define Runner_Bridging_Header_h

// #import "WxlikeFFI.h"

#endif /* Runner_Bridging_Header_h */
