# 包3 · 真机冒烟 BLOCKED 证据（Linux 云主机 vm）

- 日期：2026-12-13/14（Asia/Shanghai）
- 主机：`Linux vefaas-...-sandbox 6.6.95.bck.4-rc5-amd64 x86_64 GNU/Linux`（见原始日志第 4 行）
- **结论：BLOCKED。本机无真机、无模拟器、无 adb/SDK/KVM/USB，无法执行 Android 真机冒烟；未声称"已验证通过"。**

## 1. 可复现命令

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill
bash artifacts/agent-reports/p3-smoke-blocked.sh | tee artifacts/agent-reports/p3-smoke-blocked.txt
```

- 采集脚本：`artifacts/agent-reports/p3-smoke-blocked.sh`（只读探测，不安装、不构建、不改源码）
- 原始输出：`artifacts/agent-reports/p3-smoke-blocked.txt`（退出码 0 表示"采集脚本跑完"，**不代表冒烟通过**）

## 2. 原始输出要点（逐字摘自 p3-smoke-blocked.txt）

### 2.1 adb 不存在（无法给出"空设备列表"，因为连 adb 二进制都没有）

```text
==================== 1) adb（Android Debug Bridge） ====================
adb: command not found（PATH 中无 adb）
artifacts/agent-reports/p3-smoke-blocked.sh: line 26: adb: command not found
--- 原始 `adb devices` 尝试（证明不可执行）---
artifacts/agent-reports/p3-smoke-blocked.sh: line 27: adb: command not found
[exit=127]
```

> 说明：任务要求"`adb devices` 原始输出（空列表）"。本机连 `adb` 都未安装，真实原始输出是
> `command not found`（exit 127），**不能伪造出 `List of devices attached` 空表**。
> 在装有 platform-tools 的机器上，无设备时 `adb devices` 才会输出：
> `List of devices attached`（下方无设备行）。

### 2.2 无模拟器 / AVD / 系统镜像

```text
emulator: command not found
$ ls -la "/home/user/.android/avd"
ls: cannot access '/home/user/.android/avd': No such file or directory
$ ls -d "/home/user/Android/Sdk/system-images"
ls: cannot access '/home/user/Android/Sdk/system-images': No such file or directory
```

### 2.3 无 KVM / USB

```text
$ ls -l /dev/kvm
ls: cannot access '/dev/kvm': No such file or directory
lsusb: command not found
$ ls -la /dev/bus/usb
ls: cannot access '/dev/bus/usb': No such file or directory
```

### 2.4 无 Android SDK / 环境变量

```text
ANDROID_HOME=<unset>
ANDROID_SDK_ROOT=<unset>
$ ls -la "/home/user/Android/Sdk"
ls: cannot access '/home/user/Android/Sdk': No such file or directory
$ ls -la "/home/user/.android"
total 12
-rw-r--r-- 1 user user  127 Dec  7 22:29 analytics.settings   # 仅分析设置，无 debug.keystore
```

### 2.5 无构建/签名工具链；仅 JDK11 + keytool

```text
apksigner: NOT FOUND
zipalign: NOT FOUND
aapt2: NOT FOUND
d8: NOT FOUND
gradle: NOT FOUND
openjdk version "11.0.33" 2026-10-20
```

> 注：既有发布工程要求 Android release 用 JDK17（见 `artifacts/agent-reports/release-report.md` §6.1），
> 本机仅 JDK11，亦不满足 release 构建。

## 3. 缺失依赖清单（解除 BLOCKED 所需）

| 类别 | 现状 | 缺失项 | 解除方式 |
|---|---|---|---|
| 调试桥 | `adb` 缺失（exit 127） | Android platform-tools（`adb`/`fastboot`） | 安装 platform-tools 并加入 PATH；`adb devices` 看到 `device` |
| 真机 | 无 USB（`/dev/bus/usb` 不存在、`lsusb` 缺失） | Android 真机 + USB 调试 + 授权 | 连接真机，`adb devices` 状态为 `device`（非 `unauthorized`） |
| 模拟器 | `emulator`/AVD/系统镜像均无 | Android Emulator + 系统镜像（如 `system-images;android-35;google_apis;arm64-v8a`） | SDK Manager 安装；`avdmanager create avd`；`emulator -avd <name>` |
| 硬件加速 | `/dev/kvm` 不存在 | KVM（Linux 虚拟机/云主机通常无嵌套虚拟化） | 改用真机，或在支持 KVM 的宿主/裸金属上跑模拟器 |
| SDK/NDK | `~/Android/Sdk` 不存在、`ANDROID_HOME` 空 | platform-tools、build-tools 35.0.0、platforms;android-35、NDK 27.2.12479018 | `sdkmanager` 安装并设 `ANDROID_HOME` |
| 构建 | `gradle`/`aapt2`/`d8`/`zipalign`/`apksigner` 缺失 | Gradle 8.11.1、AGP 8.7.3、build-tools | 用 wrapper 或 CI；release 另需 JDK17 |
| 签名 | 无 `~/.android/debug.keystore`、仓库无 `.jks/.keystore` | debug 自动签名（构建时生成）/ release keystore（见签名 checklist） | debug 由 AGP 自动生成；release 需 owner 提供（见 `docs/release/p3-signing-preflight-checklist.md`） |

## 4. 既有构建产物指纹（**非本任务构建**，仅作路径/哈希留痕）

> 以下文件是工作树中**已存在**的 debug/internal 产物（mtime 2026-12-13 03:17–03:32，早于本任务），
> 本任务未执行任何 Android 构建，**不编造构建哈希**。它们是 debug 包，**不是 release 发布件**。

| 路径 | 大小(bytes) | sha256 |
|---|---:|---|
| `apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk` | 38,186,980 | `003deb490cfbeef4a13e9d4674919c121afad3e5becd2ead8f75e4f2b5344585` |
| `apps/mobile-android/app/src/main/jniLibs/arm64-v8a/libwxlike_ffi.so` | 6,492,144 | `f3c081c1adfdf47e9de7fca089fee024415c24f9f2bb5236ff41992129983acb` |
| `apps/mobile-android/app/src/main/jniLibs/armeabi-v7a/libwxlike_ffi.so` | 4,726,676 | `5243be62a85be6023bbc2f9d40ac4c8355ae476387dc23c7bbbd51b123cac718` |
| `apps/mobile-android/app/src/main/jniLibs/x86_64/libwxlike_ffi.so` | 6,968,624 | `0a506801423ee76cdaca93c7d72e368c1764b4a9896342b2d55511ed89c7be80` |
| `/home/user/Doubao/chats/38455306599034882/deliverable-android-0.5.2-internal/WxLike_0.5.2_debug_native.apk` | 38,186,980 | `003deb490cfbeef4a13e9d4674919c121afad3e5becd2ead8f75e4f2b5344585`（与 app-debug.apk 同哈希，为同一 debug 包副本） |

签名粗查（无 `apksigner`，仅 v1 JAR 视角）：

```text
--- META-INF 下的签名相关条目（*.RSA/*.DSA/*.EC/*.SF/*.MF）---
(无 v1 JAR 签名块；本机无 apksigner，v2/v3 状态无法确证)
$ keytool -printcert -jarfile app-debug.apk
Not a signed jar file
```

> 即：该 debug APK 无 v1 JAR 签名块；因缺 `apksigner`，无法确证是否仅用 v2/v3 签名。
> 无论 v2/v3 状态如何，它都是 **debug 构建**，不得描述为 release 发布签名包。

## 5. 解除 BLOCKED 后的冒烟复现步骤（供真机/CI 执行，本云主机无法执行）

```bash
# 1) 设备就绪（真机 USB 调试 或 模拟器启动）
adb devices -l            # 期望看到 <serial> device；unauthorized 需在手机上授权
# 2) 安装既有/新构建 debug 包
adb install -r apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk
# 3) 启动并抓 logcat（包名以 apps/mobile-android/app/build.gradle.kts 的 applicationId 为准）
adb logcat -c && adb shell monkey -p com.wxlike.mobile -c android.intent.category.LAUNCHER 1
adb logcat -d > artifacts/agent-reports/p3-device-smoke-logcat.txt
# 4) 人工/自动化冒烟：启动→登录→会话→文本消息→红包（发送方拦截）→收付款占位→位置占位→通话占位
# 5) 留存截图与 `adb shell dumpsys package com.wxlike.mobile | grep -E 'versionName|versionCode|signatures'`
```

在拿到 `adb devices` 的 `device` 状态与真实 logcat/截图前，本项保持 **BLOCKED**，不得写"已验证通过"。
