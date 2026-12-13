#!/usr/bin/env bash
# 包3 任务④：真机冒烟 BLOCKED 可复现证据采集（Linux 云主机 vm，无真机/模拟器）。
# 只读探测，不安装、不构建、不写仓库源码；输出原始命令与退出码。
# 复现：bash artifacts/agent-reports/p3-smoke-blocked.sh
# 说明：本脚本只证明“本机当前不具备 Android 真机/模拟器冒烟条件”，
#       绝不输出“已验证通过”。任何 APK/SO 的 sha256 仅为既有 debug 产物指纹，
#       不是本任务构建，也不是 release 签名件。
set +u
cd "$(dirname "$0")/../../" || exit 2
ROOT="$(pwd)"

line() { printf '\n==================== %s ====================\n' "$*"; }
run() { printf '\n$ %s\n' "$*"; eval "$*" 2>&1; printf '[exit=%s]\n' "$?"; }

line "环境时间 / 主机"
date -Is
uname -a
echo "whoami=$(whoami)  pwd=$ROOT"

line "1) adb（Android Debug Bridge）"
if command -v adb >/dev/null 2>&1; then
  run "adb version"
  run "adb devices -l"
else
  echo "adb: command not found（PATH 中无 adb）"
  echo "--- 原始 `adb devices` 尝试（证明不可执行）---"
  adb devices 2>&1; printf '[exit=%s]\n' "$?"
fi

line "2) 模拟器 emulator / AVD"
if command -v emulator >/dev/null 2>&1; then
  run "emulator -list-avds"
else
  echo "emulator: command not found"
fi
run "ls -la \"$HOME/.android/avd\" 2>&1"
run "ls -d \"$HOME/Android/Sdk/system-images\" 2>&1"

line "3) 硬件虚拟化 / USB（KVM、lsusb、/dev/bus/usb）"
run "ls -l /dev/kvm 2>&1"
if command -v lsusb >/dev/null 2>&1; then run "lsusb"; else echo "lsusb: command not found"; fi
run "ls -la /dev/bus/usb 2>&1"

line "4) Android SDK / 环境变量"
echo "ANDROID_HOME=${ANDROID_HOME:-<unset>}"
echo "ANDROID_SDK_ROOT=${ANDROID_SDK_ROOT:-<unset>}"
run "ls -la \"$HOME/Android/Sdk\" 2>&1"
run "ls -la \"$HOME/.android\" 2>&1"

line "5) 构建/签名工具链（apksigner/zipalign/aapt2/d8/gradle）"
for t in apksigner zipalign aapt2 d8 gradle; do
  if command -v "$t" >/dev/null 2>&1; then echo "$t: $(command -v "$t")"; else echo "$t: NOT FOUND"; fi
done
run "java -version"
run "keytool -help 2>&1 | head -n 3"

line "6) 既有构建产物指纹（非本任务构建；debug/internal，非 release 发布件）"
for f in \
  "apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk" \
  "apps/mobile-android/app/src/main/jniLibs/arm64-v8a/libwxlike_ffi.so" \
  "apps/mobile-android/app/src/main/jniLibs/armeabi-v7a/libwxlike_ffi.so" \
  "apps/mobile-android/app/src/main/jniLibs/x86_64/libwxlike_ffi.so" \
  "/home/user/Doubao/chats/38455306599034882/deliverable-android-0.5.2-internal/WxLike_0.5.2_debug_native.apk" ; do
  if [ -f "$f" ]; then
    sha256sum "$f"
    stat -c '  size=%s bytes  mtime=%y' "$f"
  else
    echo "MISSING: $f"
  fi
done

line "7) APK 签名块粗查（无 apksigner，仅看 v1 JAR 签名文件；不能据此判定 v2/v3）"
APK="apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk"
if [ -f "$APK" ]; then
  echo "--- META-INF 下的签名相关条目（*.RSA/*.DSA/*.EC/*.SF/*.MF）---"
  unzip -l "$APK" 2>/dev/null | grep -E 'META-INF/.*\.(RSA|DSA|EC|SF|MF)' || echo "(无 v1 JAR 签名块；本机无 apksigner，v2/v3 状态无法确证)"
  echo "--- keytool -printcert -jarfile（仅 v1；v2/v3-only 会报 Not a signed jar file）---"
  keytool -printcert -jarfile "$APK" 2>&1 | head -n 6
fi

line "结论"
cat <<'EOF'
BLOCKED：本机为 Linux 云主机（vm），无 adb、无 Android SDK/NDK、无 emulator/AVD、
无 /dev/kvm、无 USB 设备（lsusb 缺失、/dev/bus/usb 不存在），因此无法连接真机或启动模拟器，
无法执行安装/启动/登录/聊天/通话等真机冒烟。以上为可复现原始证据；未声称“已验证通过”。
解除条件：在装有 Android SDK + 平台工具 + 模拟器镜像（或连接真机并开启 USB 调试）的机器上，
执行 `adb devices` 看到 device 状态后，再跑安装与冒烟用例并留存 logcat/截图。
EOF
