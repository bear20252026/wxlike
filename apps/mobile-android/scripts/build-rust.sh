#!/usr/bin/env bash
# 把 crates/ffi 交叉编译成 Android 的 libwxlike_ffi.so，并拷进 app/src/main/jniLibs/<abi>/。
#
#   apps/mobile-android/scripts/build-rust.sh [debug|release]   # 默认 release
#
# 前置（缺任何一项都打印缺项并 exit 非 0，绝不在缺工具链时假装产出 .so/APK）：
#   - cargo / rustup（Rust 工具链，https://rustup.rs）
#   - cargo-ndk（cargo install cargo-ndk）
#   - Android SDK（ANDROID_HOME 或 ANDROID_SDK_ROOT）
#   - Android NDK（ANDROID_NDK_HOME，或缺省取 $SDK/ndk 下最高版本）
#   - 三个 rust target：aarch64-linux-android / armv7-linux-androideabi / x86_64-linux-android
#
# 注意：编进手机的 .so **不带** --features bindgen（bindgen 只在生成绑定的主机上需要）。
# 绑定生成（crates/ffi/generated/kotlin）是另一步，见 README「生成顺序」。
set -euo pipefail

# 脚本位于 apps/mobile-android/scripts/，仓库根在其上两级。
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ANDROID_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"          # apps/mobile-android
REPO_ROOT="$(cd "$ANDROID_ROOT/../.." && pwd)"        # wxlike-audit
cd "$REPO_ROOT"

PROFILE="${1:-release}"
case "$PROFILE" in
  debug|release) ;;
  -h|--help)
    sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'
    exit 0
    ;;
  *)
    echo "用法：$0 [debug|release]（默认 release）" >&2
    exit 2
    ;;
esac

# ABI -> rust target 映射（case 兼容 macOS 自带 bash 3.2）。
rust_target_for() {
  case "$1" in
    arm64-v8a)   echo "aarch64-linux-android" ;;
    armeabi-v7a) echo "armv7-linux-androideabi" ;;
    x86_64)      echo "x86_64-linux-android" ;;
    *)           echo "" ;;
  esac
}

ABIS=(arm64-v8a armeabi-v7a x86_64)
MISSING=()

# ---------------------------------------------------------------- 1. 主机工具
for tool in cargo rustup cargo-ndk; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    case "$tool" in
      cargo)    MISSING+=("cargo（Rust 工具链，见 https://rustup.rs）") ;;
      rustup)   MISSING+=("rustup（随 rustup 安装）") ;;
      cargo-ndk) MISSING+=("cargo-ndk（cargo install cargo-ndk）") ;;
    esac
  fi
done

# ---------------------------------------------------------------- 2. SDK / NDK
SDK="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [[ -z "$SDK" ]]; then
  MISSING+=("ANDROID_HOME/ANDROID_SDK_ROOT 指向 Android SDK 根目录")
elif [[ ! -d "$SDK" ]]; then
  MISSING+=("ANDROID_HOME 目录不存在：$SDK")
fi

NDK=""
if [[ -n "${ANDROID_NDK_HOME:-}" && -d "$ANDROID_NDK_HOME" ]]; then
  NDK="$ANDROID_NDK_HOME"
elif [[ -n "$SDK" && -d "$SDK" ]]; then
  NDK="$(ls -1d "$SDK"/ndk/* 2>/dev/null | sort -V | tail -1 || true)"
fi
if [[ -z "$NDK" || ! -f "$NDK/source.properties" ]]; then
  MISSING+=("Android NDK（export ANDROID_NDK_HOME 或安装到 \$ANDROID_HOME/ndk/<version>）")
fi

# ---------------------------------------------------------------- 3. rust targets
if command -v rustup >/dev/null 2>&1; then
  for abi in "${ABIS[@]}"; do
    target="$(rust_target_for "$abi")"
    if ! rustup target list --installed 2>/dev/null | grep -qx "$target"; then
      MISSING+=("rust target $target（rustup target add $target）")
    fi
  done
fi

if [[ ${#MISSING[@]} -gt 0 ]]; then
  echo "==> 缺少以下工具链/依赖，拒绝构建（不会产出伪造的 .so/APK）：" >&2
  for m in "${MISSING[@]}"; do echo "    - $m" >&2; done
  exit 1
fi

export ANDROID_NDK_HOME="$NDK"
NDK_REV="$(grep -E '^Pkg.Revision=' "$NDK/source.properties" | cut -d= -f2 || true)"
echo "==> Android SDK : $SDK"
echo "==> Android NDK  : $NDK${NDK_REV:+ ($NDK_REV)}"
echo "==> Profile      : $PROFILE"
echo "==> ABIs         : ${ABIS[*]}"

# ---------------------------------------------------------------- 4. 交叉编译
CARGO_FLAGS=()
if [[ "$PROFILE" == "release" ]]; then
  CARGO_FLAGS+=(--release)
fi

NDK_ARGS=()
for abi in "${ABIS[@]}"; do NDK_ARGS+=(-t "$abi"); done

echo "==> cargo ndk ${NDK_ARGS[*]} build -p wxlike-ffi ${CARGO_FLAGS[*]}"
# 不带 --features bindgen：bindgen 仅用于生成绑定的主机，编进手机的 .so 不需要。
cargo ndk "${NDK_ARGS[@]}" build -p wxlike-ffi "${CARGO_FLAGS[@]}"

# ---------------------------------------------------------------- 5. 拷贝并校验
OUT_DIR="$ANDROID_ROOT/app/src/main/jniLibs"
mkdir -p "$OUT_DIR"
for abi in "${ABIS[@]}"; do
  target="$(rust_target_for "$abi")"
  src="$REPO_ROOT/target/$target/$PROFILE/libwxlike_ffi.so"
  dst_dir="$OUT_DIR/$abi"
  dst="$dst_dir/libwxlike_ffi.so"
  if [[ ! -s "$src" ]]; then
    echo "==> 错误：未找到或为空的产物 $src" >&2
    exit 1
  fi
  mkdir -p "$dst_dir"
  cp "$src" "$dst"
  echo "==> 拷贝 $abi -> ${dst#$REPO_ROOT/} ($(du -h "$dst" | cut -f1))"
done

echo "==> 完成。下一步：cd $ANDROID_ROOT && ./gradlew assembleDebug（需 JDK17 + Android SDK）"
