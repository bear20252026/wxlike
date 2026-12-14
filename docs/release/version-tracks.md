# 版本分轨策略（0.6.0 收口核实）

> 本文档由 Task6（真实端到端冒烟 + 清双轨 + 版本收敛）核实补写。
> 机器可读的单一真源映射在 `scripts/release/platforms.json`，校验入口
> `bash scripts/release/version-lint.sh`（值一致）与
> `python3 scripts/release/check-version-convergence.py`（结构与策略）。

## 1. 三条版本轨

| 轨道 | 权威源 | 0.6.0 时的值 | 强制 | 说明 |
| --- | --- | --- | --- | --- |
| 桌面主轨 desktop | 根 `VERSION` | `0.6.0` | `enforce=true` | Windows/macOS 桌面壳。五处源：`apps/desktop-web/package.json`、`ui/src-tauri/tauri.conf.json`、`ui/src-tauri/tauri.macos.conf.json`、`ui/src-tauri/Cargo.toml`、关于页运行时机制（`VITE_APP_VERSION`，不硬编码）；`ui/src-tauri/Cargo.lock` 为可选生成源。 |
| Android 原生轨 android | `platforms.json` 的 `android.version/versionCode` | `0.5.2` / `7` | `enforce=true` | **有意分轨**：现行原生壳 `apps/mobile-android`（namespace `com.wxlike.mobile`）独立版本线，不跟随桌面 0.6.0。每次发版必须同时升 `versionName` 与 `versionCode`（versionCode 只增不减）。 |
| iOS 脚手架 ios | `platforms.json` 的 `ios.version/build` | `0.1.0` / `1` | `enforce=false` | `apps/mobile-ios` 仅有 Swift 源码 + project.yml，无 `.xcodeproj`，从未编译/签名/出 IPA（见 `apps/mobile-ios/NOT_BUILT.md`）。落地 macOS 构建后再把 enforce 置 true。 |
| Flutter 旧树 flutter-legacy | `apps/mobile/pubspec.yaml` | `1.0.0+1` | `enforce=false` | **退役但仍被 CI 构建的旧移动树**，见 §3。仅盘点告警，不与桌面/Android 轨对齐。 |

## 2. Android 为什么是 0.5.2 而不是 0.6.0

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

## 3. Flutter 旧树 `apps/mobile/` 的矛盾（待主代理决策）

- `apps/mobile/` 是 Flutter 旧移动实现（154 文件，`pubspec.yaml version: 1.0.0+1`），
  与现行原生 Kotlin 树 `apps/mobile-android/`（334 文件）是两套独立实现。
- `platforms.json` 的 `exempt` 注释称其为「已退役 Flutter 壳」，但
  `.github/workflows/ci.yml` 仍在构建其 APK（约 259、757–778 行），
  `release.yml` 约 72 行仍为其写签名 keystore；`docs/adr/ADR-30-native-mobile-shells.md`
  等文档也记录了迁移决策。
- 0.6.0 **不删除**该树：删除需同步改 `.github/**` 与 `ci/jobs/**`（Task6 禁改），
  且需主代理确认 CI 发布链路与文档承诺。当前以 `flutter-legacy` enforce=false
  盘点源把 `pubspec.yaml` 纳入 lint 输出，避免版本源完全无人校验。
- 处置选项：① 主代理拍板退役后，删 `apps/mobile/` 并移除 CI 构建/签名步骤
  （需走 CI 改动 + `ci/jobs/compose.py` 重新生成）；② 保留但在文档与 CI 中
  明确「旧树仅历史构建、不发布」；③ 继续维护（与 mobile-android 双轨并存，
  需明确版本与发布归属）。

## 4. 校验入口

```bash
bash scripts/release/version-lint.sh                 # 值一致（强制源不一致 exit 1）
python3 scripts/release/check-version-convergence.py # 结构/策略守卫
```

`ci/jobs/tests/test_release_version.py`（CI 权威，Task6 只读）另钉桌面四源
（tauri.conf / tauri.macos / package.json / package-lock）一致与 artifact 名派生。
