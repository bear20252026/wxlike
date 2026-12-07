#!/usr/bin/env bash
# 把 crates/ffi 交叉编译成 Android 的 .so，放进 android/app/src/main/jniLibs。
#
#   apps/mobile/tool/build-rust.sh [debug|release]
#
# 可选环境变量：
#   ANDROID_HOME / ANDROID_SDK_ROOT   Android SDK 根目录（二选一，必需）
#   ANDROID_NDK_HOME                  直接指定 NDK 目录（缺省取 $SDK/ndk 下最高版本）
#   ANDROID_ABIS                      空格分隔的 ABI 列表，默认 "arm64-v8a x86_64"
#                                     （arm64-v8a=真机，x86_64=模拟器；也支持 armeabi-v7a）
#
# 边界（重要）：
# * 本脚本**只产出 libwxlike_ffi.so 平台产物**，不生成 Dart 绑定。
# * Dart 绑定（lib/src/rust/wxlike_ffi.dart）由 crates/ffi/regenerate.sh 生成，
#   但第三方 uniffi-bindgen-dart 0.2.0 不支持 EventSink，默认已不产 Dart
#   （见 crates/ffi/regenerate.sh 头部与 docs/mobile-support.md）。因此即使
#   本脚本成功，旧 Flutter 壳在绑定恢复前仍不能 `flutter build`。
# * 产物不进 git（仓库根 .gitignore 忽略 jniLibs/*/libwxlike_ffi.so）。
set -euo pipefail

cd "$(dirname "$0")/.."

PROFILE="${1:-debug}"
case "$PROFILE" in
  debug|release) ;;
  -h|--help)
    sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  *)
    echo "用法：$0 [debug|release]（默认 debug）" >&2
    exit 2
    ;;
esac

# ABI -> rust target 映射（用 case 而非关联数组，兼容 macOS 自带 bash 3.2）。
rust_target_for() {
  case "$1" in
    arm64-v8a)   echo "aarch64-linux-android" ;;
    x86_64)      echo "x86_64-linux-android" ;;
    armeabi-v7a) echo "armv7-linux-androideabi" ;;
    *)           echo "" ;;
  esac
}

ABIS=( ${ANDROID_ABIS:-arm64-v8a x86_64} )
if [[ ${#ABIS[@]} -eq 0 ]]; then
  echo "ANDROID_ABIS 为空；至少需要一个 ABI" >&2
  exit 2
fi

# ---------------------------------------------------------------- 1. 主机工具
for tool in cargo cargo-ndk; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    if [[ "$tool" == "cargo-ndk" ]]; then
      echo "缺依赖：cargo-ndk —— cargo install cargo-ndk" >&2
    else
      echo "缺依赖：cargo（Rust 工具链，见 https://rustup.rs）" >&2
    fi
    exit 1
  fi
done

# ---------------------------------------------------------------- 2. SDK / NDK
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [[ -z "$SDK" ]]; then
  echo "缺环境变量 ANDROID_HOME（或 ANDROID_SDK_ROOT）指向 Android SDK 根目录" >&2
  echo "  例：export ANDROID_HOME=\$HOME/Android/Sdk" >&2
  exit 1
fi
if [[ ! -d "$SDK" ]]; then
  echo "ANDROID_HOME 目录不存在：$SDK" >&2
  exit 1
fi

if [[ -n "${ANDROID_NDK_HOME:-}" && -d "$ANDROID_NDK_HOME" ]]; then
  NDK="$ANDROID_NDK_HOME"
else
  NDK="$(ls -1d "$SDK"/ndk/* 2>/dev/null | sort -V | tail -1 || true)"
fi
if [[ -z "$NDK" || ! -f "$NDK/source.properties" ]]; then
  echo "找不到 Android NDK：期望 \$ANDROID_HOME/ndk/<version> 或 ANDROID_NDK_HOME" >&2
  echo "  安装：sdkmanager \"ndk;27.2.12479018\"（版本以 flutter.ndkVersion 为准）" >&2
  exit 1
fi
export ANDROID_NDK_HOME="$NDK"
NDK_REV="$(grep -E '^Pkg.Revision=' "$NDK/source.properties" | cut -d= -f2 || true)"
echo "==> Android SDK : $SDK"
echo "==> Android NDK  : $NDK${NDK_REV:+ ($NDK_REV)}"

# ---------------------------------------------------------------- 3. rust targets
for abi in "${ABIS[@]}"; do
  target="$(rust_target_for "$abi")"
  if [[ -z "$target" ]]; then
    echo "未知 ABI：$abi（支持 arm64-v8a / x86_64 / armeabi-v7a）" >&2
    exit 2
  fi
  if ! rustup target list --installed 2>/dev/null | grep -qx "$target"; then
    echo "缺 rust target：$target —— rustup target add $target" >&2
    exit 1
  fi
done
echo "==> Rust targets: ${ABIS[*]}"

# ---------------------------------------------------------------- 4. 交叉编译
OUT="android/app/src/main/jniLibs"
CARGO_FLAGS=()
if [[ "$PROFILE" == "release" ]]; then
  CARGO_FLAGS+=(--release)
fi
# debug 产物不剥符号一个 .so 就很大；这里只去调试信息、保留函数名，便于 backtrace。
export RUSTFLAGS="${RUSTFLAGS:-} -C strip=symbols -C debuginfo=0"

NDK_ARGS=()
for abi in "${ABIS[@]}"; do
  NDK_ARGS+=(-t "$abi")
done
echo "==> cargo ndk ${NDK_ARGS[*]} -o $OUT build -p wxlike-ffi ($PROFILE)"
cargo ndk "${NDK_ARGS[@]}" -o "$OUT" build -p wxlike-ffi "${CARGO_FLAGS[@]}"

# ---------------------------------------------------------------- 5. 校验产物
for abi in "${ABIS[@]}"; do
  so="$OUT/$abi/libwxlike_ffi.so"
  if [[ ! -f "$so" ]]; then
    echo "!! 未生成 $so" >&2
    exit 1
  fi
  ls -lh "$so"
done
echo "完成：$OUT（仅 .so；Dart 绑定生成当前退役，见 apps/mobile/README.md）"
