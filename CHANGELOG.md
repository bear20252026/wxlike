# Changelog

本文件记录 WxLike 产品版本的变更。0.5.0 之前的发布说明见 `docs/release-0.4.2.md` 与 `docs/release-evidence.md`。

## [0.5.0] - 2026-12-12

本版本将桌面壳（`ui/src-tauri/tauri.conf.json`、`ui/src-tauri/tauri.macos.conf.json`）、前端包（`apps/desktop-web/package.json` 及其 `package-lock.json` 根版本）、桌面 Rust 壳包（`ui/src-tauri/Cargo.toml` 与 `ui/src-tauri/Cargo.lock` 的 `wxlike-ui` 条目）与 Android 原生壳（`apps/mobile-android/app/build.gradle.kts`：`versionName = "0.5.0"`、`versionCode = 5`）统一到 0.5.0；workspace 内部 crate 版本（根 `Cargo.toml` 的 `0.1.0`）与 `apps/admin` 包版本保持不变。

### 安全

- 新增 13 条代码级漏洞复核清单，并统一依赖漏洞口径差异（#483）。
- 收紧桌面端 CSP、关闭全局 Tauri 暴露面，并将 `win_control` 纳入应用锁策略（Q-21/Q-22）（#486）。
- 文件读/改操作改为句柄令牌校验，并落地根目录白名单（P0 Q-20/Q-25）（#487）。

### 正确性

- 钱包扣款与红包发放在同一数据库事务内幂等提交，消除重复扣款、重复发放（P0 IR-001，S-05/S-06）（#484）。

### 架构

- 入库 Phase 1 架构审计与目标设计文档（#480）。
- Android v2 原生壳按 ADR-007 全量平移入库（#481）。

### 依赖

- 升级 `apps/admin` 的 react-router-dom 至 7、vite 至 8，并移除存在漏洞的 esbuild（#485）。

### 工具链

- 前端 ESLint 警告清零，lint 门禁收紧为 `--max-warnings 0`（#482）。
