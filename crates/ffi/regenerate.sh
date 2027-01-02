#!/usr/bin/env bash
# 重新生成移动端绑定。
#
#   crates/ffi/regenerate.sh [release|debug]
#
# 产出两处（原生移动端，ADR-29 D1；Dart/Flutter 链路已彻底删除）：
#   crates/ffi/generated/kotlin/  —— Android Kotlin（不提交，.gitignore）
#   crates/ffi/generated/swift/   —— iOS Swift（不提交，.gitignore）
#
# 先 build 再 generate：proc-macro 模式的 UniFFI 没有 .udl 文件，接口形状是
# 从**编译产物**里读出来的（`--library`），所以必须先有 cdylib。
set -euo pipefail

cd "$(dirname "$0")/../.."
PROFILE="debug"
for arg in "$@"; do
  case "$arg" in
    release|debug) PROFILE="$arg" ;;
    *) echo "unknown argument: $arg" >&2; exit 2 ;;
  esac
done
if [[ "$PROFILE" == "release" ]]; then
  CARGO_FLAGS=(--release)
  PROFILE_DIR=release
else
  CARGO_FLAGS=()
  PROFILE_DIR=debug
fi
BUILD_FEATURES="bindgen"

TARGET_DIR="${CARGO_TARGET_DIR:-target}"
case "$(uname -s)" in
  Linux*) LIB="$TARGET_DIR/$PROFILE_DIR/libwxlike_ffi.so" ;;
  Darwin*) LIB="$TARGET_DIR/$PROFILE_DIR/libwxlike_ffi.dylib" ;;
  *) LIB="$TARGET_DIR/$PROFILE_DIR/wxlike_ffi.dll" ;;
esac

echo "==> build cdylib ($PROFILE, features=$BUILD_FEATURES)"
cargo build -p wxlike-ffi --features "$BUILD_FEATURES" "${CARGO_FLAGS[@]}"

KOTLIN_OUT="crates/ffi/generated/kotlin"
SWIFT_OUT="crates/ffi/generated/swift"
mkdir -p "$KOTLIN_OUT" "$SWIFT_OUT"

echo "==> kotlin 绑定 → $KOTLIN_OUT"
cargo run -q -p wxlike-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "$LIB" --language kotlin --out-dir "$KOTLIN_OUT"

echo "==> swift 绑定 → $SWIFT_OUT"
# D1：官方 UniFFI 后端原生支持 Swift（与 Kotlin 同一个 uniffi-bindgen）。
# iOS 壳消费这份绑定 + tools/codegen/out/swift/Contract.swift（D5 契约）。
# XCFramework 包装（lipo + xcodebuild）需 macOS 工具链，排在 P0 spike，不在本脚本。
cargo run -q -p wxlike-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library "$LIB" --language swift --out-dir "$SWIFT_OUT"

echo "完成：$(ls "$KOTLIN_OUT" | tr '\n' ' ')| $(ls "$SWIFT_OUT" | tr '\n' ' ')"
