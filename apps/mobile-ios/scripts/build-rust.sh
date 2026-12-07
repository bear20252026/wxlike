#!/usr/bin/env bash
# 把 crates/ffi 交叉编译为 iOS 静态库（device + simulator）。
#
#   apps/mobile-ios/scripts/build-rust.sh [debug|release]
#
# 前置（缺一即打印缺项并 exit 非 0，绝不伪造 .a / .xcframework / IPA）：
#   - macOS（aarch64-apple-ios 目标需要 Apple SDK 与 ld64，Linux 无法链接）
#   - Xcode / Command Line Tools（xcodebuild、iOS SDK）
#   - rustup + target：
#       rustup target add aarch64-apple-ios aarch64-apple-ios-sim
#
# 产物（crate-type 已含 staticlib，见 crates/ffi/Cargo.toml）：
#   target/aarch64-apple-ios/<profile>/libwxlike_ffi.a
#   target/aarch64-apple-ios-sim/<profile>/libwxlike_ffi.a
# 随后由 make-xcframework.sh 打包。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
cd "$REPO_ROOT"

PROFILE="${1:-release}"
case "$PROFILE" in
  debug|release) ;;
  *) echo "用法：$0 [debug|release]" >&2; exit 2 ;;
esac

missing=()

if [[ "$(uname -s)" != "Darwin" ]]; then
  echo "✗ iOS 交叉编译只能在 macOS 上进行（需要 Xcode/iOS SDK 与 Apple 链接器）；当前主机：$(uname -s)" >&2
  echo "  本脚本不会在非 macOS 上产出任何 .a/.xcframework，也不生成 IPA。" >&2
  exit 1
fi

if ! command -v cargo >/dev/null 2>&1; then
  missing+=("cargo（安装 Rust：https://rustup.rs）")
fi
if ! command -v xcodebuild >/dev/null 2>&1; then
  missing+=("xcodebuild（安装 Xcode 并执行 sudo xcode-select -s /Applications/Xcode.app）")
fi
if ! command -v rustup >/dev/null 2>&1; then
  missing+=("rustup（用于安装 iOS targets）")
fi

if [[ ${#missing[@]} -gt 0 ]]; then
  echo "✗ 缺少构建前置：" >&2
  for m in "${missing[@]}"; do echo "  - $m" >&2; done
  exit 1
fi

TARGETS=(aarch64-apple-ios aarch64-apple-ios-sim)
for t in "${TARGETS[@]}"; do
  if ! rustup target list --installed 2>/dev/null | grep -qx "$t"; then
    echo "✗ 缺 rust target：$t" >&2
    echo "  安装：rustup target add $t" >&2
    missing+=("$t")
  fi
done
if [[ ${#missing[@]} -gt 0 ]]; then
  exit 1
fi

CARGO_FLAGS=()
if [[ "$PROFILE" == "release" ]]; then
  CARGO_FLAGS+=(--release)
fi

echo "==> cargo build -p wxlike-ffi for iOS ($PROFILE)"
for t in "${TARGETS[@]}"; do
  echo "    target=$t"
  cargo build -p wxlike-ffi --target "$t" "${CARGO_FLAGS[@]}"
done

DEVICE_A="target/aarch64-apple-ios/$PROFILE/libwxlike_ffi.a"
SIM_A="target/aarch64-apple-ios-sim/$PROFILE/libwxlike_ffi.a"
for a in "$DEVICE_A" "$SIM_A"; do
  if [[ ! -f "$a" ]]; then
    echo "✗ 未找到静态库：$a" >&2
    echo "  请确认 crates/ffi/Cargo.toml 的 crate-type 含 \"staticlib\"（当前仓库已含）。" >&2
    exit 1
  fi
done

echo "==> 完成："
echo "    $DEVICE_A"
echo "    $SIM_A"
echo "下一步：bash apps/mobile-ios/scripts/make-xcframework.sh"
