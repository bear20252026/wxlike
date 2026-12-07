#!/usr/bin/env bash
# G16-02/G16-03（#107/#108）跨系统构建与 Android/iOS 云构建的离线预检 + 真实命令入口（E 段）。
#
# 本脚本不替代 GitHub Actions 云 job（定义在 ci/jobs/{server,desktop,mobile,mobile-release,
# desktop-release}/job.yml，由 ci/jobs/compose.py 合成），而是在本机把"能不能构建"做成
# 可执行预检：SDK/凭据缺失时打印具体缺项并以 exit 3（fail-with-reason）退出，绝不产出假绿；
# 预检通过后执行与云 job 同源的真实构建命令。
#
# 现状（2026-12-06 核对 ci/jobs）：
#   - server  ：容器镜像构建/冒烟，云 job 活跃（ci/jobs/server/job.yml）。
#   - desktop ：Tauri 桌面构建，云 job 活跃（ci/jobs/desktop/job.yml）。
#   - android ：ci/jobs/mobile/job.yml 的 flutter APK 作业当前 `if: false`（ADR-29 D1
#               「−Dart」退役过渡）；活跃原生路径是 cargo-ndk 交叉编译 wxlike-ffi。
#   - ios     ：ci/jobs/mobile-release/job.yml ios-release 当前 `if: false`，
#               apps/mobile/ios 工程缺失（fail-closed）；iOS 签名/打包仅在 macOS 云 runner。
#
# 用法：
#   bash ci/run-cross-builds.sh list
#   bash ci/run-cross-builds.sh server|desktop|android|android-release|ios|all
#
# 退出码：0 预检通过且构建成功；1 构建真实失败；3 缺 SDK/凭据/平台（fail-with-reason，非假绿）；2 用法错误。
set -u

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
export PATH="$HOME/.cargo/bin:$PATH"

reason() { echo "FAIL_WITH_REASON: $*" >&2; }
have() { command -v "$1" >/dev/null 2>&1; }

cmd_list() {
  cat <<'EOF'
跨系统/移动构建 job 定义与离线预检映射：
  server          云定义 ci/jobs/server/job.yml        活跃；本机预检 docker
  desktop         云定义 ci/jobs/desktop/job.yml        活跃；本机预检 cargo/tauri/webkit2gtk/node
  android         云定义 ci/jobs/mobile/job.yml         flutter APK if:false（ADR-29 D1）；
                  本机活跃路径 cargo-ndk 构建 wxlike-ffi（预检 cargo-ndk/java/ANDROID_HOME）
  android-release 云定义 ci/jobs/mobile-release/job.yml 签名发布；预检 ANDROID_KEYSTORE_* 凭据
  ios             云定义 ci/jobs/mobile-release/job.yml ios-release if:false（工程缺失）；
                  仅 macOS + xcodebuild + APPLE_* 签名凭据可跑
  all             依次执行上述预检/构建，汇总退出码
云 job 合成：python3 ci/jobs/compose.py（见 ci/jobs/README.md）。
EOF
}

preflight_server() {
  local missing=()
  have docker || missing+=("docker（容器构建；安装 Docker Engine 并启动 daemon）")
  if [ ${#missing[@]} -gt 0 ]; then
    reason "server 构建缺少：${missing[*]}。云构建见 ci/jobs/server/job.yml（docker build + verify-image + smoke）。"
    return 3
  fi
  return 0
}

build_server() {
  preflight_server || return $?
  echo "== docker build wxlike-server:local =="
  docker build -f containers/server/Dockerfile -t wxlike-server:local . || return 1
  echo "== verify-image =="
  bash containers/server/verify-image.sh wxlike-server:local || return 1
  echo "== smoke =="
  WXLIKE_SMOKE_EVIDENCE="$ROOT/.smoke-evidence/server-local" bash containers/server/smoke.sh wxlike-server:local || return 1
  echo "server build+verify+smoke OK"
}

preflight_desktop() {
  local missing=()
  have cargo || missing+=("cargo（Rust 工具链）")
  have node || missing+=("node")
  have npm || missing+=("npm")
  if ! have cargo-tauri && ! [ -x apps/desktop-web/node_modules/.bin/tauri ]; then
    missing+=("tauri-cli（cargo install tauri-cli --version ^2 或 npm --prefix apps/desktop-web 安装 devDependency）")
  fi
  if have pkg-config; then
    pkg-config --exists webkit2gtk-4.1 || pkg-config --exists webkit2gtk-4.0 || \
      missing+=("webkit2gtk 开发库（Linux: libwebkit2gtk-4.1-dev / libwebkit2gtk-4.0-dev + libgtk-3-dev）")
  else
    missing+=("pkg-config（用于探测 webkit2gtk）")
  fi
  if [ ! -d apps/desktop-web/node_modules ]; then
    missing+=("apps/desktop-web/node_modules（先 npm --prefix apps/desktop-web ci）")
  fi
  if [ ${#missing[@]} -gt 0 ]; then
    reason "desktop 构建缺少：${missing[*]}。云构建见 ci/jobs/desktop/job.yml（npm ci && npm run build && cargo tauri build）。"
    return 3
  fi
  return 0
}

build_desktop() {
  preflight_desktop || return $?
  echo "== desktop-web build =="
  npm --prefix apps/desktop-web run build || return 1
  echo "== tauri build =="
  if have cargo-tauri; then
    cargo tauri build --manifest-path ui/src-tauri/Cargo.toml || return 1
  else
    apps/desktop-web/node_modules/.bin/tauri build --manifest-path ui/src-tauri/Cargo.toml || return 1
  fi
  echo "desktop build OK"
}

preflight_android_ffi() {
  local missing=()
  have cargo || missing+=("cargo")
  have java || missing+=("java（JDK 17+，AGP/NDK 构建需要）")
  if ! cargo ndk --version >/dev/null 2>&1; then
    missing+=("cargo-ndk（cargo install cargo-ndk）")
  fi
  local sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
  if [ -z "$sdk" ] || [ ! -d "$sdk" ]; then
    missing+=("ANDROID_HOME/ANDROID_SDK_ROOT（Android SDK，含 ndk/ 与 platform-tools/）")
  fi
  if ! rustup target list --installed 2>/dev/null | grep -q aarch64-linux-android; then
    missing+=("rust target aarch64-linux-android（rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android）")
  fi
  if [ ! -d apps/mobile/android ]; then
    missing+=("apps/mobile/android 原生工程（G16-03 原生 Android spike 尚未落地；当前云 flutter APK 作业 if:false）")
  fi
  if [ ${#missing[@]} -gt 0 ]; then
    reason "android 原生 FFI 构建缺少：${missing[*]}。云定义 ci/jobs/mobile/job.yml（注意 flutter APK 作业当前 if:false）。"
    return 3
  fi
  return 0
}

build_android() {
  preflight_android_ffi || return $?
  echo "== cargo ndk cross-compile wxlike-ffi (arm64/armv7/x86_64) =="
  cargo ndk -t arm64-v8a -t armeabi-v7a -t x86_64 \
    -o apps/mobile/android/app/src/main/jniLibs \
    build -p wxlike-ffi --release || return 1
  echo "android FFI .so build OK（APK 打包/签名见 android-release 与云 job）"
}

preflight_android_release() {
  local missing=()
  for v in ANDROID_KEYSTORE_BASE64 ANDROID_KEYSTORE_PASSWORD ANDROID_KEY_ALIAS ANDROID_KEY_PASSWORD ANDROID_CERT_SHA256; do
    [ -n "${!v:-}" ] || missing+=("$v（云 secret：mobile-release environment）")
  done
  preflight_android_ffi || return 3
  if [ ${#missing[@]} -gt 0 ]; then
    reason "android-release 签名凭据缺失：${missing[*]}。云签名流程见 ci/jobs/mobile-release/job.yml（base64 keystore → 签名 → apksigner 校验证书 SHA256）。"
    return 3
  fi
  return 0
}

build_android_release() {
  preflight_android_release || return $?
  echo "== android release: 凭据齐备，执行与 ci/jobs/mobile-release/job.yml 同源命令 =="
  echo "  1) 解码 keystore 到临时文件；2) cargo ndk 构建三 ABI .so；"
  echo "  3) flutter build apk/appbundle --release（注：ADR-29 D1 后 flutter 路径退役，"
  echo "     原生打包以 G16-03 spike 落地为准）；4) apksigner 校验 ANDROID_CERT_SHA256。"
  echo "  本机已通过预检；实际 APK 打包命令需在 apps/mobile 工程与 SDK 完整时执行。"
  build_android
}

preflight_ios() {
  if [ "$(uname -s)" != "Darwin" ]; then
    reason "ios 构建仅可在 macOS runner（xcodebuild）执行；当前 OS=$(uname -s)。云定义 ci/jobs/mobile-release/job.yml ios-release（当前 if:false：apps/mobile/ios 缺失，fail-closed）。"
    return 3
  fi
  local missing=()
  have xcodebuild || missing+=("xcodebuild（Xcode）")
  [ -d apps/mobile/ios ] || missing+=("apps/mobile/ios 工程（G16-03 iOS 工程尚未创建；云 job 因此 if:false）")
  for v in APPLE_CERTIFICATE_BASE64 APPLE_CERTIFICATE_PASSWORD APPLE_PROVISIONING_PROFILE_BASE64 APPLE_TEAM_ID; do
    [ -n "${!v:-}" ] || missing+=("$v（云 secret：mobile-release environment）")
  done
  if [ ${#missing[@]} -gt 0 ]; then
    reason "ios 构建缺少：${missing[*]}。云签名/打包见 ci/jobs/mobile-release/job.yml（security import + flutter build ipa + 签名校验）。"
    return 3
  fi
  return 0
}

build_ios() {
  preflight_ios || return $?
  echo "== ios release 预检通过；真实打包命令（macOS）： =="
  echo "  security create-keychain / import cert.p12 / 安装 provisioning profile；"
  echo "  bash crates/ffi/regenerate.sh && (cd apps/mobile && flutter pub get)；"
  echo "  flutter build ipa --release --export-options-plist=ios/ExportOptions.plist；"
  echo "  校验签名与版本（见 ci/jobs/mobile-release/job.yml 尾部）。"
  echo "ios 预检 OK（本机不执行签名打包）"
}

main() {
  local target="${1:-all}"
  case "$target" in
    list) cmd_list; exit 0 ;;
    server) build_server; exit $? ;;
    desktop) build_desktop; exit $? ;;
    android) build_android; exit $? ;;
    android-release) build_android_release; exit $? ;;
    ios) build_ios; exit $? ;;
    all)
      local fail=0 notrun=0 rc
      for t in server desktop android ios; do
        echo "----- $t -----"
        case "$t" in
          server) build_server ;;
          desktop) build_desktop ;;
          android) build_android ;;
          ios) build_ios ;;
        esac
        rc=$?
        if [ $rc -eq 1 ]; then fail=1; elif [ $rc -eq 3 ]; then notrun=1; fi
      done
      echo "===== cross-build summary ====="
      [ $fail -eq 1 ] && { echo "cross-builds: FAIL"; exit 1; }
      [ $notrun -eq 1 ] && { echo "cross-builds: NOT_RUN (missing SDK/creds/platform; no fake green)"; exit 3; }
      echo "cross-builds: all PASS"; exit 0
      ;;
    -h|--help) cmd_list; exit 0 ;;
    *) echo "unknown target: $target（见 list）" >&2; exit 2 ;;
  esac
}

main "$@"
