# Changelog

本文件记录 WxLike 产品版本的变更。0.5.0 之前的发布说明见 `docs/release-0.4.2.md` 与 `docs/release-evidence.md`。

## [0.5.0] - 2026-12-12

本版本将桌面壳（`ui/src-tauri/tauri.conf.json`、`ui/src-tauri/tauri.macos.conf.json`）、前端包（`apps/desktop-web/package.json` 及其 `package-lock.json` 根版本）、桌面 Rust 壳包（`ui/src-tauri/Cargo.toml` 与 `ui/src-tauri/Cargo.lock` 的 `wxlike-ui` 条目）与 Android 原生壳（`apps/mobile-android/app/build.gradle.kts`：`versionName = "0.5.0"`、`versionCode = 5`）统一到 0.5.0；workspace 内部 crate 版本（根 `Cargo.toml` 的 `0.1.0`）与 `apps/admin` 包版本保持不变。

### 安全

- 新增 13 条代码级漏洞复核清单，并统一依赖漏洞口径差异（#483）。
- 收紧桌面端 CSP、关闭全局 Tauri 暴露面，并将 `win_control` 纳入应用锁策略（Q-21/Q-22）（#486）。
- 文件读/改操作改为句柄令牌校验，并落地根目录白名单（P0 Q-20/Q-25）（#487）。
- 服务端媒体挂载改为默认拒绝的鉴权闸门（`media_session_gate`，33/33 路由匿名 oneshot 必须 401），profile 接口在 DB 查询前对匿名统一 401 并消除存在性枚举（existing/nonexistent/伪造 token 响应逐字一致），服务端日志经 `server/src/redact.rs` 脱敏 PII（Q-24/S-01/Q-27 服务端半边）（#488）。
- Android 侧强制 Keystore 密钥注入（`KeyStoreProvider`/`SecretsInjection`/`AndroidKeyStoreCacheKeyProvider`，AES-256-GCM 包裹 cache-key，8 个 JVM 单测；真机/仪器验证 NOT_IMPLEMENTED），收口 `app.state` 11 处 panic 面为 NOT_READY（Q-26），桌面日志经 `core_bridge/redact.inc` 脱敏并接入 keyring 四处（Q-23/Q-26/Q-27 桌面半边）（#490）。

### 正确性

- 钱包扣款与红包发放在同一数据库事务内幂等提交，消除重复扣款、重复发放（P0 IR-001，S-05/S-06）（#484）。
- 修复(groups)：建群幂等收敛为单事务 + 通用 idempotency 表 TTL（迁移 v16），S-04 闭合（#492）。

### 架构

- 入库 Phase 1 架构审计与目标设计文档（#480）。
- Android v2 原生壳按 ADR-007 全量平移入库（#481）。
- 入库 0.5.0 漏洞闭合表（A 套 Dependabot 13 条、B 套代码级 13 条、OSV 9 条三套口径建档；S-04 随后由 #492 闭合）（#491）。

### 依赖

- 升级 `apps/admin` 的 react-router-dom 至 7、vite 至 8，并移除存在漏洞的 esbuild（#485）。

### 工具链

- 前端 ESLint 警告清零，lint 门禁收紧为 `--max-warnings 0`（#482）。
- 产品版本统一 bump 至 0.5.0（tauri.conf / desktop-web / Android versionName+versionCode 等真值来源，#489）；C-11 Trivy 假门禁修复因 OAuth token 无 workflow scope 以 patch 形式交付（`docs/patches/C-11-trivy-real-gate/`），补丁尚未应用，当前 CI C9 仍为假门禁。
