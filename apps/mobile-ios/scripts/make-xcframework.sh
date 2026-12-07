#!/usr/bin/env bash
# 把 build-rust.sh 产出的 device/simulator 静态库打包成 wxlike_ffi.xcframework。
#
#   apps/mobile-ios/scripts/make-xcframework.sh [debug|release]
#
# 前置：
#   - macOS + xcodebuild（缺则明确失败，不伪造 .xcframework 目录结构）
#   - 已运行 build-rust.sh，两个切片的 libwxlike_ffi.a 存在
#   - 已运行 crates/ffi/regenerate.sh，crates/ffi/generated/swift/wxlike_ffiFFI.h
#     与 wxlike_ffiFFI.modulemap 存在（作为 xcframework 的 Headers）
#
# 产物：apps/mobile-ios/Frameworks/wxlike_ffi.xcframework
# 该目录被 .gitignore 忽略，不提交、不伪造。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
cd "$REPO_ROOT"

PROFILE="${1:-release}"
case "$PROFILE" in
  debug|release) ;;
  *) echo "用法：$0 [debug|release]" >&2; exit 2 ;;
esac

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "✗ xcodebuild -create-xcframework 只能在 macOS 上运行；当前主机：$(uname -s)" >&2
  echo "  本脚本不会在 Linux 上创建假的 .xcframework。" >&2
  exit 1
fi

if ! command -v xcodebuild >/dev/null 2>&1; then
  echo "✗ 缺少 xcodebuild：请安装 Xcode 并执行 sudo xcode-select -s /Applications/Xcode.app" >&2
  exit 1
fi

DEVICE_A="target/aarch64-apple-ios/$PROFILE/libwxlike_ffi.a"
SIM_A="target/aarch64-apple-ios-sim/$PROFILE/libwxlike_ffi.a"
SWIFT_GEN_DIR="crates/ffi/generated/swift"
HEADER="$SWIFT_GEN_DIR/wxlike_ffiFFI.h"
MODULEMAP="$SWIFT_GEN_DIR/wxlike_ffiFFI.modulemap"

missing=()
[[ -f "$DEVICE_A" ]] || missing+=("$DEVICE_A（先运行 build-rust.sh $PROFILE）")
[[ -f "$SIM_A" ]]    || missing+=("$SIM_A（先运行 build-rust.sh $PROFILE）")
[[ -f "$HEADER" ]]   || missing+=("$HEADER（先运行 bash crates/ffi/regenerate.sh）")
[[ -f "$MODULEMAP" ]] || missing+=("$MODULEMAP（先运行 bash crates/ffi/regenerate.sh）")

if [[ ${#missing[@]} -gt 0 ]]; then
  echo "✗ 打包前置缺失：" >&2
  for m in "${missing[@]}"; do echo "  - $m" >&2; done
  exit 1
fi

OUT_DIR="apps/mobile-ios/Frameworks"
OUT_XCF="$OUT_DIR/wxlike_ffi.xcframework"
mkdir -p "$OUT_DIR"

# 旧产物先清掉，避免 xcodebuild 报“已存在”；只删本脚本生成的目录。
if [[ -d "$OUT_XCF" ]]; then
  rm -rf "$OUT_XCF"
fi

echo "==> xcodebuild -create-xcframework -> $OUT_XCF"
xcodebuild -create-xcframework \
  -library "$DEVICE_A" -headers "$SWIFT_GEN_DIR" \
  -library "$SIM_A"    -headers "$SWIFT_GEN_DIR" \
  -output "$OUT_XCF"

if [[ ! -d "$OUT_XCF" ]]; then
  echo "✗ xcodebuild 未产出 $OUT_XCF" >&2
  exit 1
fi

echo "==> 完成：$OUT_XCF"
echo "下一步：cd apps/mobile-ios && xcodegen generate && open WxlikeMobile.xcodeproj"
echo "注意：wxlike_ffi.swift 由 XcodeGen 加入 app target 编译；C 模块 wxlike_ffiFFI 由本 xcframework 的 Headers 提供。"
