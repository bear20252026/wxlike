#!/usr/bin/env bash
# scripts/mobile/build-android-so.sh
#
# 原生 Android 壳（apps/mobile-android，Kotlin + Compose）共享 Rust core 的
# **Linux 可跑**交叉编译入口：用 cargo-ndk 把 crates/ffi 编成三 ABI 的
# libwxlike_ffi.so，输出到仓库内 gitignore 的 target/ 目录（不写进壳工程，
# 也不伪造 APK/AAB）。
#
#   bash scripts/mobile/build-android-so.sh [--preflight] [--debug|--release]
#
# 产物（仅在工具链齐备时真实生成；缺项绝不造假）：
#   target/mobile-native/android/jniLibs/<abi>/libwxlike_ffi.so
#     abi ∈ arm64-v8a / armeabi-v7a / x86_64（与 app/build.gradle.kts abiFilters 对齐）
#
# 与 CI 的关系：
#   - ci/jobs/mobile-android/job.yml 先跑 `--preflight` 取 ready/missing，
#     ready=1 才执行本脚本默认构建；缺 SDK/NDK 时 CI 走 gap 记录步骤（skip+reason），
#     不把跳过的构建标成成功。
#   - `./gradlew assembleDebug`（APK）需要 JDK + Android SDK platform/build-tools +
#     壳工程 Gradle wrapper；本脚本只负责 .so，gradle 预检结果单独输出 gradle_ready。
#
# 退出码（与 ci/run-local-gates.sh / verify-bindings.mjs 同口径）：
#   0 预检通过且构建成功（--preflight 恒为 0，供 CI 解析 KEY=VALUE）；
#   1 工具链齐备但 cargo-ndk 构建真实失败；
#   3 前置缺失（缺 cargo/cargo-ndk/NDK/target 等），fail-with-reason，非假绿；
#   2 用法错误。
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

ANDROID_ABIS=(arm64-v8a armeabi-v7a x86_64)
OUT_DIR="target/mobile-native/android/jniLibs"
PROFILE="release"

have() { command -v "$1" >/dev/null 2>&1; }
reason() { echo "FAIL_WITH_REASON: $*" >&2; }

# 输出 KEY=VALUE 预检结果（不退出）。so_* 针对 cargo-ndk .so；gradle_* 针对 APK 打包。
detect() {
  local so_missing=() gradle_missing=()
  local sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"

  have cargo || so_missing+=("cargo（Rust 工具链；可装 rustup，~/.cargo/bin 已加入 PATH）")
  if ! cargo ndk --version >/dev/null 2>&1; then
    so_missing+=("cargo-ndk（cargo install cargo-ndk）")
  fi
  if [ -z "$sdk" ] || [ ! -d "$sdk" ]; then
    so_missing+=("ANDROID_HOME/ANDROID_SDK_ROOT（Android SDK，需含 ndk/ 与 platform-tools/）")
  elif ! compgen -G "$sdk/ndk/*/source.properties" >/dev/null 2>&1; then
    so_missing+=("Android NDK（$sdk/ndk 下无版本目录；sdkmanager --install 'ndk;28.2.13676358'）")
  fi
  if have rustup; then
    for t in aarch64-linux-android armv7-linux-androideabi x86_64-linux-android; do
      if ! rustup target list --installed 2>/dev/null | grep -q "^$t$"; then
        so_missing+=("rust target $t（rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android）")
      fi
    done
  else
    so_missing+=("rustup（用于校验 android rust targets）")
  fi

  # gradle assembleDebug 的额外前置（与 .so 解耦：.so 能编不代表 APK 能打）。
  have java || gradle_missing+=("java（JDK 17+，AGP 8 要求）")
  if [ ! -x apps/mobile-android/gradlew ]; then
    gradle_missing+=("apps/mobile-android/gradlew（壳工程尚未提交 Gradle wrapper；当前仅有 build.gradle.kts/settings.gradle.kts）")
  fi
  if [ -z "$sdk" ] || [ ! -d "$sdk" ]; then
    gradle_missing+=("ANDROID_HOME（需 platforms;android-35 与 build-tools;35.0.0）")
  fi

  local so_ready=0 gradle_ready=0
  [ "${#so_missing[@]}" -eq 0 ] && so_ready=1
  [ "${#gradle_missing[@]}" -eq 0 ] && gradle_ready=1

  echo "so_ready=$so_ready"
  echo "so_missing=${so_missing[*]:-}"
  echo "gradle_ready=$gradle_ready"
  echo "gradle_missing=${gradle_missing[*]:-}"
}

run_preflight() {
  detect
  return 0
}

run_build() {
  local out so_ready so_missing
  out="$(detect)"
  so_ready="$(printf '%s\n' "$out" | sed -n 's/^so_ready=//p')"
  so_missing="$(printf '%s\n' "$out" | sed -n 's/^so_missing=//p')"
  if [ "$so_ready" != "1" ]; then
    reason "Android .so 交叉编译缺少前置：${so_missing:-（见 --preflight）}。不会产出任何 .so。"
    return 3
  fi

  local profile_flag=()
  if [ "$PROFILE" = "release" ]; then profile_flag=(--release); fi

  echo "== cargo ndk (${ANDROID_ABIS[*]}) -> $OUT_DIR ($PROFILE) =="
  local args=()
  for abi in "${ANDROID_ABIS[@]}"; do args+=(-t "$abi"); done
  cargo ndk "${args[@]}" -o "$OUT_DIR" build -p wxlike-ffi "${profile_flag[@]}" || return 1

  # release 产物带符号表，best-effort strip（找不到 llvm-strip 只警告，不判失败）。
  if [ "$PROFILE" = "release" ]; then
    local strip=""
    local sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
    if [ -n "$sdk" ] && [ -d "$sdk" ]; then
      strip="$(find "$sdk/ndk" -name llvm-strip 2>/dev/null | sort | tail -1)"
    fi
    if [ -n "$strip" ] && [ -x "$strip" ]; then
      for abi in "${ANDROID_ABIS[@]}"; do
        local so="$OUT_DIR/$abi/libwxlike_ffi.so"
        if [ -f "$so" ]; then "$strip" --strip-unneeded "$so" && ls -lh "$so"; fi
      done
    else
      echo "警告：未找到可执行 llvm-strip，跳过 strip（.so 体积更大，不影响可用性）" >&2
    fi
  fi

  local produced=0
  for abi in "${ANDROID_ABIS[@]}"; do
    if [ -f "$OUT_DIR/$abi/libwxlike_ffi.so" ]; then produced=$((produced + 1)); fi
  done
  if [ "$produced" -ne "${#ANDROID_ABIS[@]}" ]; then
    reason "cargo ndk 结束但只找到 $produced/${#ANDROID_ABIS[@]} 个 ABI 的 .so，视为构建失败。"
    return 1
  fi
  echo "OK: 三 ABI libwxlike_ffi.so 已生成于 $OUT_DIR（APK/AAB 需 gradle 步骤，本脚本不产出）。"
  return 0
}

usage() {
  cat <<'EOF'
用法：bash scripts/mobile/build-android-so.sh [--preflight] [--debug|--release]
  --preflight   只输出 so_ready/so_missing/gradle_ready/gradle_missing（KEY=VALUE），退出 0
  --debug       构建 debug profile（默认 release）
  -h, --help    显示本帮助
退出码：0 成功 / 1 构建失败 / 3 前置缺失（NOT_RUN，非假绿）/ 2 用法错误
EOF
}

main() {
  case "${1:-}" in
    "") run_build ;;
    --preflight) run_preflight ;;
    --debug) PROFILE="debug"; run_build ;;
    --release) PROFILE="release"; run_build ;;
    -h|--help) usage; exit 0 ;;
    *) echo "未知参数：$1" >&2; usage; exit 2 ;;
  esac
}

main "$@"
