# Android release 签名 CI —— 待用户 push 的 workflow patch

> 状态：**PATCH TEXT ONLY（本轨未、也无法改 `.github/workflows/**`）**。
> 原因：当前 `gh` token **没有 `workflow` scope**，对 `.github/workflows/` 的任何新增/修改
> 都无法 push（GitHub 会拒绝）。本文件给出可直接落库的完整 YAML 与授权步骤；
> 仓库内脚本（`scripts/release/**`）与文档（`docs/release/**`）的改动不受此限制。
>
> 本文件不包含任何真实密钥；keystore 口令只通过 GitHub Secrets 注入。

---

## 1. 为什么需要 workflow scope，以及如何授权

GitHub 规定：**修改 `.github/workflows/` 下的文件必须使用带 `workflow` scope 的 token**，
普通 `repo` scope token 推送会报类似：

```
refusing to allow a Personal Access Token to create or update workflow `.github/workflows/android-release.yml` without `workflow` scope
```

三选一完成授权（由仓库 owner 在本机执行；本发布工程轨不做任何 git 写操作）：

- **方案 A（推荐，gh CLI）**：
  ```bash
  gh auth refresh -s workflow
  # 按提示完成浏览器/设备码授权；完成后 gh auth status 应能看到 workflow scope
  ```
  然后由上层/owner 把本 patch 落库：
  ```bash
  # 在仓库根（worktree: wt/prefill）
  mkdir -p .github/workflows
  # 把下方 YAML 保存为 .github/workflows/android-release.yml
  git add .github/workflows/android-release.yml
  git commit -m "ci(android): add signed release APK/AAB workflow"
  git push
  ```
- **方案 B（网页端，无需本地 scope）**：在 GitHub 仓库页面
  `Add file → Create new file`，路径填 `.github/workflows/android-release.yml`，
  把下方 YAML 整段粘贴进去并 Commit。网页端提交 workflow 文件不需要本地 token scope。
- **方案 C（PAT）**：生成带 `repo` + `workflow` scope 的 Personal Access Token，
  用它配置 remote 或 `gh auth login --with-token` 后再 push。

> 授权后建议立即在 GitHub 仓库 **Settings → Secrets and variables → Actions** 配置第 3 节的 4 个 Secret。

---

## 2. 新增文件：`.github/workflows/android-release.yml`

> 与现有 `.github/workflows/mobile-apk.yml`（push 触发、**仅 debug APK**）并存：
> `mobile-apk.yml` 继续做免签名侧载调试包；本 workflow 专门产出 **release 签名 APK + AAB**。
> 版本号以 `apps/mobile-android/app/build.gradle.kts` 的 `versionName/versionCode` 为准
> （由 `scripts/release/set-version.sh --platform android` 维护），workflow 输入仅用于 artifact 命名/记录。

```yaml
name: android-release

# 仅手动触发（内部验收 release）；如需打 tag 自动发版，可放开下方 push.tags。
on:
  workflow_dispatch:
    inputs:
      version:
        description: "版本号（仅用于 artifact 命名/记录，实际以 build.gradle.kts 为准）"
        required: false
        default: ""
      version_code:
        description: "versionCode（仅记录，实际以 build.gradle.kts 为准）"
        required: false
        default: ""
  # push:
  #   tags: ["v*"]

permissions:
  contents: read

concurrency:
  group: android-release-${{ github.ref }}
  cancel-in-progress: true

env:
  CARGO_TERM_COLOR: always
  RUSTUP_TOOLCHAIN: "1.97.1"
  ANDROID_HOME: /usr/local/lib/android/sdk
  ANDROID_SDK_ROOT: /usr/local/lib/android/sdk

jobs:
  build-release:
    name: build signed Android release (APK + AAB)
    runs-on: ubuntu-latest
    timeout-minutes: 90
    steps:
      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # actions/checkout@v7

      - name: Select JDK 17
        shell: bash
        run: |
          if [ -n "${JAVA_HOME_17_X64:-}" ]; then
            echo "JAVA_HOME=$JAVA_HOME_17_X64" >> "$GITHUB_ENV"
          fi
          java -version

      - name: Rust toolchain + Android targets
        shell: bash
        run: |
          rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal
          rustup default "$RUSTUP_TOOLCHAIN"
          rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android

      - uses: taiki-e/install-action@1e29709c0ec63babbe8f266397a465f29a825f91 # taiki-e/install-action@v2
        with:
          tool: cargo-ndk

      - uses: Swatinem/rust-cache@e9d7b9f1e587218970671bac74e5511ed9506e6a # Swatinem/rust-cache@v2
        with:
          add-rust-environment-hash-key: false
          key: ${{ runner.os }}-android-release-${{ env.RUSTUP_TOOLCHAIN }}

      - name: Install Android SDK packages
        shell: bash
        run: |
          SDKMANAGER="$ANDROID_HOME/cmdline-tools/latest/bin/sdkmanager"
          test -x "$SDKMANAGER"
          yes | "$SDKMANAGER" --licenses >/dev/null 2>&1 || true
          "$SDKMANAGER" --install \
            "platforms;android-35" \
            "build-tools;35.0.0" \
            "ndk;27.2.12479018"

      - name: Install Gradle 8.11.1
        shell: bash
        run: |
          curl -fsSL https://services.gradle.org/distributions/gradle-8.11.1-bin.zip -o /tmp/gradle.zip
          unzip -q /tmp/gradle.zip -d "$RUNNER_TEMP/gradle"
          echo "$RUNNER_TEMP/gradle/gradle-8.11.1/bin" >> "$GITHUB_PATH"
          "$RUNNER_TEMP/gradle/gradle-8.11.1/bin/gradle" --version

      - name: Generate UniFFI Kotlin bindings
        shell: bash
        run: bash crates/ffi/regenerate.sh debug

      - name: Cross-compile libwxlike_ffi.so (three ABIs, release)
        shell: bash
        run: bash scripts/mobile/build-android-so.sh

      - name: Stage native libraries into the Android app
        shell: bash
        run: |
          for abi in arm64-v8a armeabi-v7a x86_64; do
            src="target/mobile-native/android/jniLibs/$abi/libwxlike_ffi.so"
            test -s "$src"
            mkdir -p "apps/mobile-android/app/src/main/jniLibs/$abi"
            cp "$src" "apps/mobile-android/app/src/main/jniLibs/$abi/libwxlike_ffi.so"
          done
          find apps/mobile-android/app/src/main/jniLibs -name '*.so' -ls

      # 解码 release keystore 到 runner 临时目录，并通过环境变量喂给 Gradle。
      # app/build.gradle.kts 的 signingConfigs.release 读取 WXLIKE_KEYSTORE_*；
      # 不把 keystore.properties 写进仓库，也不把口令打印到日志。
      - name: Decode release keystore from Secrets
        shell: bash
        env:
          ANDROID_KEYSTORE_BASE64: ${{ secrets.ANDROID_KEYSTORE_BASE64 }}
          ANDROID_KEYSTORE_PASSWORD: ${{ secrets.ANDROID_KEYSTORE_PASSWORD }}
          ANDROID_KEY_ALIAS: ${{ secrets.ANDROID_KEY_ALIAS }}
          ANDROID_KEY_PASSWORD: ${{ secrets.ANDROID_KEY_PASSWORD }}
        run: |
          set -euo pipefail
          if [ -z "${ANDROID_KEYSTORE_BASE64:-}" ]; then
            echo "::error::缺少 Secret ANDROID_KEYSTORE_BASE64（release 签名必需）。" >&2
            exit 1
          fi
          KEYSTORE_PATH="$RUNNER_TEMP/wxlike-release.jks"
          echo "$ANDROID_KEYSTORE_BASE64" | base64 -d > "$KEYSTORE_PATH"
          test -s "$KEYSTORE_PATH"
          echo "WXLIKE_KEYSTORE_PATH=$KEYSTORE_PATH" >> "$GITHUB_ENV"
          echo "WXLIKE_STORE_PASSWORD=$ANDROID_KEYSTORE_PASSWORD" >> "$GITHUB_ENV"
          echo "WXLIKE_KEY_ALIAS=$ANDROID_KEY_ALIAS" >> "$GITHUB_ENV"
          echo "WXLIKE_KEY_PASSWORD=$ANDROID_KEY_PASSWORD" >> "$GITHUB_ENV"
          echo "keystore decoded to $KEYSTORE_PATH (size=$(stat -c%s "$KEYSTORE_PATH") bytes)"

      - name: Build signed release APK + AAB
        working-directory: apps/mobile-android
        shell: bash
        run: gradle assembleRelease bundleRelease --no-daemon --stacktrace

      - name: Verify release artifacts and signing
        shell: bash
        run: |
          set -euo pipefail
          APK="apps/mobile-android/app/build/outputs/apk/release/app-release.apk"
          AAB="apps/mobile-android/app/build/outputs/bundle/release/app-release.aab"
          test -s "$APK"
          test -s "$AAB"
          echo "--- APK 签名证书（apksigner）---"
          "$ANDROID_HOME/build-tools/35.0.0/apksigner" verify --print-certs "$APK" | tee /tmp/apk-certs.txt
          grep -qi "Signer #1 certificate DN" /tmp/apk-certs.txt
          echo "--- 产物 SHA-256 ---"
          sha256sum "$APK" "$AAB" | tee apps/mobile-android/app/build/outputs/release-sha256.txt
          ls -lh "$APK" "$AAB"

      - name: Upload release artifacts
        uses: actions/upload-artifact@cf430e030ddbb5b0abf93d22962f4752f3646cd9 # actions/upload-artifact@v7
        with:
          name: wxlike-android-release-${{ inputs.version || 'manual' }}
          path: |
            apps/mobile-android/app/build/outputs/apk/release/*.apk
            apps/mobile-android/app/build/outputs/bundle/release/*.aab
            apps/mobile-android/app/build/outputs/release-sha256.txt
          if-no-files-found: error
          retention-days: 30
```

### 2.1 配置的 GitHub Secrets（Settings → Secrets and variables → Actions）

| Secret 名 | 内容 | 生成方式 |
|---|---|---|
| `ANDROID_KEYSTORE_BASE64` | release keystore（`.jks`/`.keystore`）的 base64 | `base64 -w0 wxlike-release.jks`（Linux）；macOS 用 `base64 -i wxlike-release.jks \| tr -d '\n'` |
| `ANDROID_KEYSTORE_PASSWORD` | keystore 口令 | `keytool` 生成时设置的 store password |
| `ANDROID_KEY_ALIAS` | key alias | 生成时的 `-alias`（示例 `wxlike-release`） |
| `ANDROID_KEY_PASSWORD` | key 口令 | 生成时设置的 key password（可与 store 口令相同） |

> 本地开发则复制 `apps/mobile-android/keystore.properties.example` 为
> `apps/mobile-android/keystore.properties` 填写（该文件不入库；忽略规则见
> `docs/release/gitignore-keystore.patch.txt`）。CI 走环境变量，不依赖该文件。

---

## 3. 设计取舍与上线前必须验证的点

1. **universal 单 APK（当前选择）**：`app/build.gradle.kts` 中 `splits.abi.isEnable=false`，
   一个 APK 合入 arm64-v8a / armeabi-v7a / x86_64 三套 `.so`，内部侧载最简单；
   代价是包体较大。若上 Google Play 需改 ABI splits 并同步本 workflow 的上传/校验。
2. **APK + AAB 同时产出**：APK 用于内部侧载，AAB 用于 Play 上架；`assembleRelease bundleRelease`。
3. **签名缺失即失败**：`app/build.gradle.kts` 的 `gradle.taskGraph.whenReady` 仅在 release
   打包任务图中校验 `WXLIKE_KEYSTORE_*`/`keystore.properties`，缺项给出可操作提示；
   `assembleDebug` 不受影响（仍用 AGP debug key）。
4. **本机无 Android SDK/NDK/JDK，未做编译验证**：以上 YAML 与 Gradle DSL 仅经静态核对
   （括号平衡、接线点 grep）。**首次在 CI 运行必须真实编译**，重点核对：
   - AGP 8.7.3 下 `signingConfigs.release` / `splits.abi` DSL 名称；
   - `bundleRelease` 产出的 AAB 路径与 `apksigner` 证书输出；
   - `isShrinkResources=true` 与 Compose/UniFFI 规则在 release 下是否误删资源
     （若运行时资源缺失，优先排查 `proguard-rules.pro` 与 shrinkResources）。
5. **密钥备份**：release keystore 一旦丢失，将无法对已安装包做同签名升级；
   请离线备份 `.jks` 与口令，不要把它提交进仓库。
6. **分发性质**：即便签名成功，内部测试包也不是公开发布物；上架 Play 还需
   Play Console、目标 API 合规、隐私政策、数据安全表单等（本轨不覆盖）。

---

## 4. 与现有 workflow 的关系

- `.github/workflows/mobile-apk.yml`：保持不变，继续 `push main` 出 **debug APK**（免签名）。
- `.github/workflows/android-release.yml`（本 patch）：手动 `workflow_dispatch` 出 **签名 release APK/AAB**。
- 二者共用同一套 Rust/NDK/SDK 准备步骤；如后续要合并，可把 release 签名步骤做成
  `mobile-apk.yml` 的可选 job，但因 token 无 workflow scope，本次不直接改原文件。
