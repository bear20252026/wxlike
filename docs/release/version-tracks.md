# 版本分轨策略（0.6.0 收口核实）

> 本文档由 Task6（真实端到端冒烟 + 清双轨 + 版本收敛）核实补写。
> 机器可读的单一真源映射在 `scripts/release/platforms.json`；**唯一 release 版本校验入口**是
> `bash scripts/release/version-lint.sh`（实现：`scripts/release/version-lint.mjs`）：
> 它在同一进程内合并了原 `check-version-convergence.py` 的结构/策略守卫与源值校验
> （desktop 五源、android 分轨、flutter-legacy 盘点、分轨文档），并通过
> `cargo metadata --format-version 1 --locked` 读取 Rust 壳版本、校验 Cargo.lock 闭合（不加 `--offline`，以兼容 CI 冷缓存）。
> 旧 `python3 scripts/release/check-version-convergence.py` 已删除（#681 第 2 项之 3）。

## 1. 三条版本轨

| 轨道 | 权威源 | 0.6.0 时的值 | 强制 | 说明 |
| --- | --- | --- | --- | --- |
| 桌面主轨 desktop | 根 `VERSION` | `0.6.0` | `enforce=true` | Windows/macOS 桌面壳。五处源：`apps/desktop-web/package.json`、`ui/src-tauri/tauri.conf.json`、`ui/src-tauri/tauri.macos.conf.json`、`ui/src-tauri`（`cargo metadata` 读 `wxlike-ui` 版本，`--locked` 同时校验 `Cargo.lock` 闭合）、关于页运行时机制（`VITE_APP_VERSION`，不硬编码）。 |
| Android 原生轨 android | `platforms.json` 的 `android.version/versionCode` | `0.6.1` / `9`（2026-12-18 实测；0.6.0 收口时曾为 `0.5.2`/`7`） | `enforce=true` | **有意分轨**：现行原生壳 `apps/mobile-android`（namespace `com.wxlike.mobile`）独立版本线，不跟随桌面主轨。每次发版必须同时升 `versionName` 与 `versionCode`（versionCode 只增不减）。 |
| iOS 脚手架 ios | `platforms.json` 的 `ios.version/build` | `0.1.0` / `1` | `enforce=false` | `apps/mobile-ios` 仅有 Swift 源码 + project.yml，无 `.xcodeproj`，从未编译/签名/出 IPA（见 `apps/mobile-ios/NOT_BUILT.md`）。落地 macOS 构建后再把 enforce 置 true。 |
| Flutter 旧树 flutter-legacy | `archive/flutter-mobile/pubspec.yaml` | `1.0.0+1` | `enforce=false` | **已退役归档的 Flutter 参考壳**（原 `apps/mobile/` 已整体 `git mv` 到 `archive/flutter-mobile/`）；现行 Android CI 只构建 `apps/mobile-android`，见 §3。仅盘点告警，不与桌面/Android 轨对齐。 |

## 2. Android 版本分轨（0.6.0 收口时为 0.5.2/7；2026-12-18 实测已到 0.6.1/9）

> **2026-12-18 复核**：`scripts/release/version-lint.sh` 实测 `apps/mobile-android/app/build.gradle.kts`
> 为 `versionName=0.6.1`、`versionCode=9`，与 `platforms.json` 的 `android.version/versionCode` 一致（PASS）。
> 下文"0.5.2/7、debug 验收包"是 0.6.0 收口当时的历史描述；当前值以 `platforms.json` 与 gradle 为准。

Android 原生壳（`apps/mobile-android`）是独立交付线：0.6.0 范围冻结为
「桌面 + Android 核心 5 链路/会话持久化 + 服务端一致性 + 端到端冒烟」，
Android 侧仍处于 debug 验收包阶段（`versionName=0.5.2`、`versionCode=7`），
不与桌面发布号绑定。`platforms.json` 中 `android.enforce=true` 且
`versionRef=platform:android.version`，`version-lint` 会强制
`apps/mobile-android/app/build.gradle.kts` 的 `versionName/versionCode`
与表内一致；这是**有意分轨**，不是漏改。

发版时分别回写：

```bash
# 桌面主轨
bash scripts/release/set-version.sh 0.6.1 --platform desktop
# Android 独立轨（versionCode 默认 +1）
bash scripts/release/set-version.sh 0.5.3 --platform android
```

## 3. Flutter 旧树已归档到 `archive/flutter-mobile/`（2026-12-18 复核）

- 原 `apps/mobile/`（Flutter 旧移动实现，`pubspec.yaml version: 1.0.0+1`）已整体
  `git mv` 到 **`archive/flutter-mobile/`**（含 `pubspec.yaml`、`android/`、`ios/`、`lib/`、`test/`）。
  `ci/jobs/mobile-release/job.yml` 顶部注释明确记录了这次迁移与"−Dart"退役决策。
- 现行 Android CI 是 `.github/workflows/mobile-apk.yml`：它在 `apps/mobile-android`
  （Kotlin/Gradle 原生壳）上交叉编译 `libwxlike_ffi.so`、`gradle assembleRelease` 并校验签名，
  **不再构建 Flutter APK**；`release.yml` 也没有 Flutter keystore 步骤（其 line 72 是
  `Swatinem/rust-cache`）。`ci.yml` 中 `flutter/android/ios` 作业为 `if: false`
  （登记在 `ci/jobs/policy/disabled-jobs.json`）。
- `platforms.json` 的 `flutter-legacy` 条目 `enforce=false`，其 `sources` 仍指向旧路径
  `apps/mobile/pubspec.yaml`，故 `version-lint.sh` 会报一条 `[WARN] 源文件缺失`
  （disabled/可选项仅报告，不令 lint 失败）。该 warn 是已知的路径未同步：
  后续可把 `flutter-legacy` 的 `sources[].file` 改为 `archive/flutter-mobile/pubspec.yaml`
  或直接移除该盘点条目（属 `scripts/release/platforms.json` 数据维护，需发版/CI 域主确认）。
- 处置状态：Flutter 树为**冻结归档参考**，不参与现行构建与发布；若要彻底删除归档或清理
  `flutter-legacy` 盘点条目，需主代理拍板并同步 `.github/**`、`ci/jobs/**` 与本文档。

## 4. 校验入口

```bash
bash scripts/release/version-lint.sh          # 唯一入口：源值一致 + 结构/策略，失败 exit 1
bash scripts/release/version-lint.sh --json   # 机器可读报告（ok / sources / structural / failures）
```

合并说明（#681 第 2 项之 3）：原 `scripts/release/check-version-convergence.py`
的结构/策略检查已全部并入 `version-lint.mjs`，旧脚本删除：

- **源值校验**：`regex` / `contains` / `file_exists` / `cargo_metadata` 四类 source；
  Rust 壳 `ui/src-tauri` 不再用正则解析 `Cargo.toml`，改为
  `cargo metadata --format-version 1 --locked --manifest-path ui/src-tauri/Cargo.toml`
  读取官方 JSON 的 `wxlike-ui` 版本；`--locked` 校验 `Cargo.lock` 闭合
  （注意不能加 `--no-deps`，否则 `--locked` 不拦截根包版本与 lock 的漂移）。
  cargo 缺失、命令失败、JSON 解析失败、包缺失、锁不闭合均显式 FAIL，不静默跳过。
- **结构/策略检查**：desktop `enforce=true` / `versionRef=VERSION` / 五个必需 source id；
  android `enforce=true` / `versionRef=platform:android.version` / `version` 非空字符串与
  `versionCode` 整数类型 / `build.gradle.kts` 两处一致 / `note` 含「分轨」；
  flutter-legacy `enforce=false` 且登记 `apps/mobile/pubspec.yaml`；
  `docs/release/version-tracks.md` 存在且含 Android。
- 结构失败与源值失败统一汇总打印，任一失败即 exit 1；输出中的平台版本均动态取自
  `VERSION` / `platforms.json`，不再硬编码历史值。

`ci/jobs/tests/test_release_version.py`（CI 权威，Task6 只读）另钉桌面四源
（tauri.conf / tauri.macos / package.json / package-lock）一致与 artifact 名派生。
