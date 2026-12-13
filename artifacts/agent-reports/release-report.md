# 发布工程与安全前置轨 —— 交付报告

- 轨道：发布工程与安全前置（版本单一真源 / Android release 签名接线 / 本地发布门禁 / 产物校验 / workflow patch）
- 工作树：`/home/user/Doubao/chats/38455306599034882/wt/prefill`（分支 `build/prefill-server`）
- 日期：2026-12-12（UTC+8）
- 边界：只碰构建/脚本/文档；**未改任何 UI 与业务逻辑**；**未做任何 git 写操作**（无 add/commit/push）；**未写入任何真实密钥**；本机无 Android SDK/NDK/JDK，**未伪造 Android 构建结果**。

---

## 0. 结论速览

| 验收维度 | 状态 | 证据 |
|---|---|---|
| 版本是否单一真源、脚本能发现不一致 | ✅ 已完成并真跑 | `version-lint.sh` 基线 PASS；人为漂移 exit 1（见 §2.3） |
| 签名是否从环境/属性文件读取、不写密钥 | ✅ 已接线（静态） | `app/build.gradle.kts` 读 `WXLIKE_KEYSTORE_*`/`keystore.properties`，缺项 release 明确失败、debug 不受影响；无真实密钥 |
| 门禁是否失败时 exit 非 0（非打印 PASS） | ✅ 已验证 | fail-fast、`--only` 非法值 exit 2、负测 exit 1；见 §3 |
| 产物校验对现有 0.6.0 包真跑通 | ✅ 两个目录均 PASS | windows PASS=6、macos PASS=7；负测 5 类均 exit 1/2（§4） |
| BLOCKED 项是否说明缺什么 | ✅ 见 §7 | 签名证书、Apple 公证、workflow scope、真机冒烟、iOS 工程 |

**重要事实（不粉饰）**：

1. **Android 与桌面是有意分轨**：桌面主轨 `0.6.0`，Android 独立轨 `0.5.2 (versionCode=7)`。该差异已在 `scripts/release/platforms.json` 显式声明（`android.enforce=true` + `note`），`version-lint` 每次运行都打印三条平台轨，**不是静默放过**；轨内各源当前无漂移。
2. **Android release 签名产物本机无法产出**：无 SDK/NDK/JDK、`jniLibs` 为空，签名配置仅经 grep/括号平衡静态核对，**必须在 CI 首次真实编译验证**（§6）。
3. **macOS 0.6.0 包是 ad-hoc 签名、未公证**；Windows 0.6.0 包**未签名**。二者均为内部测试包，不是公开发布物，`verify-artifacts.sh` 只校验证据自洽，不改变分发性质。
4. 全量 `preflight.sh` 顺序运行时，`version/bindings/tsc/vitest` 均真实 PASS；`cargo` 步骤在共享 worktree 被**并行代理的 cargo 进程占用 target 文件锁**阻塞（环境竞争，非脚本缺陷）。已用独立 `CARGO_TARGET_DIR` 单独复跑 cargo 步骤 PASS（§3.4）。

---

## 1. 交付清单

### 1.1 新增文件

| 路径 | 作用 |
|---|---|
| `VERSION` | 桌面主发布轨权威版本（首行非注释 `0.6.0`） |
| `scripts/release/platforms.json` | 平台映射表（desktop/android/ios + exempt 清单 + 显式分轨说明） |
| `scripts/release/version-lint.sh` / `version-lint.mjs` | 版本校验入口与实现；不一致 exit 1 |
| `scripts/release/set-version.sh` / `set-version.mjs` | 幂等回写各源，改完自动跑 version-lint |
| `scripts/release/preflight.sh` | 本地发布门禁（fail-fast、计时、`--only`、`SKIP_SLOW`、wasm 白名单） |
| `scripts/release/verify-artifacts.sh` | 产物校验（SHA256SUMS/版本/README/签名声明） |
| `apps/mobile-android/keystore.properties.example` | 签名属性模板（仅占位口令，无真实密钥） |
| `docs/release/workflow-patch-android-release.md` | 待用户 push 的 `android-release.yml` 完整 YAML + workflow scope 授权说明 |
| `docs/release/gitignore-keystore.patch.txt` | 待 owner 应用的 `.gitignore` 补丁（`.gitignore` 不在本轨独占清单） |

### 1.2 修改文件（均在独占清单内）

| 路径 | 改动 |
|---|---|
| `apps/mobile-android/app/build.gradle.kts` | 新增 `signingConfigs.release`（env/属性文件读取）、release 缺签名材料时 `taskGraph.whenReady` 明确失败、`isShrinkResources=true`、显式选择 universal ABI（`splits.abi.isEnable=false` + 切换模板） |
| `apps/mobile-android/app/proguard-rules.pro` | 保留 `uniffi.wxlike_ffi.**`、`com.sun.jna.**`、`com.wxlike.mobile.**`、native 方法、注解/泛型属性；去重整理 |
| `apps/mobile-android/gradle.properties` | 追加 release 签名读取优先级的注释模板（无密钥） |

> `apps/mobile-android/build.gradle.kts`（根工程插件声明）经核对无需改动，保持原样。
> 桌面五处源（`apps/desktop-web/package.json`、`ui/src-tauri/tauri.conf.json`、`tauri.macos.conf.json`、`ui/src-tauri/Cargo.toml`、关于页机制）**未被本轨手工改写**（当前已一致）；`set-version.sh` 具备回写能力，仅以 `--dry-run` 与 `/tmp` fixture 验证，未对真实仓库源文件落盘。

### 1.3 版本位置盘点（全量）

| 平台/位置 | 当前值 | 性质 |  lint 处理 |
|---|---|---|---|
| `VERSION` | `0.6.0` | 桌面主轨权威 | 权威源 |
| `apps/desktop-web/package.json` | `0.6.0` | 桌面源 | enforce |
| `ui/src-tauri/tauri.conf.json` | `0.6.0` | 桌面源 | enforce |
| `ui/src-tauri/tauri.macos.conf.json` | `0.6.0` | 桌面源（曾在 7d03948 误留 0.5.1，44fb971 修复） | enforce |
| `ui/src-tauri/Cargo.toml`（`wxlike-ui`） | `0.6.0` | 桌面 Rust 壳，运行时 `app.info` 权威 | enforce |
| `apps/desktop-web/src/win/pages/settings/settings-real.tsx` | 机制 `VITE_APP_VERSION`（无硬编码版本） | 关于页运行时取 package.json 注入值，桥可用时优先 `app.info` | `contains` 机制校验 |
| `ui/src-tauri/Cargo.lock`（`wxlike-ui` 条目） | `0.6.0` | cargo 生成文件 | enforce（可选源；set-version 不直接改，提示 `cargo update -p wxlike-ui`） |
| `apps/mobile-android/app/build.gradle.kts` `versionName` | `0.5.2` | **Android 独立轨** | enforce（`platform:android.version`） |
| 同上 `versionCode` | `7` | Android 整数版本，只增 | enforce（`platform:android.versionCode`） |
| `apps/mobile-ios/WxlikeMobile/Resources/Info.plist` | `0.1.0` / build `1` | iOS 脚手架，无 Xcode 工程、从未构建 | **disabled**（仅盘点告警，不令 lint 失败） |
| 根 `Cargo.toml` | `0.1.0` | Rust workspace 内部 crate 版本，非产品版本（CHANGELOG 已声明不变） | exempt |
| `apps/admin/package.json` | `0.1.0` | 内部管理端 | exempt |
| `packages/mini-sdk/package.json` | `0.1.0` | 内部 SDK | exempt |
| `crates/**/Cargo.toml` | `0.1.0`（个别依赖版本如 rtc 的 0.15/0.3/0.10 是依赖声明） | workspace 内部 crate | exempt |
| `apps/mobile/ios/Runner/Info.plist` | `$(FLUTTER_BUILD_NAME)` | 已退役 Flutter 壳占位；现行 iOS 壳为 `apps/mobile-ios` | exempt |
| 根 `README.md` | 无硬编码产品版本 | 版本以 VERSION/platforms.json 为准 | exempt |
| `deliverable-0.6.0-windows/`、`deliverable-0.6.0-macos/`（仓库外） | `0.6.0` | 已产出内部测试包 | 由 `verify-artifacts.sh` 校验 |

---

## 2. 版本单一真源：真实运行输出

### 2.1 现状首跑 `version-lint.sh`（基线，exit 0）

命令：`bash scripts/release/version-lint.sh`

```text
== WxLike 版本单一真源校验 ==
仓库根      : /home/user/Doubao/chats/38455306599034882/wt/prefill
主发布轨    : desktop = 0.6.0 (VERSION)
平台轨声明  :
  [enforce ] desktop  track=desktop  expected=0.6.0
             说明: 桌面主发布轨（Windows/macOS）。五处源：package.json、tauri.conf.json、tauri.macos.conf.json、ui/src-tauri/Cargo.toml、关于页运行时机制（不硬编码版本，由 package.json 经 vite/vitest 注入 VITE_APP_VERSION，运行时再以 app.info/Cargo.toml 为权威）。
  [enforce ] android  track=android  expected=0.5.2 (versionCode=7)
             说明: 有意分轨：Android 原生壳（apps/mobile-android，namespace com.wxlike.mobile）独立版本线，不跟随桌面 0.6.0。每次发版必须同时升 versionName 与 versionCode（versionCode 只增不减）。当前 0.5.2/7 为 debug 验收包；release 签名接线见 apps/mobile-android/app/build.gradle.kts 与 docs/release/workflow-patch-android-release.md。
  [disabled] ios      track=ios      expected=0.1.0
             说明: 脚手架状态（enforce=false，仅盘点告警）：apps/mobile-ios 只有 Swift 源码 + project.yml（XcodeGen），无 macOS/Xcode 生成的 .xcodeproj，从未编译/签名/出 IPA（见 apps/mobile-ios/NOT_BUILT.md）。待 iOS 工程在 macOS 落地并可构建后，把 enforce 改为 true 并接入 set-version。

-- 源校验 --
[PASS] desktop desktop-package-json         apps/desktop-web/package.json
         actual=0.6.0 expected=0.6.0
[PASS] desktop desktop-tauri-conf           ui/src-tauri/tauri.conf.json
         actual=0.6.0 expected=0.6.0
[PASS] desktop desktop-tauri-macos-conf     ui/src-tauri/tauri.macos.conf.json
         actual=0.6.0 expected=0.6.0
[PASS] desktop desktop-tauri-cargo          ui/src-tauri/Cargo.toml
         actual=0.6.0 expected=0.6.0
[PASS] desktop desktop-about-mechanism      apps/desktop-web/src/win/pages/settings/settings-real.tsx
         actual=present expected=present
[PASS] desktop desktop-tauri-cargo-lock     ui/src-tauri/Cargo.lock
         actual=0.6.0 expected=0.6.0
[PASS] android android-version-name         apps/mobile-android/app/build.gradle.kts
         actual=0.5.2 expected=0.5.2
[PASS] android android-version-code         apps/mobile-android/app/build.gradle.kts
         actual=7 expected=7
[PASS] ios     ios-info-plist-version       apps/mobile-ios/WxlikeMobile/Resources/Info.plist
         actual=0.1.0 expected=0.1.0
[PASS] ios     ios-info-plist-build         apps/mobile-ios/WxlikeMobile/Resources/Info.plist
         actual=1 expected=1

RESULT: PASS — 8 个强制源一致；2 个 disabled/可选项仅报告。
注意: disabled 平台（如 iOS 脚手架）未参与强制一致性，属显式声明而非静默放过。
```

**对“当前不一致项”的如实说明**：跨轨差异 `desktop 0.6.0` vs `android 0.5.2` 是**有意分轨**，已在 `platforms.json` 的 `android.note` 与本报告 §1.3 显式声明，lint 每次打印三条轨；轨内（desktop 六源、android 两源）当前全部一致。iOS `0.1.0` 为未构建脚手架，`enforce=false` 仅盘点。不存在未声明的静默漂移。

### 2.2 `set-version.sh --dry-run`（不写盘，真实输出）

桌面 `0.6.1`：

```text
== set-version: 0.6.1 (platform=desktop, dry-run) ==
-- desktop 主轨 -> 0.6.1
  [dry-run] 将写入 VERSION
  [dry-run] 将写入 apps/desktop-web/package.json (package.json version)
  [dry-run] 将写入 ui/src-tauri/tauri.conf.json (tauri.conf.json version)
  [dry-run] 将写入 ui/src-tauri/tauri.macos.conf.json (tauri.macos.conf.json version)
  [dry-run] 将写入 ui/src-tauri/Cargo.toml (ui/src-tauri/Cargo.toml package version)
  提示: ui/src-tauri/Cargo.lock 的 wxlike-ui 条目为生成文件，本脚本不直接改；
        若 lint 报告其不一致，请在 ui/src-tauri 下执行 `cargo update -p wxlike-ui` 后提交。
dry-run 完成：未写盘，跳过自动 lint。去掉 --dry-run 执行真实回写。
```

Android `0.5.3`（未显式 code，自动 +1：7→8）：

```text
== set-version: 0.5.3 (platform=android, dry-run) ==
-- android 独立轨 -> 0.5.3
  [dry-run] 将写入 scripts/release/platforms.json (android 0.5.3 / code 8)
  [dry-run] 将写入 apps/mobile-android/app/build.gradle.kts (versionName=0.5.3, versionCode=8)
dry-run 完成：未写盘，跳过自动 lint。去掉 --dry-run 执行真实回写。
```

非法版本 `0.6` 被拒（exit 2）：`[FATAL] 版本号不符合 semver（x.y.z）: 0.6`。

### 2.3 端到端 fixture（/tmp 最小镜像，真实写盘 + 漂移检测 + 幂等）

为不污染真实仓库，在 `/tmp/wxlike-rel-fixture2` 搭最小源树验证：

1. 基线 lint：`RESULT: PASS`（exit 0）。
2. 人为把 `package.json` 改成 `0.9.9`：lint **exit 1**，输出
   `[FAIL] desktop desktop-package-json ...` 与 `RESULT: FAIL — 1 个强制源不一致`。
3. `set-version.sh 0.7.0 --platform all` 真实写盘 7 个目标文件并自动跑 lint；
   脚本**不直接改 Cargo.lock**，故 lint 如实报 `desktop-tauri-cargo-lock` 不一致（这是预期的生成文件提示，非假绿）。
4. 模拟 `cargo update` 把 fixture 的 Cargo.lock 升到 0.7.0 后，lint 恢复 PASS。
5. **幂等**：再次执行同一命令，VERSION/各源均 `[unchanged]`；Android 同版本重跑**不会**重复自增 versionCode（修复了首版“同版本重复执行 code 8→9”的缺陷，现仅在版本变化时 +1）。
6. 显式 `--version-code 10` 生效；再传更低的 `--version-code 9` 被拒：
   `[FATAL] 回写失败: versionCode 只增不减：当前 10，目标 9`。

> 真实仓库未被 `set-version` 写盘（仅 dry-run）；桌面源 `git status` 无改动，已核对。

---

## 3. 本地发布门禁 `preflight.sh`：真实运行输出

脚本：`scripts/release/preflight.sh`，fail-fast、每步计时、`--only=a,b` 子集、`SKIP_SLOW=1`、`--help`。

### 3.1 fast 子集（version + bindings，exit 0）

命令：`bash scripts/release/preflight.sh --only=version,bindings`

```text
===== [version] 版本单一真源 version-lint =====
...（同 §2.1，RESULT: PASS）...
[PASS] version 完成（0s）

===== [bindings] 移动端绑定导出校验 verify-bindings --check-exports =====
== FFI 导出普查（--check-exports）==
期望导出 24 项（12 个符号 × 平台）；绑定语料文件 kotlin=1 swift=1
PASS: Round2 关键导出（CoreHandle token/outbox/secrets、WxlikeClient media 分片、OutboxSummary）均在生成绑定中。
[PASS] bindings 完成（1s）

== 门禁汇总 ==
  version   PASS
  bindings  PASS
通过=2 跳过=0 失败=0 总耗时=1s
RESULT: PASS（选中步骤均通过；被跳过项已显式标注，不代表全量发布验证）
```

### 3.2 参数与跳过逻辑（真实 exit code）

- `--only=bogus` → **exit 2**：`[FATAL] --only 含未知步骤: bogus（可选: version bindings tsc vitest cargo）`。
- `SKIP_SLOW=1 --only=tsc` → exit 0，打印 `[SKIP] tsc 因 SKIP_SLOW=1 跳过（slow 组）`。
- `SKIP_SLOW=1` 全量：version/bindings PASS，tsc/vitest/cargo 均 `[SKIP]`，汇总 `RESULT: PASS`（跳过项显式标注，不冒充全量验证）。

### 3.3 全量顺序运行（version/bindings/tsc/vitest 真实 PASS）

命令：`bash scripts/release/preflight.sh`（日志 `/tmp/preflight-full.log`）

- `[PASS] tsc 完成（17s）`（`apps/desktop-web` 本地 `tsc --noEmit`）。
- vitest 步骤先打印**显式白名单与原因**（当前 `packages/wasm-client` 无预构建 wasm）：

```text
[WHITELIST-SKIP] 显式排除 src/shell/adapters/wasm-core.test.ts
  原因: packages/wasm-client 无预构建 wasm（需先在仓库根执行 bash scripts/build-wasm.sh）。
  该测试在无预构建时必然失败，属前置缺失；此处白名单跳过并如实记录，不计入 PASS。
```

  随后 `vitest run --pool=vmThreads` 真实结果：

```text
 Test Files  34 passed (34)
      Tests  341 passed (341)
   Duration  98.86s (environment 52%, setup 35%, tests 10%, import 3%, worker 1%)
[PASS] vitest 完成（102s）
```

> 按任务要求固定使用 `--pool=vmThreads`（本机 forks/threads 曾出现 60s 握手超时）。白名单只排除无预构建必败的 `wasm-core.test.ts`，其余 34 个测试文件全部真实执行。

### 3.4 cargo 步骤：共享 target 锁竞争 + 独立目录复跑 PASS

全量顺序运行到 cargo 时，共享 worktree 的 `target/` 正被**并行代理**的 `cargo check -p wxlike-platform`、`cargo test -p wxlike-client`、`cargo test -p wxlike-server` 占用文件锁，preflight 的 cargo 如实停在 `Blocking waiting for file lock on build directory`（脚本不绕过锁、不伪造结果）。

为取得该步骤的真实 PASS 证据，用独立 target 目录复跑（不与并行代理争锁）：

命令：`CARGO_TARGET_DIR=/tmp/wxlike-pf-target bash scripts/release/preflight.sh --only=cargo`

```text
running 23 tests
test result: ok. 23 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.09s
running 3 tests
test result: ok. 2 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s
running 9 tests
test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.11s
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
[PASS] cargo 完成（133s）

== 门禁汇总 ==
  cargo     PASS
通过=1 跳过=0 失败=0 总耗时=133s
RESULT: PASS（选中步骤均通过；被跳过项已显式标注，不代表全量发布验证）
CARGO_PF_EXIT=0
```

> 说明：`cargo test -p wxlike-translation` 冷编译约 133s（独立 target），热缓存约 0.1s 级；任务描述“快”指测试本体快，冷编译耗时取决于本机。preflight 未给 cargo 设超时，避免误杀冷编译。

### 3.5 fail-fast 真实性

`run_step` 取步骤自身退出码（`${PIPESTATUS[0]}`，非 `tee` 的码），失败即打印末尾 40 行并 `exit 1`；`--only` 非法值 exit 2。负测见 §4.3（verify-artifacts 同构退出码机制）。

---

## 4. 产物校验 `verify-artifacts.sh`：对现有 0.6.0 包真跑

### 4.1 Windows 目录（exit 0，PASS=6）

命令：`bash scripts/release/verify-artifacts.sh /home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-windows`

```text
== WxLike 产物校验 ==
目录      : /home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-windows
平台      : windows
期望版本  : 0.6.0
目录名版本: 0.6.0

===== 1. SHA256SUMS 完整性 =====
--- sha256sum -c SHA256SUMS（cwd=.../deliverable-0.6.0-windows）---
wxlike-windows-0.6.0-7d03948/msi/WxLike_0.6.0_x64_en-US.msi: OK
wxlike-windows-0.6.0-7d03948/msi/WxLike_0.6.0_x64_zh-CN.msi: OK
wxlike-windows-0.6.0-7d03948/nsis/WxLike_0.6.0_x64-setup.exe: OK
wxlike-windows-0.6.0-7d03948/SHA256SUMS.txt: OK
[PASS] SHA256SUMS 全部匹配

===== 2. 文件名/清单版本号一致性（期望 0.6.0） =====
[PASS] 顶层目录名版本 0.6.0 与期望一致
[PASS] 清单内全部文件路径版本均为 0.6.0

===== 3. README =====
[PASS] README.md 存在且非空（4333 bytes）
[PASS] README.md 包含目标版本 0.6.0

===== 4. 平台签名/分发性质声明（windows） =====
[PASS] README.md 明确声明 Windows 包未签名（unsigned）

== 校验汇总 ==
PASS=6 FAIL=0
RESULT: PASS — 产物完整性、版本、README 与签名声明均符合内部测试包口径。
注意: PASS 仅代表本目录证据自洽；ad-hoc/未签名/未公证包仍不是公开发布物。
```

### 4.2 macOS 目录（exit 0，PASS=7）

命令：`bash scripts/release/verify-artifacts.sh /home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-macos`

```text
===== 1. SHA256SUMS 完整性 =====
... 13 项全部 OK（含 wxlike-macos-0.6.0-44fb971/SIGNING.txt、dmg、app.tar.gz、.app 内文件）...
[PASS] SHA256SUMS 全部匹配

===== 2. 文件名/清单版本号一致性（期望 0.6.0） =====
[PASS] 顶层目录名版本 0.6.0 与期望一致
[PASS] 清单内全部文件路径版本均为 0.6.0

===== 3. README =====
[PASS] README.md 存在且非空（6188 bytes）
[PASS] README.md 包含目标版本 0.6.0

===== 4. 平台签名/分发性质声明（macos） =====
--- wxlike-macos-0.6.0-44fb971/SIGNING.txt ---
WxLike macOS build evidence (ad-hoc)
...
[PASS] wxlike-macos-0.6.0-44fb971/SIGNING.txt 明确记录 ad-hoc 签名
[PASS] wxlike-macos-0.6.0-44fb971/SIGNING.txt 明确声明未公证（NOT notarized）

== 校验汇总 ==
PASS=7 FAIL=0
RESULT: PASS — 产物完整性、版本、README 与签名声明均符合内部测试包口径。
```

> 脚本只校验**根 SHA256SUMS 列出的活动产物**；macOS 目录内 `DEPRECATED-wxlike-macos-0.5.1-mislabeled-*` 归档子目录不在根清单中，不会被当作当前发布物，也不会误报其 0.5.1 版本。

### 4.3 失败路径负测（/tmp 最小 fixture，证明不是只跑 happy path）

| 注入故障 | 退出码 | 真实输出要点 |
|---|---|---|
| 篡改一个文件（checksum 不符） | 1 | `asset.bin: FAILED` / `[FAIL] sha256sum -c 退出码 1` |
| Windows README 去掉 unsigned 声明 | 1 | `[FAIL] Windows 包缺少明确的“未签名/unsigned”声明` |
| macOS SIGNING.txt 去掉“未公证” | 1 | `[FAIL] SIGNING.txt 缺少“未公证 / NOT notarized”明确声明` |
| 期望版本传 9.9.9（漂移） | 1 | `[FAIL] 顶层目录名版本 1.2.3 != 期望 9.9.9` 等 |
| 目录不存在 | 2 | `[FATAL] 产物目录不存在: /tmp/no-such-dir` |

---

## 5. Android release 签名接线（静态核对，未伪造构建）

### 5.1 接线方式（`apps/mobile-android/app/build.gradle.kts`）

- 凭据来源优先级：环境变量 `WXLIKE_KEYSTORE_PATH / WXLIKE_STORE_PASSWORD / WXLIKE_KEY_ALIAS / WXLIKE_KEY_PASSWORD` 覆盖 `apps/mobile-android/keystore.properties`（键 `storeFile/storePassword/keyAlias/keyPassword`）。
- `signingConfigs.release` 仅在四项齐备且 storeFile 存在时填充；`buildTypes.release` 在材料齐备时绑定该 config。
- **缺材料时**：`gradle.taskGraph.whenReady` 检测到 release 打包/签名任务（`assemble*/bundle*/package*/sign*/install*` 且名字含 release）才抛 `GradleException`，给出 A（复制 example 填 properties）/B（环境变量）两种操作提示与 `keytool` 生成命令；**`assembleDebug` 等 debug 任务不受影响**（AGP 自动 debug key）。
- release 开启 `isMinifyEnabled=true` + `isShrinkResources=true`，规则在 `app/proguard-rules.pro`。
- ABI 策略：**当前选 universal 单 APK**（`splits.abi.isEnable=false`，三 ABI 合入一个包，内部侧载简单）；文件内附启用 ABI splits 的注释模板与取舍说明。
- `keystore.properties.example` 仅含 `CHANGE_ME_*` 占位，无真实密码。

### 5.2 静态核对结果（本机无 SDK/NDK/JDK）

- `build.gradle.kts` 花括号平衡 42/42；关键接线点 grep 命中（`signingConfigs`、`releaseSecret`、`releaseSigningReady`、`isShrinkResources`、`splits.abi.isEnable=false`、`taskGraph.whenReady`、`WXLIKE_KEYSTORE_*`）。
- proguard 关键保留命中：`uniffi.wxlike_ffi.**`、`com.sun.jna.**`、`com.wxlike.mobile.**`、`native <methods>`。
- **未执行 `gradle assembleRelease`**（本机无 Android SDK，且 `jniLibs` 为空）；不声称编译通过。首次 CI 真实编译需重点验证 AGP 8.7.3 DSL 名称、AAB 路径、`apksigner` 证书输出、shrinkResources 与 Compose/UniFFI 规则兼容性（见 workflow patch 文档 §3）。

### 5.3 待 owner 应用的 `.gitignore` 补丁

`.gitignore` 不在本轨独占清单，故未直接修改；补丁文本在 `docs/release/gitignore-keystore.patch.txt`，追加：

```gitignore
# Release 签名材料（真实口令/keystore 绝不入库；*.example 模板除外）
keystore.properties
*.jks
*.keystore
```

---

## 6. 待 CI 验证（本机无法完成）

1. **Android release 真实编译与签名**：需 Android SDK 35 / build-tools 35.0.0 / NDK 27.2.12479018 / JDK17 / Gradle 8.11.1，且 `crates/ffi/generated/kotlin` 与三 ABI `.so` 就绪；验证 `assembleRelease bundleRelease`、`apksigner verify`、release APK/AAB 产物。
2. **proguard + shrinkResources 实跑**：确认 UniFFI/JNA/Compose 资源未被误删，release 包安装后 CoreHandle/JNI 链路可用。
3. **`set-version.sh` 真实回写桌面源**：本轨仅 dry-run + fixture 验证；正式发版时由 owner 在干净工作树执行并跑 `version-lint`（Cargo.lock 需 `cargo update -p wxlike-ui`）。
4. **全量 `preflight.sh` 顺序跑通**：在无并行 cargo 争锁的干净环境复跑（本机共享 target 被并行代理占用，cargo 步已用独立 target 单独验证 PASS）。
5. **Windows/macOS 安装包真机冒烟**：CI 仅证明构建成功；安装、启动、Rail 交互、升级路径需内部测试机留证（Windows README §5.2、macOS README 均已声明未做真机冒烟）。

---

## 7. BLOCKED 项与解除条件

| BLOCKED 项 | 缺什么 | 如何解除 |
|---|---|---|
| Android release 签名产物 | 真实 release keystore（`.jks`）+ store/key 口令；本机无 SDK | owner 用 `keytool` 生成 keystore 并离线备份；本地放 `keystore.properties` 或 CI 配 4 个 Secrets（见 §8）；在 CI 跑 `android-release.yml` |
| macOS 正式公证/Developer ID | Apple Developer 账号、Developer ID Application 证书、App-specific password、公证凭证 | 申请 Apple Developer Program；CI 配置证书与 `notarytool` 凭据；当前 ad-hoc 包只能内部手动放行，**不得称公开发布** |
| Windows 代码签名 | EV/OV 代码签名证书（当前 README 明确“未签名”） | 采购证书并接入 `scripts/win-sign.ps1`/CI；在此之前保持“内部测试包”定性 |
| workflow 推送 | `gh` token 无 `workflow` scope，`.github/workflows/**` 推不上去 | owner 执行 `gh auth refresh -s workflow`，或用网页端粘贴 YAML，或用带 `workflow` scope 的 PAT（见 `docs/release/workflow-patch-android-release.md` §1） |
| Android/Windows/macOS 真机冒烟 | 真机/测试机与人工操作 | 内部测试机安装、启动、登录、Rail/聊天/升级冒烟并留证 |
| iOS 构建/签名/IPA | 无 macOS/Xcode、无 `.xcodeproj`（`apps/mobile-ios` 仅源码 + XcodeGen `project.yml`，见 `NOT_BUILT.md`）；无 Apple 签名团队 | 在 macOS 上 `xcodegen generate` + `xcodebuild` 验证，配置 Team/Provisioning，再把 `platforms.json` 的 `ios.enforce` 置 true 并接入 set-version |
| 公开发布分发 | 应用商店/分发渠道、合规材料（Play Console、隐私政策、数据安全表单等） | 上架流程另立轨道；本轨只保证内部测试包证据与门禁 |

---

## 8. 待用户 push 的 workflow patch

完整可落库 YAML 与授权步骤见 **`docs/release/workflow-patch-android-release.md`**。要点：

- 新增 `.github/workflows/android-release.yml`（`workflow_dispatch`，与现有 debug-only `mobile-apk.yml` 并存）。
- 从 GitHub Secrets 解码 `ANDROID_KEYSTORE_BASE64` 到 `$RUNNER_TEMP`，通过 `WXLIKE_KEYSTORE_*` 环境变量喂给 Gradle（不写 `keystore.properties`、不打印口令）。
- 步骤：checkout → JDK17 → Rust+Android targets → cargo-ndk → SDK/NDK → Gradle 8.11.1 → 生成绑定 → 编三 ABI `.so` → 暂存 jniLibs → 解码 keystore → `assembleRelease bundleRelease` → `apksigner verify` + SHA256 → 上传 APK/AAB/校验和。
- 所需 Secrets：`ANDROID_KEYSTORE_BASE64`、`ANDROID_KEYSTORE_PASSWORD`、`ANDROID_KEY_ALIAS`、`ANDROID_KEY_PASSWORD`。
- 授权：`gh auth refresh -s workflow`（或网页端/PAT）；**本轨未实际创建或修改任何 `.github/workflows/**` 文件**（token 无 scope，仅在 `docs/release/` 准备 patch 文本）。

---

## 9. 合规与红线自查

- **不伪造成功**：Android 未编译（明确标注静态核对 + 待 CI）；macOS ad-hoc/未公证、Windows 未签名均如实保留并由脚本强制声明；cargo 锁竞争如实说明并用独立目录补证。
- **不提交密钥**：仓库内只有 `keystore.properties.example` 占位；无 `keystore.properties`、无 `.jks`；`.gitignore` 补丁已备好。
- **无 git 写操作**：未执行 `git add/commit/push`；所有改动留在工作树由上层提交。
- **不越界**：未改 `crates/**`、`server/**`、`apps/desktop-web/src/**`（除脚本运行时读取）、`apps/mobile-android/**/ui/**`、`data/**`、`core/**`、`ui/**`、`docs/full-platform-delivery/**`；`git status` 核对本轨改动仅落在 §1.2/§1.1 清单内。
- **脚本可复跑**：所有脚本 `bash scripts/release/<name>.sh` 即可运行，退出码真实；`version-lint` 只读，`set-version` 默认 dry-run 之外才写盘且幂等。

---

## 10. 复现命令索引

```bash
# 版本单一真源
bash scripts/release/version-lint.sh
bash scripts/release/set-version.sh 0.6.1 --platform desktop --dry-run
bash scripts/release/set-version.sh 0.5.3 --platform android --dry-run

# 本地门禁
bash scripts/release/preflight.sh --only=version,bindings
SKIP_SLOW=1 bash scripts/release/preflight.sh
bash scripts/release/preflight.sh                       # 全量（注意共享 target 锁）
CARGO_TARGET_DIR=/tmp/wxlike-pf-target bash scripts/release/preflight.sh --only=cargo

# 产物校验（现有 0.6.0 包）
bash scripts/release/verify-artifacts.sh /home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-windows
bash scripts/release/verify-artifacts.sh /home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-macos
```
