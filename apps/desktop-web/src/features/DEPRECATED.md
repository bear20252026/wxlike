# DEPRECATED —— 旧 Web 壳功能目录（`src/features/**`）

> 标记时间：2026-12-09（分支 `r2/docs`，基准提交 `f79cbe5`）
> 机检标记：本文件与 `apps/desktop-web/index.html` 顶部的 `@deprecated-old-ui` 注释成对出现。
> 退役台账与删除边界：**`docs/old-ui-retirement.md`**（先读它，再动任何文件）。

## 1. 这是什么

本目录（`src/features/**`，基准时 **116 个文件**，含 23 个 `*.test.*`）是**旧 Web 壳**
（`apps/desktop-web/index.html` → `src/main.tsx` → `src/app.tsx`）的各域页面与 API 参考实现：

`auth / calls / chat / commerce / contacts / content / discover / files / mini / search / settings / shared / video`。

它与新桌面壳 `src/win/**`（入口 `win.html` → `src/win/main.tsx`）是**两套并行实现**。
打包进 Tauri 的窗口只加载新壳 `win.html`（见 `ui/src-tauri/tauri.conf.json:15`、
`ui/src-tauri/tauri.macos.conf.json:15`）；旧壳目前仅在 `vite dev` 根路径 `/` 与构建产物
`dist/index.html` 中仍可达，**尚未在 Vite 层收敛**（详见 `docs/old-ui-retirement.md` 第 2 节）。

## 2. 硬规则（克制标记，不做批量改动）

1. **不得在本目录新增功能、新增页面或新增 action 接线。** 新代码一律进 `src/win/`
   （页面）与 `src/win/service/`（领域服务 / `core-client` / 幂等 / 游标）。
2. **不得让 `src/win/**` 反向 import 本目录。** 基准时新壳对 `src/features/**` 的引用为 0
   （`grep -rn "features/" src/win` 无真实命中）；这条边界要保持。
3. **不要逐个文件加 `@deprecated` 注释、不要批量重命名/删除这 116 个文件。**
   目录级标记（本文件）+ `index.html` 顶部注释 + `docs/old-ui-retirement.md` 已是可评审、
   可机检的最小标记面；逐文件 JSDoc 可在真正启动删除时用脚本统一加，避免改动面过大。
4. 本目录文件**仍参与 `tsc --noEmit` 与 `vitest`**（`tsconfig.json` 的 `include: ["src"]`），
   在正式删除前必须保持编译与测试绿；不要为了“标记废弃”而改弱任何断言。

## 3. 哪些东西不能跟着本目录一起删（共享层）

`src/win/service/**` 仍依赖旧 `src/shell/` 下的三个共享模块，**它们不属于旧 UI 专属，
删除 `src/features/**` 时必须保留**（基准时的真实依赖，命令见退役文档第 5 节）：

- `src/shell/core-contract.ts`（`ACTIONS` 常量、`EventEnvelope`、`DomainError` 等纯契约，零 import）；
- `src/shell/adapters/index.ts`（`selectCore`，及其 `tauri-core` / `fixture/fixture-core` /
  `unavailable-core` / `platform/port` 依赖）；
- `src/shell/cursor-store.ts`（事件游标存储，仅依赖 `core-contract` 类型）。

其余旧壳专属文件（`src/app.tsx`、`src/main.tsx`、旧 `src/shell/app-shell.tsx`、`store.tsx`、
`router.tsx`、`ui.tsx`、`hooks.ts`、`platform/*`、`actions-registry.ts`、`domain-injection.ts`、
`server-setup.tsx`、`src/lib/**` 等）的归属与删除顺序，以 `docs/old-ui-retirement.md`
的“零引用可达性”判定为准，**不要凭目录名整目录删除**。

## 4. 什么时候可以删

只有同时满足 `docs/old-ui-retirement.md` 第 4、6 节的条件（HTML/Vite 入口收敛、
`check:host` 与 CI 守卫同步、旧测试与 `src/test/helpers.tsx` 清理、共享层先剥离、
`OldUiRetirementTest` 仍绿、`known-gaps.json` 的 `OLD-UI-RETIREMENT` 按 `close_when` 关闭）
之后，才允许按“零引用”逐文件删除。**在那之前，本目录只作为参考实现保留。**

## 5. 机检

```bash
cd apps/desktop-web
# 1) 目录标记存在
test -f src/features/DEPRECATED.md && echo OK
# 2) 旧 HTML 入口带机检标记
grep -q "@deprecated-old-ui" index.html && echo OK
# 3) 新壳不得反向依赖本目录（期望无输出）
grep -rn "from ['\"][^'\"]*features/" src/win --include="*.ts" --include="*.tsx"
```
