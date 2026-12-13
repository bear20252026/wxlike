# Android 三 ABI 原生 FFI 交叉编译 + debug APK 打包报告

- 任务：在 worktree `/home/user/Doubao/chats/38455306599034882/wt/prefill` 把 Rust 核心交叉编译为 Android 三 ABI 的 `libwxlike_ffi.so`，打进 `app-debug.apk`，产出运行期可加载 FFI 的 debug APK。
- 执行时间：2026-12-13 02:56 → 03:22（UTC+8）。
- 结论：**成功**。三 ABI 真实交叉编译产物均已生成、复制进 `jniLibs`、打入 APK；`unzip -l` 三 ABI 齐全，`file` 架构正确，APK 体积由 19,564,929 B 回升到 **38,186,980 B**，`BUILD SUCCESSFUL`。**未发生 release→debug 降级**（release 一次通过）。

## 1. 最终交付物（绝对路径 / 体积 / sha256）

### 1.1 APK（主交付物）

- 路径：`/home/user/Doubao/chats/38455306599034882/wt/prefill/apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk`
- 体积：**38,186,980 B（37 MiB / 38.19 MB）**；旧 APK（缺 `libwxlike_ffi.so`）为 19,564,929 B，本次 +18,622,051 B（约 +17.76 MiB）。
- sha256：`bc7f5efe4ce27abc8363785c037d974390f9fff26861ad40a4b743948a4d9f11`
- 签名：APK Signature Scheme v2 验证通过，签名者 `CN=Android Debug`（AGP 自动 debug keystore，可直接 `adb install` 侧载）。

### 1.2 三 ABI `.so`（脚本产物，gitignore 的 `target/` 内）

| ABI | 路径（`target/mobile-native/android/jniLibs/`） | 体积(B) | `file` |
|---|---|---:|---|
| arm64-v8a | `arm64-v8a/libwxlike_ffi.so` | 6,492,144 | `ELF 64-bit LSB shared object, ARM aarch64, ... dynamically linked, stripped` |
| armeabi-v7a | `armeabi-v7a/libwxlike_ffi.so` | 4,726,676 | `ELF 32-bit LSB shared object, ARM, EABI5 version 1 (SYSV), ... dynamically linked, stripped` |
| x86_64 | `x86_64/libwxlike_ffi.so` | 6,968,624 | `ELF 64-bit LSB shared object, x86-64, ... dynamically linked, stripped` |

- 复制进 Android 工程的同名副本（`apps/mobile-android/app/src/main/jniLibs/<abi>/libwxlike_ffi.so`）字节一致；该目录被 `apps/mobile-android/.gitignore:11` 的 `app/src/main/jniLibs/**/*.so` 忽略（预期，未改 .gitignore）。
- 未 strip 的 cargo 原始产物（`/home/user/qa-ndk-target/<triple>/release/libwxlike_ffi.so`）体积更大，佐证带符号构建：aarch64 9,122,248 B、armv7 6,753,940 B、x86_64 8,869,912 B（`not stripped`）。脚本在拷贝后对 jniLibs 副本执行了 `llvm-strip --strip-unneeded`，故上表为 strip 后体积（release 优化 + strip，属正常，非占位/空文件）。

## 2. 环境与 CI 口径说明

- JDK17：`/home/user/toolchains/jdk17`（Temurin 17.0.21.1）。
- Gradle：`/home/user/toolchains/gradle-8.11.1/bin/gradle`（仓库无 `gradlew`，仅有 `gradle/wrapper/gradle-wrapper.properties`，按 hint 用 toolchains gradle）。
- Android SDK：`/home/user/toolchains/android-sdk`（platforms/android-35、build-tools/35.0.0、platform-tools、cmdline-tools/latest；初始无 `ndk/`）。
- Rust：`~/.cargo/bin`（rustup 代理）。默认工具链 `stable-x86_64-unknown-linux-gnu` = rustc/cargo **1.100.0**；本机另装 `1.97.1-x86_64-unknown-linux-gnu`（CI 在 job env 固定 `RUSTUP_TOOLCHAIN=1.97.1`）。
  - **透明差异**：任务第 2 步命令为裸 `rustup target add ...`、构建脚本 `scripts/mobile/build-android-so.sh` 也不设置 `RUSTUP_TOOLCHAIN`，故本次 target 安装与交叉编译均落在**活动默认 stable 1.100.0** 上；三 ABI 一次编过，无 android 专属编译错误。若要求与 CI 完全同工具链，可 `export RUSTUP_TOOLCHAIN=1.97.1` 后对该工具链补 `rustup target add` 再全量重编（本次未重做，因验收红线只要求真实三 ABI 产物与可加载 APK）。
- 独立 target 目录：`CARGO_TARGET_DIR=/home/user/qa-ndk-target`（新建，未触碰他人正在用的 `/home/user/qa-ffi-target`）；`TMPDIR=/home/user/tmp`；`CARGO_BUILD_JOBS=2` 强制 `-j2`（脚本未暴露 `-j`，cargo 识别该 env）。

## 3. 分步原始命令与关键输出

### 步骤 1：安装 NDK 27.2.12479018 并接受 licenses

命令：

```bash
source /home/user/tmp/android-env.sh   # JAVA_HOME / ANDROID_HOME / ANDROID_SDK_ROOT / PATH / TMPDIR
yes | sdkmanager --licenses
yes | sdkmanager --install "ndk;27.2.12479018"
```

关键输出（`/home/user/tmp/ndk-install.log`，归档于 `artifacts/agent-reports/logs/ndk-install.log`）：

```
All SDK package licenses accepted.
LICENSES_EXIT=0
...
[=======================================] 100% Unzipping... android-ndk-r27c/CHA
NDK_INSTALL_EXIT=0
=== ndk source.properties ===
-rw-r--r-- 1 user user 108 Dec 13 03:00 /home/user/toolchains/android-sdk/ndk/27.2.12479018/source.properties
Pkg.Desc = Android NDK
Pkg.Revision = 27.2.12479018
Pkg.BaseRevision = 27.2.12479018
Pkg.ReleaseName = r27c
```

- `ls $ANDROID_HOME/ndk/27.2.12479018` 含 `toolchains/ meta/ build/ sources/ ...`，`toolchains/llvm/prebuilt/linux-x86_64/bin/` 下有 `aarch64-linux-android21-clang … 30-clang` 等；`du -sh` = **2.0G**。
- 说明：`sdkmanager` 12.0 打印的 `SDK XML version 4` 警告为 cmdline-tools 与仓库 XML 版本差异提示，不影响安装（`--version` 正常返回 12.0，安装退出码 0）。

### 步骤 2：Rust android targets + cargo-ndk

命令：

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk --locked -j2
cargo ndk --version
```

`rustup target add` 输出（退出码 0）：

```
info: downloading 3 components
RUSTUP_TARGET_ADD_EXIT=0
=== installed targets (default toolchain) ===
aarch64-linux-android
armv7-linux-androideabi
wasm32-unknown-unknown
x86_64-linux-android
x86_64-unknown-linux-gnu
```

`cargo install cargo-ndk --locked -j2` 输出（`/home/user/tmp/cargo-ndk-install.log`）：

```
Downloaded cargo-ndk v4.1.2
...
   Compiling cargo-ndk v4.1.2
    Finished `release` profile [optimized] target(s) in 3m 26s
  Installing /home/user/.cargo/bin/cargo-ndk
  Installing /home/user/.cargo/bin/cargo-ndk-env
  Installing /home/user/.cargo/bin/cargo-ndk-runner
  Installing /home/user/.cargo/bin/cargo-ndk-test
   Installed package `cargo-ndk v4.1.2` (executables `cargo-ndk`, `cargo-ndk-env`, `cargo-ndk-runner`, `cargo-ndk-test`)
CARGO_NDK_INSTALL_EXIT=0
=== cargo ndk --version ===
cargo-ndk 4.1.2
=== which cargo-ndk ===
/home/user/.cargo/bin/cargo-ndk
```

### 步骤 3：脚本预检 `--preflight`（KEY=VALUE）

命令：

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill
bash scripts/mobile/build-android-so.sh --preflight
```

原始输出：

```
so_ready=1
so_missing=
gradle_ready=0
gradle_missing=apps/mobile-android/gradlew（壳工程尚未提交 Gradle wrapper；当前仅有 build.gradle.kts/settings.gradle.kts）
PREFLIGHT_EXIT=0
```

- `so_ready=1`、`so_missing=`：cargo / cargo-ndk / NDK / 三个 rust target 全部就绪，`.so` 构建前置满足。
- `gradle_ready=0` 仅因仓库无 `gradlew`（脚本 `detect()` 的信息项，**不 gate `.so` 构建**；`run_build` 只校验 `so_ready`）。APK 步骤按 hint 改用 `/home/user/toolchains/gradle-8.11.1/bin/gradle`。

### 步骤 4：三 ABI 交叉编译（默认 release，一次通过，未降级 debug）

命令（后台，日志 `/home/user/tmp/android-so-release.log`，归档 `artifacts/agent-reports/logs/android-so-release.log`）：

```bash
export CARGO_TARGET_DIR=/home/user/qa-ndk-target
export CARGO_BUILD_JOBS=2
export CARGO_TERM_COLOR=never
export TMPDIR=/home/user/tmp
bash scripts/mobile/build-android-so.sh        # 默认 release；脚本内部对三 ABI 顺序执行 cargo ndk
```

关键输出（时间戳与耗时）：

```
=== android so release build start 2026-12-13T03:01:58+08:00 ===
CARGO_TARGET_DIR=/home/user/qa-ndk-target CARGO_BUILD_JOBS=2 ANDROID_HOME=/home/user/toolchains/android-sdk
rustc: rustc 1.100.0 ...  cargo: cargo 1.100.0 ...  cargo-ndk: cargo-ndk 4.1.2
== cargo ndk (arm64-v8a armeabi-v7a x86_64) -> target/mobile-native/android/jniLibs (release) ==
    Building arm64-v8a (aarch64-linux-android)
...
    Finished `release` profile [optimized] target(s) in 5m 51s
    Building armeabi-v7a (armv7-linux-androideabi)
...
    Finished `release` profile [optimized] target(s) in 4m 16s
    Building x86_64 (x86_64-linux-android)
...
    Finished `release` profile [optimized] target(s) in 4m 19s
     Copying libraries to /home/user/Doubao/chats/38455306599034882/wt/prefill/target/mobile-native/android/jniLibs
-rwxr-xr-x 1 user user 6.2M Dec 13 03:16 target/mobile-native/android/jniLibs/arm64-v8a/libwxlike_ffi.so
-rwxr-xr-x 1 user user 4.6M Dec 13 03:16 target/mobile-native/android/jniLibs/armeabi-v7a/libwxlike_ffi.so
-rwxr-xr-x 1 user user 6.7M Dec 13 03:16 target/mobile-native/android/jniLibs/x86_64/libwxlike_ffi.so
OK: 三 ABI libwxlike_ffi.so 已生成于 target/mobile-native/android/jniLibs（APK/AAB 需 gradle 步骤，本脚本不产出）。
BUILD_SCRIPT_EXIT=0
=== done 2026-12-13T03:16:42+08:00 ===
```

`file(1)` 三 ABI（staged 副本，strip 后）：

```
target/mobile-native/android/jniLibs/arm64-v8a/libwxlike_ffi.so: ELF 64-bit LSB shared object, ARM aarch64, version 1 (SYSV), dynamically linked, stripped
target/mobile-native/android/jniLibs/armeabi-v7a/libwxlike_ffi.so: ELF 32-bit LSB shared object, ARM, EABI5 version 1 (SYSV), dynamically linked, stripped
target/mobile-native/android/jniLibs/x86_64/libwxlike_ffi.so: ELF 64-bit LSB shared object, x86-64, version 1 (SYSV), dynamically linked, stripped
```

未 strip cargo 产物对照（证明为真编译、带符号更大）：

```
/home/user/qa-ndk-target/aarch64-linux-android/release/libwxlike_ffi.so: ELF 64-bit LSB shared object, ARM aarch64, ... not stripped   (9,122,248 B)
/home/user/qa-ndk-target/armv7-linux-androideabi/release/libwxlike_ffi.so: ELF 32-bit LSB shared object, ARM, EABI5 ... not stripped (6,753,940 B)
/home/user/qa-ndk-target/x86_64-linux-android/release/libwxlike_ffi.so: ELF 64-bit LSB shared object, x86-64, ... not stripped       (8,869,912 B)
```

### 步骤 5：复制到 Android 工程 jniLibs（与 CI 第 83-94 行同口径）

命令：

```bash
for abi in arm64-v8a armeabi-v7a x86_64; do
  mkdir -p "apps/mobile-android/app/src/main/jniLibs/$abi"
  cp "target/mobile-native/android/jniLibs/$abi/libwxlike_ffi.so" \
     "apps/mobile-android/app/src/main/jniLibs/$abi/libwxlike_ffi.so"
done
```

结果与忽略校验：

```
-rwxr-xr-x 1 user user 6492144 Dec 13 03:17 apps/mobile-android/app/src/main/jniLibs/arm64-v8a/libwxlike_ffi.so
-rwxr-xr-x 1 user user 4726676 Dec 13 03:17 apps/mobile-android/app/src/main/jniLibs/armeabi-v7a/libwxlike_ffi.so
-rwxr-xr-x 1 user user 6968624 Dec 13 03:17 apps/mobile-android/app/src/main/jniLibs/x86_64/libwxlike_ffi.so
apps/mobile-android/.gitignore:11:app/src/main/jniLibs/**/*.so	apps/mobile-android/app/src/main/jniLibs/arm64-v8a/libwxlike_ffi.so
```

`git check-ignore` 证明该目录被忽略（预期）；**未修改任何 .gitignore**（`git diff -- .gitignore apps/mobile-android/.gitignore` 为空）。

### 步骤 6：重新打 debug APK

命令（cwd = `apps/mobile-android`，用 toolchains gradle 8.11.1，离线）：

```bash
cd apps/mobile-android
gradle :app:assembleDebug --offline --console=plain
```

关键输出（`/home/user/tmp/gradle-apk.log`，归档 `artifacts/agent-reports/logs/gradle-apk.log`）：

```
=== gradle assembleDebug start 2026-12-13T03:17:28+08:00 ===
JAVA_HOME=/home/user/toolchains/jdk17 ANDROID_HOME=/home/user/toolchains/android-sdk ANDROID_SDK_ROOT=/home/user/toolchains/android-sdk
gradle: Gradle 8.11.1 Launcher JVM: 17.0.21.1 (Eclipse Adoptium 17.0.21.1+2)
> Task :app:mergeDebugNativeLibs
> Task :app:stripDebugDebugSymbols
Unable to strip the following libraries, packaging them as they are: libwxlike_ffi.so.
> Task :app:compileDebugKotlin
... (仅 2 条既有 Kotlin 警告：PagesA.kt:750 Condition is always 'false'，非错误)
> Task :app:packageDebug
> Task :app:assembleDebug

BUILD SUCCESSFUL in 2m 4s
38 actionable tasks: 8 executed, 30 up-to-date
GRADLE_EXIT=0
```

- `mergeDebugNativeLibs` 实际执行，说明 jniLibs 被合并进 APK。
- `stripDebugDebugSymbols` 的 `Unable to strip ... packaging them as they are: libwxlike_ffi.so` 是**警告非失败**：脚本已用 NDK `llvm-strip --strip-unneeded` 处理过，AGP 的 strip 任务对已 strip 库不再处理，按原样打包。后续解压 sha256 与源文件逐字节一致，证明 APK 未改写这些 `.so`。

### 步骤 7：APK 内核验

#### 7.1 `unzip -l` 的 lib 行（三 ABI 全在，含 JNA）

```
    10096  1981-01-01 01:01   lib/arm64-v8a/libandroidx.graphics.path.so
   168176  1981-01-01 01:01   lib/arm64-v8a/libjnidispatch.so
  6492144  1981-01-01 01:01   lib/arm64-v8a/libwxlike_ffi.so
     7252  1981-01-01 01:01   lib/armeabi-v7a/libandroidx.graphics.path.so
   122296  1981-01-01 01:01   lib/armeabi-v7a/libjnidispatch.so
  4726676  1981-01-01 01:01   lib/armeabi-v7a/libwxlike_ffi.so
    10760  1981-01-01 01:01   lib/x86_64/libandroidx.graphics.path.so
   118584  1981-01-01 01:01   lib/x86_64/libjnidispatch.so
  6968624  1981-01-01 01:01   lib/x86_64/libwxlike_ffi.so
```

#### 7.2 从 APK 解压后 `file`（证明 APK 内即正确架构）

```
/home/user/tmp/apk-libs/lib/arm64-v8a/libwxlike_ffi.so: ELF 64-bit LSB shared object, ARM aarch64, version 1 (SYSV), dynamically linked, stripped
/home/user/tmp/apk-libs/lib/armeabi-v7a/libwxlike_ffi.so: ELF 32-bit LSB shared object, ARM, EABI5 version 1 (SYSV), dynamically linked, stripped
/home/user/tmp/apk-libs/lib/x86_64/libwxlike_ffi.so: ELF 64-bit LSB shared object, x86-64, version 1 (SYSV), dynamically linked, stripped
```

#### 7.3 解压 `.so` 与 jniLibs 源 sha256 一致（打包未改写）

```
APK sha256: bc7f5efe4ce27abc8363785c037d974390f9fff26861ad40a4b743948a4d9f11
[arm64-v8a]  extracted f3c081c1adfdf47e9de7fca089fee024415c24f9f2bb5236ff41992129983acb
[arm64-v8a]  jniLibs   f3c081c1adfdf47e9de7fca089fee024415c24f9f2bb5236ff41992129983acb
[armeabi-v7a] extracted 5243be62a85be6023bbc2f9d40ac4c8355ae476387dc23c7bbbd51b123cac718
[armeabi-v7a] jniLibs   5243be62a85be6023bbc2f9d40ac4c8355ae476387dc23c7bbbd51b123cac718
[x86_64]     extracted 0a506801423ee76cdaca93c7d72e368c1764b4a9896342b2d55511ed89c7be80
[x86_64]     jniLibs   0a506801423ee76cdaca93c7d72e368c1764b4a9896342b2d55511ed89c7be80
```

- `unzip -t app-debug.apk` → `unzip -t OK (no errors)`。
- APK 体积：`38,186,980 bytes`（`ls -lh` = 37M）。

#### 7.4 签名与 FFI 符号 / 加载链路

- `apksigner verify --verbose`：`Verifies`，`Verified using v2 scheme: true`，`Signer #1 certificate DN: C=US, O=Android, CN=Android Debug`（debug 签名，可侧载）。
- arm64 `.so` 动态符号：共 **480** 个已定义动态符号，其中 **285** 个 `uniffi_*`；样例：

```
00000000002495cc T ffi_wxlike_ffi_uniffi_contract_version
000000000023f130 T uniffi_ffibuffer_wxlike_ffi_fn_constructor_corehandle_open
000000000023f1a0 T uniffi_ffibuffer_wxlike_ffi_fn_constructor_corehandle_open_with_secrets
000000000023f220 T uniffi_ffibuffer_wxlike_ffi_fn_method_corehandle_dispatch
00000000001ddb10 T uniffi_ffibuffer_wxlike_ffi_fn_constructor_wxlikeclient_new
```

- Kotlin 绑定 `crates/ffi/generated/kotlin/uniffi/wxlike_ffi/wxlike_ffi.kt` 走 **JNA**（`import com.sun.jna.Native`），`findLibraryName()` 返回 `"wxlike_ffi"`（第 390-396 行）；APK 内三 ABI 均含 `libjnidispatch.so`（JNA 运行时）。JNA 据此从 APK 的 `lib/<abi>/libwxlike_ffi.so` 加载，符号名与绑定调用的 `uniffi_ffibuffer_wxlike_ffi_fn_*` 对应。
- 无 `JNI_OnLoad` 属预期：UniFFI Kotlin 经 JNA 调 C ABI，而非 JNI 注册。

## 4. 失败 / 降级 / 警告如实记录

- **无失败、无 release→debug 降级**：release profile 三 ABI 全部一次编过（arm64 5m51s、armv7 4m16s、x86_64 4m19s），未使用 `--debug`。
- 警告 1（无害、既有）：cargo 报 `warning: unused workspace dependency 'x25519-dalek'`（`Cargo.toml:27`，workspace 级未使用依赖提示），不影响编译与产物；未为此改任何代码。
- 警告 2（打包期、非错误）：AGP `stripDebugDebugSymbols` 对已 strip 的 `libwxlike_ffi.so` 提示 `Unable to strip ... packaging them as they are`，按原样打包；7.3 的 sha256 一致性证明内容未被改动。
- 未出现网络/许可/NDK 下载/rustup target/cargo-ndk 编译失败。

## 5. 运行期加载可信度与未做项（诚实声明）

- 本 Linux 云主机**无 Android 设备/模拟器**，未实际 `adb install` 并启动 App 做运行时验证；因此不声称“已在真机跑通 FFI 调用”。
- 但导致旧 APK 必崩的根因——`lib/` 缺 `libwxlike_ffi.so`（装上即 `UnsatisfiedLinkError`）——已在打包层消除：三 ABI 均为真实交叉编译 ELF（`file` 架构正确）、位于 AGP 标准 `lib/<abi>/` 路径、JNA 库名与导出符号匹配、JNA 运行时 `libjnidispatch.so` 同包、APK zip 完整且 debug v2 签名可安装。
- 建议后续在 arm64 真机/模拟器执行 `adb install -r app-debug.apk` 并触发一次 `WxlikeClient`/`CoreHandle` 初始化做最终运行期确认（本环境无法代做）。

## 6. 硬性约束遵守

- **无 git 写操作**：仅用只读 `git status`/`git diff`/`git check-ignore`；未 add/commit/push/stash。`.gitignore` 未改动（`git diff` 为空）；`Cargo.lock` mtime 仍为会话前 2026-12-12 23:22（cargo 构建未改写它）。
- **未改 Kotlin/Rust 业务代码**，未用 `cfg` 关掉任何 Android 不可用功能；交叉编译未暴露 Rust 侧 Android 不兼容 API（三 ABI 均成功）。
- **未改 `crates/ffi/generated/**`**，未跑 `regenerate.sh`/bindgen（绑定沿用既有可用状态）。
- 未触碰 `/home/user/qa-ffi-target`；本次使用独立新建的 `/home/user/qa-ndk-target`（`CARGO_TARGET_DIR`）。
- 编译并发用 `-j2`（`CARGO_BUILD_JOBS=2`），未用 `-j`。

## 7. 可直接复现的完整命令序列

```bash
set -euo pipefail
# 0) 本机工具链环境（CI 等价：JDK17 / Android SDK / Gradle 8.11.1 / cargo）
export JAVA_HOME=/home/user/toolchains/jdk17
export ANDROID_HOME=/home/user/toolchains/android-sdk
export ANDROID_SDK_ROOT=/home/user/toolchains/android-sdk
export PATH="$JAVA_HOME/bin:$HOME/.cargo/bin:$ANDROID_HOME/cmdline-tools/latest/bin:$ANDROID_HOME/platform-tools:/home/user/toolchains/gradle-8.11.1/bin:$PATH"
export TMPDIR=/home/user/tmp
mkdir -p "$TMPDIR" /home/user/qa-ndk-target
cd /home/user/Doubao/chats/38455306599034882/wt/prefill

# 1) NDK 27.2.12479018（CI 同版本）+ 接受 licenses
yes | sdkmanager --licenses
yes | sdkmanager --install "ndk;27.2.12479018"
test -f "$ANDROID_HOME/ndk/27.2.12479018/source.properties"

# 2) Rust 三 Android target + cargo-ndk
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk --locked -j2
cargo ndk --version

# 3) 预检（so_ready=1 才继续；gradle_ready=0 仅因无 gradlew，不影响 .so）
bash scripts/mobile/build-android-so.sh --preflight

# 4) 三 ABI 交叉编译（默认 release；独立 target 目录，-j2；失败/过慢可改 --debug）
export CARGO_TARGET_DIR=/home/user/qa-ndk-target
export CARGO_BUILD_JOBS=2
bash scripts/mobile/build-android-so.sh

# 5) 拷入 Android 工程 jniLibs（该目录被 .gitignore 忽略，属预期）
for abi in arm64-v8a armeabi-v7a x86_64; do
  mkdir -p "apps/mobile-android/app/src/main/jniLibs/$abi"
  cp "target/mobile-native/android/jniLibs/$abi/libwxlike_ffi.so" \
     "apps/mobile-android/app/src/main/jniLibs/$abi/libwxlike_ffi.so"
done

# 6) 重打 debug APK（仓库无 gradlew，用 toolchains 的 gradle 8.11.1；cwd=apps/mobile-android）
( cd apps/mobile-android && gradle :app:assembleDebug --offline --console=plain )

# 7) 验证：三 ABI 入包、架构、体积、sha256
APK=apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk
unzip -l "$APK" | grep -E "libwxlike_ffi|libjnidispatch"
for abi in arm64-v8a armeabi-v7a x86_64; do file "target/mobile-native/android/jniLibs/$abi/libwxlike_ffi.so"; done
ls -l "$APK"; sha256sum "$APK"
```
