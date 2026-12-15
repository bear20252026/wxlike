# 包3 · 发布签名 Preflight Checklist（Android / Windows / macOS）

- 仓库：`/home/user/Doubao/chats/38455306599034882/wt/prefill` @ `build/prefill-server` `66d9278`
- 日期：2026-12-14（Asia/Shanghai）；只读审计 + 脚本探针，**未做任何 git 写操作、未提交密钥**。
- 探针原始输出：`artifacts/agent-reports/p3-sign-preflight-probe.txt`
- 配套既有盘点：`artifacts/agent-reports/release-report.md` §5–§8（2026-12-13，静态核对）、
  `docs/release/workflow-patch-android-release.md`、`docs/release/gitignore-keystore.patch.txt`。

> **总红线**：未签名（Windows 当前 0.6.0）、ad-hoc 签名且未公证（macOS 当前 0.6.0）、
> debug 签名（Android 现有 `app-debug.apk`）的包**一律是内部测试包，不得描述为发布件/公开发布物**。
> 签名脚本均为 **fail-closed**：缺凭据且未显式允许时退出非 0，绝不静默假装已签名。
> 任何真实私钥/口令**不得入库**；本仓库当前不含任何 `.jks/.keystore/.p12/.pfx/.cer/.mobileprovision`
> （2026-12-14 `find` 复核为空），也无 `WXLIKE_KEYSTORE_* / WINDOWS_CERT_* / APPLE_*` 环境变量。

## 0. 总览

| 平台 | 签名/公证接线 | 本机（Linux vm）现状 | 真实发布缺什么 | 能否称公开发布 |
|---|---|---|---|---|
| Android | 已静态接线（Gradle + 模板 + CI patch） | 无 SDK/NDK/Gradle、仅 JDK11、无 keystore；仅有 debug APK | release keystore + 4 项凭据 + SDK/NDK/JDK17 + CI 真构建 | **否**（当前仅 debug/internal） |
| Windows | `scripts/win-sign.ps1`（fail-closed） | 无 `pwsh`/`signtool`、无 PFX；0.6.0 包**未签名** | EV/OV Authenticode 证书(PFX)+密码+时间戳+Windows 构建机 | **否**（README 已声明 unsigned） |
| macOS | `scripts/mac-sign-notarize.sh`（fail-closed）+ 校验脚本 | 无 `codesign/notarytool`；0.6.0 包 **ad-hoc、未公证** | Developer ID 证书(P12)+公证凭据+macOS 构建机+公证装订 | **否**（ad-hoc/未公证，Gatekeeper 拦截） |
| iOS（附带） | 仅源码 + XcodeGen `project.yml` | 无 macOS/Xcode/`.xcodeproj`，从未出 IPA | Apple 团队 + 证书/描述文件 + macOS 构建 | **否**（未构建） |

---

## 1. Android（release keystore）

### 1.1 当前有什么（证据）

- Gradle 签名接线：`apps/mobile-android/app/build.gradle.kts`
  - 凭据来源优先级（环境变量覆盖 `keystore.properties`）：`:22` 注释、`releaseSecret()` `:33`、
    `releaseStorePath/Password/KeyAlias/KeyPassword` `:37-40`、`releaseSigningReady` `:42`。
  - `signingConfigs.release`：`:76-84`（材料齐备且 storeFile 存在才填充，`:80-81`）。
  - release buildType 绑定：`isMinifyEnabled=true` `:92`、`signingConfig = signingConfigs.getByName("release")` `:100-101`；
    debug 不受影响 `:106`。
  - 缺材料时 `gradle.taskGraph.whenReady` 对 release 打包/签名任务 fail-fast：`:213`、`releaseSigningReady` 判断 `:225`、
    操作提示（A 填 properties / B 环境变量）`:237`、storeFile 不存在报错 `:247-249`。
  - ABI 策略：当前 universal 单 APK（`splits.abi.isEnable=false` `:117-122`）。
- 凭据模板（仅占位，无真实密码）：`apps/mobile-android/keystore.properties.example:1-27`
  - 生成命令示例 `keytool -genkeypair -v -keystore wxlike-release.jks -keyalg RSA -keysize 2048 -validity 10000 -alias wxlike-release`（`:17-18`）。
- CI 装配 patch：`docs/release/workflow-patch-android-release.md`（Secrets：
  `ANDROID_KEYSTORE_BASE64`、`ANDROID_KEYSTORE_PASSWORD`、`ANDROID_KEY_ALIAS`、`ANDROID_KEY_PASSWORD`）。
- `.gitignore` 补丁：`docs/release/gitignore-keystore.patch.txt`（忽略 `keystore.properties`、`*.jks`、`*.keystore`）。
- 既有产物（**debug，非本任务构建**）：`apps/mobile-android/app/build/outputs/apk/debug/app-debug.apk`
  sha256 `003deb490cfbeef4a13e9d4674919c121afad3e5becd2ead8f75e4f2b5344585`（38,186,980 B，mtime 2026-12-13 03:31）；
  无 v1 JAR 签名块、本机无 `apksigner` 无法确证 v2/v3（详见 `artifacts/agent-reports/p3-android-smoke-blocked.md` §4）。

### 1.2 缺什么

1. **真实 release keystore**（`.jks`/`.keystore`）与 store 口令、key alias、key 口令；
   本机 `~/.android/debug.keystore` 不存在，仓库内无任何 keystore，`WXLIKE_KEYSTORE_*` 环境变量为空。
2. **构建工具链**：Android SDK Platform 35、build-tools 35.0.0、NDK 27.2.12479018、JDK 17、Gradle 8.11.1；
   本机仅 OpenJDK 11.0.33，且无 `gradle/aapt2/d8/zipalign/apksigner`（探针 `p3-sign-preflight-probe.txt`、`p3-smoke-blocked.txt` §2.5）。
3. 首次 `assembleRelease`/`bundleRelease` 真实编译 + `apksigner verify` + 真机安装冒烟（任务④当前 BLOCKED）。

### 1.3 怎么补（可执行步骤）

```bash
# 1) 发布负责人在安全离线机器生成 release keystore（务必离线备份，丢失则无法向已安装用户升级）
keytool -genkeypair -v -keystore wxlike-release.jks \
  -keyalg RSA -keysize 2048 -validity 10000 -alias wxlike-release
# 2a) 本地：复制模板填值（该文件不入库，应用 gitignore 补丁）
cp apps/mobile-android/keystore.properties.example apps/mobile-android/keystore.properties
#   编辑 storeFile/storePassword/keyAlias/keyPassword
# 2b) 或 CI：在 GitHub Secrets 配 4 项（见 workflow-patch-android-release.md）
#   ANDROID_KEYSTORE_BASE64 / ANDROID_KEYSTORE_PASSWORD / ANDROID_KEY_ALIAS / ANDROID_KEY_PASSWORD
# 3) CI/装有 SDK+JDK17 的机器构建并校验
cd apps/mobile-android && ./gradlew assembleRelease bundleRelease
apksigner verify --print-certs app/build/outputs/apk/release/app-release.apk
sha256sum app/build/outputs/apk/release/*.apk app/build/outputs/bundle/release/*.aab
```

### 1.4 需要谁提供什么凭据

| 凭据/材料 | 提供方 | 注入/存放方式 | 禁止事项 |
|---|---|---|---|
| release keystore（.jks）+ 备份 | Android 发布负责人/owner | 离线保险柜；CI 用 `ANDROID_KEYSTORE_BASE64` | 禁止入库、禁止发群聊明文 |
| store 口令 / key 口令 / alias | 同上 | CI Secrets 或本地 `keystore.properties`（gitignore） | 禁止写进 `build.gradle.kts`/示例文件 |
| SDK/NDK/JDK17/Gradle 构建环境 | Android CI owner / 构建机 | CI runner 或专用构建机 | 不得用本机 JDK11 冒充 release 构建 |
| 真机冒烟与证书指纹核对 | 测试/发布负责人 | 任务④解除后留 logcat/截图 | 未冒烟不得宣称发布验证通过 |

### 1.5 验收标准

- `apksigner verify` 退出 0 且证书指纹与 owner 备案一致；`bundleRelease` 产出 AAB（上架 Play 用）。
- release 包安装到真机可启动、登录、核心链路冒烟（任务④）。
- 版本号/versionCode 由 `scripts/release/set-version.sh` 统一回写（本包禁止改 Android 版本号）。

---

## 2. Windows（Authenticode 代码签名）

### 2.1 当前有什么（证据）

- 签名钩子：`scripts/win-sign.ps1`
  - fail-closed：缺 `WINDOWS_CERT_PFX_BASE64`（或 `WINDOWS_CERT_PFX_PATH`）/`WINDOWS_CERT_PASSWORD`
    且未显式 `-AllowUnsigned` 时退出 3（`:137-145`）；`-AllowUnsigned` 仅显式跳过并警告"发布阻塞"（`:138-141`）。
  - 签名参数：`signtool sign /fd sha256` + 可选 RFC3161 时间戳 `/tr <url> /td sha256`（`:78-87`）；
    签名后 `signtool verify /pa /v`（`:174`）。
  - CI 推荐 base64 PFX 解码到临时文件、签名后清理（`:150-185`）。
- 既有内部包定性：`/home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-windows/README.md`
  标题"未签名"（`:1`）、"内部测试构建，不是公开发布"（`:3`）、"未做代码签名（无 EV/OV 证书），SmartScreen/杀软可能拦截"（`:4`）、
  首次运行需"更多信息→仍要运行"（`:38`）、"未签名…这不是公开发布包"（`:49`）。
- 本机探针：`pwsh`/`signtool` 均 NOT FOUND（`p3-sign-preflight-probe.txt` §4），Linux 无法执行该 ps1，仅静态核对。

### 2.2 缺什么

1. **EV 或 OV Authenticode 代码签名证书**（EV 通常绑定硬件 token/HSM；OV 为 PFX 文件）与密码；
   仓库/本机无 `*.pfx/*.p12`，无 `WINDOWS_CERT_*` 环境变量。
2. **Windows 构建/签名机**（Windows SDK 的 `signtool.exe`）与待签 NSIS `.exe`/WiX `.msi`（当前 0.6.0 为未签名内部包）。
3. 可选但强烈建议：RFC3161 时间戳服务 URL（如 `http://timestamp.digicert.com`），保证证书过期后签名仍可验证。
4. 签名后真机安装、SmartScreen、企业 AppLocker/WDAC、升级路径冒烟。

### 2.3 怎么补

```powershell
# Windows 构建机 / CI（PowerShell）
# 1) 配置凭据（CI 用 Secrets；本地可用 PFX 路径）
$env:WINDOWS_CERT_PFX_BASE64 = "<base64-of-pfx>"   # 或 $env:WINDOWS_CERT_PFX_PATH = "C:\secrets\wxlike.pfx"
$env:WINDOWS_CERT_PASSWORD   = "<pfx-password>"
$env:WINDOWS_TIMESTAMP_URL   = "http://timestamp.digicert.com"
# 2) 真签（脚本内部 signtool sign + verify）
pwsh -File scripts/win-sign.ps1 -Path ui/src-tauri/target/release/bundle/nsis/WxLike_0.6.0_x64-setup.exe
# 3) 评审命令组装（不执行）
pwsh -File scripts/win-sign.ps1 -Path installer.exe -DryRun
# 显式跳过（仅内部测试，产物仍未签名、发布阻塞）
pwsh -File scripts/win-sign.ps1 -Path installer.exe -AllowUnsigned
```

### 2.4 需要谁提供什么凭据

| 凭据/材料 | 提供方 | 注入/存放方式 | 禁止事项 |
|---|---|---|---|
| EV/OV 代码签名证书（PFX 或 HSM/token） | 发布负责人/采购 | CI Secret `WINDOWS_CERT_PFX_BASE64` 或 Windows 构建机证书库 | 禁止把 PFX/密码入库 |
| PFX 密码 | 证书所有者 | `WINDOWS_CERT_PASSWORD`（CI Secret） | 禁止明文写脚本 |
| 时间戳服务 URL | 发布/运维 | `WINDOWS_TIMESTAMP_URL`（可公开） | — |
| Windows 构建机 + signtool | Windows CI owner | runner/专用机 | 不得在 Linux 声称已签名 |
| 真机安装/升级冒烟 | 测试负责人 | 留截图/日志 | 未签名包不得称公开发布 |

### 2.5 验收标准

- `signtool verify /pa /v` 退出 0，签名者主题与采购证书一致，带 RFC3161 时间戳。
- 干净 Windows 机器首次安装不再出现"未知发布者"（OV 仍可能有 SmartScreen 信誉提示，EV 通常即时信誉）。
- 未完成签名前，0.6.0 包继续保持 README 的"未签名/内部测试"声明，**不得**改写成发布件。

---

## 3. macOS（Developer ID 签名 + 公证）

### 3.1 当前有什么（证据）

- 签名/公证脚本：`scripts/mac-sign-notarize.sh`
  - fail-closed：真实模式缺 `APPLE_SIGNING_IDENTITY` 且未 `--allow-adhoc` 时退出 3（`:288-298`），不静默降级 ad-hoc。
  - 显式 ad-hoc：`--allow-adhoc` 打印"AD-HOC，未公证；发布阻塞"（`:184-198`、`:280-286`）。
  - 真签 + 公证链路：Hardened Runtime + 时间戳 `codesign --options runtime --timestamp`（`:205-206`）、
    `codesign --verify`（`:209`）、DMG 签名（`:223`）、`notarytool submit --wait`（`:235`）、
    `stapler staple/validate`（`:238-239`）、`spctl -a -vvv -t install`（`:242-243`）。
  - 公证凭据二选一：方案 a `APPLE_ID + APPLE_APP_SPECIFIC_PASSWORD + APPLE_TEAM_ID`（`:232-233`）；
    方案 b App Store Connect API Key `APPLE_NOTARYTOOL_KEY + APPLE_NOTARYTOOL_KEY_ID + APPLE_NOTARYTOOL_ISSUER`（`:227-230`）。
  - `--dry-run` 在 Linux 可跑（只打印命令、secret 打码、不执行）。
- 配套：`scripts/mac-verify.sh`（签名/公证校验）、`scripts/mac-config-check.sh`（只读校验 `tauri.macos.conf.json`）。
- 既有内部包定性：`/home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-macos/wxlike-macos-0.6.0-44fb971/SIGNING.txt`
  记录 `flags=0x2(adhoc)`、`TeamIdentifier=not set`、universal `x86_64 arm64`；
  同目录 `README.md`：ad-hoc/未公证（`:1,3-5`）、`spctl` 评估被拒（`:58`）、"不得作为正式公开发布物分发"（`:72`）。
- 本机探针（`p3-sign-preflight-probe.txt`）：
  - `bash scripts/mac-sign-notarize.sh --app /tmp/p3-x.app --dmg /tmp/p3-x.dmg --dry-run` → **exit 0**，打印完整计划命令（未执行）；
  - 真实模式缺凭据 → **exit 3**（fail-closed 闸门实测）；
  - Linux 无 `codesign/notarytool`，`--allow-adhoc` 实跑在 `codesign` 处 exit 127（符合预期：ad-hoc 需 macOS）。

### 3.2 缺什么

1. **Apple Developer Program 账号**与 **Developer ID Application 证书**（导出为 P12，含私钥）；
   本机/仓库无 `.p12/.cer/.mobileprovision`，无 `APPLE_*` 环境变量。
2. **公证凭据**：方案 a Apple ID + App-specific password + Team ID；或方案 b App Store Connect API Key（推荐 CI）。
3. **macOS 构建/签名机**（`codesign`、`xcrun notarytool`、`stapler`、`spctl`）与待签 `.app`/`.dmg`；
   当前 0.6.0 是在 Darwin runner 上产出的 ad-hoc 内部包（见 SIGNING.txt 头部 Runner），本 Linux vm 无法签名。
4. 公证通过、票据装订、`spctl` 评估、干净 Mac 首次打开与升级冒烟。

### 3.3 怎么补

```bash
# macOS 构建机 / CI（macos-latest）
# 1) 导入 Developer ID 证书（CI：base64 P12 解码到钥匙串；本机可直接导入）
export APPLE_SIGNING_IDENTITY="Developer ID Application: WxLike Ltd (ABCDE12345)"
export APPLE_CERTIFICATE_P12_BASE64="<base64-of-p12>"
export APPLE_CERTIFICATE_PASSWORD="<p12-password>"
# 2a) 公证方案 a（Apple ID 专用密码）
export APPLE_ID="you@example.com" APPLE_APP_SPECIFIC_PASSWORD="xxxx-xxxx-xxxx-xxxx" APPLE_TEAM_ID="ABCDE12345"
# 2b) 或方案 b（App Store Connect API Key，CI 推荐）
export APPLE_NOTARYTOOL_KEY="<p8-content>" APPLE_NOTARYTOOL_KEY_ID="KEYID" APPLE_NOTARYTOOL_ISSUER="ISSUER-ID"
# 3) 真签 + 公证 + 装订 + spctl（脚本 fail-closed）
bash scripts/mac-sign-notarize.sh \
  --app ui/src-tauri/target/release/bundle/macos/WxLike.app \
  --dmg ui/src-tauri/target/release/bundle/dmg/WxLike_0.6.0_universal.dmg
# 4) 独立复核
codesign -dv --verbose=4 WxLike.app
xcrun notarytool log <submission-id> --key-id ... --issuer ...
xcrun stapler validate WxLike_0.6.0_universal.dmg
spctl -a -vvv -t install WxLike.app
# 评审命令组装（Linux 可跑，不执行）
bash scripts/mac-sign-notarize.sh --app /tmp/x.app --dmg /tmp/x.dmg --dry-run
```

### 3.4 需要谁提供什么凭据

| 凭据/材料 | 提供方 | 注入/存放方式 | 禁止事项 |
|---|---|---|---|
| Apple Developer Program 团队 / Team ID | Apple 账号管理员 | `APPLE_TEAM_ID` | 禁止共享主账号密码 |
| Developer ID Application 证书 + 私钥(P12) | 证书所有者 | CI `APPLE_CERTIFICATE_P12_BASE64`/`PASSWORD` 或 macOS 钥匙串 | 禁止入库、禁止导出无密码私钥外传 |
| App-specific password 或 Notary API Key | Apple 账号管理员 | `APPLE_APP_SPECIFIC_PASSWORD` 或 `APPLE_NOTARYTOOL_*` | 禁止用主账号密码做公证 |
| macOS 构建机 + Xcode CLT | macOS CI owner | macos-latest runner / 专用 Mac | 不得在 Linux 声称已签名/公证 |
| 干净 Mac 真机 Gatekeeper 冒烟 | 测试负责人 | 留截图/日志 | 未公证前不得称公开发布 |

### 3.5 验收标准

- `codesign -dv` 显示 `Developer ID Application`（非 `adhoc`）、`TeamIdentifier` 正确；
- `notarytool submit` 状态 `Accepted`，`stapler validate` 通过，`spctl -a -t install` 退出 0；
- 干净 Mac 首次双击 `.dmg`/`.app` 无 Gatekeeper 拦截（或仅正常的"来自互联网"确认）。
- 未完成前，0.6.0 ad-hoc 包继续保持"内部测试、未公证"声明，**不得**改写为发布件。

---

## 4. iOS（附带提示，非本次三平台硬指标）

- `apps/mobile-ios` 仅有 Swift 源码与 XcodeGen `project.yml`，无 `.xcodeproj`，从未编译/签名/出 IPA
  （`artifacts/agent-reports/release-report.md` §7）。
- 解除条件：macOS + Xcode + XcodeGen 生成工程、Apple 开发团队、Provisioning Profile/证书、
  `xcodebuild` 归档与导出；在完成前不得宣称 iOS 可发布。

## 5. 发布前统一自检（每平台都要过）

1. 产物来源可追溯：构建 commit = `66d9278`（或 owner 后续提交），记录 `sha256sum` 与构建机/时间。
2. 签名状态与 README/SIGNING.txt 声明一致：未签名/ad-hoc/未公证/debug 必须显式标注"内部测试"。
3. 密钥只在 CI Secret/钥匙串/离线保险柜，仓库 `git status` 不得出现 `.jks/.p12/.pfx/keystore.properties`。
4. 真机冒烟解除任务④ BLOCKED（`adb devices` 为 `device`、macOS/Windows 真机安装启动留证）。
5. 版本号单一真源由 `scripts/release/set-version.sh` + `version-lint.sh` 管理；本包未改任何版本号。
6. 本包只产出文档与只读探针，**未执行 `git add/commit/push`**，提交权在编排者/owner。

## 6. 复现命令索引

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill
# 签名脚本探针（dry-run / fail-closed；原始输出见 artifacts/agent-reports/p3-sign-preflight-probe.txt）
bash scripts/mac-sign-notarize.sh --app /tmp/p3-x.app --dmg /tmp/p3-x.dmg --dry-run
mkdir -p /tmp/p3-x.app && bash scripts/mac-sign-notarize.sh --app /tmp/p3-x.app; echo "exit=$?"   # 期望 3
# 凭据/证书盘点（应为空）
find . -path ./target -prune -o -path '*/build/*' -prune -o \
  \( -name '*.jks' -o -name '*.keystore' -o -name '*.p12' -o -name '*.pfx' -o -name '*.cer' \) -print
env | grep -E '^(WXLIKE_KEYSTORE|ANDROID_KEYSTORE|WINDOWS_CERT|APPLE_)' || echo "(无签名凭据环境变量)"
# 既有内部包签名声明
sed -n '1,6p' /home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-windows/README.md
sed -n '1,6p' /home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-macos/README.md
```
