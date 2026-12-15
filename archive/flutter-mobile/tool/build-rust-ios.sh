#!/usr/bin/env bash
# 把 crates/ffi 交叉编译为 iOS 产物（静态库 / XCFramework）。
#
#   apps/mobile/tool/build-rust-ios.sh [debug|release]
#
# 【未验证】本脚本只能在 macOS + Xcode + Rust iOS targets 上运行；审计主机是
# Linux，从未执行成功，也不会在 Linux 上伪造 .a/.xcframework/IPA。
#
# 前置：
#   rustup target add aarch64-apple-ios aarch64-apple-ios-sim
#   xcode-select --install   # 提供 xcodebuild 与 iOS SDK
#
# 已知 core 侧缺口（本任务不改 crates/ffi）：
#   crates/ffi/Cargo.toml 的 crate-type 需包含 staticlib 才能产出 .a；
#   若只有 cdylib/rlib，下面的 XCFramework 打包会明确失败并提示，不会假装成功。
set -euo pipefail

cd "$(dirname "$0")/../.."   # 仓库根

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "iOS 交叉编译只能在 macOS 上进行（需要 Xcode/iOS SDK）；当前主机：$(uname -s)" >&2
  echo "本脚本不会在非 macOS 上产出任何 .a/.xcframework，也不生成 IPA。" >&2
  exit 1
fi

PROFILE="${1:-release}"
case "$PROFILE" in debug|release) ;; *) echo "用法：$0 [debug|release]" >&2; exit 2;; esac

for tool in cargo xcodebuild; do
  command -v "$tool" >/dev/null 2>&1 || { echo "缺依赖：$tool" >&2; exit 1; }
done

TARGETS=(aarch64-apple-ios aarch64-apple-ios-sim)
for t in "${TARGETS[@]}"; do
  if ! rustup target list --installed 2>/dev/null | grep -qx "$t"; then
    echo "缺 rust target：$t —— rustup target add $t" >&2
    exit 1
  fi
done

CARGO_FLAGS=()
[[ "$PROFILE" == "release" ]] && CARGO_FLAGS+=(--release)
OUT_DIR="apps/mobile/ios/Frameworks"
mkdir -p "$OUT_DIR"

echo "==> cargo build wxlike-ffi for iOS ($PROFILE)"
for t in "${TARGETS[@]}"; do
  cargo build -p wxlike-ffi --target "$t" "${CARGO_FLAGS[@]}"
done

DEVICE_A="target/aarch64-apple-ios/$PROFILE/libwxlike_ffi.a"
SIM_A="target/aarch64-apple-ios-sim/$PROFILE/libwxlike_ffi.a"

if [[ ! -f "$DEVICE_A" || ! -f "$SIM_A" ]]; then
  echo "!! 未找到静态库：$DEVICE_A / $SIM_A" >&2
  echo "   请确认 crates/ffi/Cargo.toml 的 crate-type 含 \"staticlib\"（当前任务只读 crates/ffi，未修改）。" >&2
  echo "   cdylib 产物不能直接用于 iOS App 链接；本脚本不伪造 XCFramework。" >&2
  exit 1
fi

echo "==> 打包 XCFramework"
xcodebuild -create-xcframework \
  -library "$DEVICE_A" \
  -library "$SIM_A" \
  -output "$OUT_DIR/WxlikeFFI.xcframework"

echo "完成：$OUT_DIR/WxlikeFFI.xcframework"
echo "下一步：在 Xcode 把该 XCFramework 加入 Runner target，并在 Bridging Header 导入生成的 Swift/ObjC 头。"
