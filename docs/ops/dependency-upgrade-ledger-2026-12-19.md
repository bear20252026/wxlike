# 依赖升降级台账（desktop-web / apps-admin / design-ui-v2-prototype）

- 生成日期：2026-12-19（Asia/Shanghai，UTC+8）
- 基线：`origin/main` = `93b6236`（2026-12-19 02:17 +0800）
- 覆盖工程：
  - `apps/desktop-web`（web 线，PR #600，squash `6a3c87f`）
  - `apps/admin`（gov 线，PR #599，squash `e88763d`）
  - `design/ui-v2/prototype`（gov 线，PR #599，squash `e88763d`）
- 核查方式：`npm view <pkg> version/peerDependencies/engines/dist-tags` 只读网络核查（2026-12-19），未在云主机安装依赖、未编译、未跑测试；`package.json` 声明版本与 `package-lock.json` 解析版本分别标注。
- 性质：**纯文档台账**。本 PR 仅新增本文件，不改动任何 `package.json` / `package-lock.json` / 源码 / 门禁。依赖的编译与测试结论以对应 CI run 为准（见第 5 节）。

---

## 1. 合并时间线（origin/main，2026-12-19）

| 时间 (+0800) | commit | PR | 线 | 主题 |
|---|---|---|---|---|
| 01:35 | `f978022` | #601 | core | 方向2 PG 纯 smoke + 双实例无状态测试、SendFlightGate 标注、rustls provider 迁移 |
| 01:48 | `c8c83cc` | #603 | security | 登记 CVE-2026-146838 镜像例外（libc6/libc-bin，到期 2027-01-18） |
| 02:03 | `6a3c87f` | **#600** | **web** | desktop-web 工具链升级：vite 8 / react 19.3 / vitest 5.1 / jsdom 31 / eslint 10.17 |
| 02:16 | `e242f7c` | #598 | rust | rust 线批次1：tokio/serde/rustls/hyper/wasm-bindgen/tauri + ui 宿主守卫对齐 |
| 02:16 | `b260b11` | #596 | android | 新增升级台账与官方兼容矩阵路线图（230a187 实测校正） |
| 02:17 | `e88763d` | **#599** | **gov** | audit-gov：enforce_admins 恢复方案/发布诊断/文档订正/dependabot + 前端升级（apps/admin、ui-v2/prototype）/issue 台账 |
| 02:17 | `93b6236` | #602 | android | AGP 9.5 / Kotlin 2.5 / SDK 37 栈 |

> 说明：#600 与 #599 为本台账的两个直接来源；#601/#603/#598/#596/#602 为同窗口并行合入的其他线提交，仅作时间线背景，不在本台账改动域内。

---

## 2. 三工程落地核对（origin/main `93b6236`）

状态图例：✅ 已达目标 / 与 latest 一致；⚠️ 有偏差或跨大版本候选；⏸ 不在本次升级范围（仅列候选）；⛔ 被兼容约束阻塞。

### 2.1 `apps/desktop-web`（#600 → `6a3c87f`，npm 项目，Node 22.23.4 / npm 10.9.9）

| 依赖 | 声明版本（main） | 目标版本 | 落地/状态 | 阻塞 / 备注 | 依据（2026-12-19 核查） |
|---|---|---|---|---|---|
| `vite` | `8.4.4` | 7.3.7→8.4.4 | ✅ 8.4.4（=latest） | Vite 8 迁移：`build.rollupOptions`→`build.rolldownOptions` | https://vite.dev/guide/migration |
| `react` | `19.3.1` | 19.2.6→19.3.1 | ✅ 19.3.1（=latest） | — | https://react.dev/blog/2026/09/09/react-19-3 |
| `react-dom` | `19.3.1` | 19.2.6→19.3.1 | ✅ 19.3.1（=latest） | — | 同上 |
| `@types/react` | `19.3.4` | 19.3 | ✅ 19.3.4（=latest） | — | npm view |
| `@types/react-dom` | `19.3.0` | 19.3 | ✅ 19.3.0（=latest） | — | npm view |
| `vitest` | `5.1.2` | 5.0.5→5.1.2 | ✅ 5.1.2（=latest） | 串行、不开 watch | https://vitest.dev/guide/migration.html |
| `jsdom` | `31.3.0` | 27→31 | ✅ 31.3.0（=latest） | jsdom 31 + vitest 5.1 兼容层需 `URL.createObjectURL` 测试桩（已在 `src/test/setup.ts`） | https://github.com/jsdom/jsdom/releases |
| `tailwindcss` | `4.3.5` | 4.1.17→4.3.5 | ✅ 4.3.5（=latest） | — | https://tailwindcss.com/docs/upgrade-guide |
| `@tailwindcss/vite` | `4.3.5` | 4.1.17→4.3.5 | ✅ 4.3.5（=latest） | — | 同上 |
| `eslint` | `^10.17.0` | 10.17 | ✅ 10.17.0（=latest） | — | https://github.com/eslint/eslint/releases |
| `@eslint/js` | `^10.0.1` | 配套 | ✅ 10.0.1（=latest） | — | npm view |
| `@tauri-apps/cli` | `^2.13.1` | 2.13.1 | ✅ 2.13.1（=latest） | 真实存在且被 `scripts/check:host` 依赖，非“不适用” | https://github.com/tauri-apps/tauri/releases |
| `@tauri-apps/api` | `^2.13.0` | 配套 | ✅ 2.13.0（=latest） | — | npm view |
| `@vitejs/plugin-react` | `6.3.1` | 配套 vite8 | ✅ 6.3.1（=latest） | **强制配套**：5.1.1 peer 仅到 vite ^7，vite8 必须 6.x；6.3.1 peer `vite ^8.0.0` | https://github.com/vitejs/vite-plugin-react/releases |
| `typescript-eslint` | `^8.76.0` | 配套 | ✅ 8.76.0（latest stable） | peer 封顶 TS `<6.1.0`，见第 3.4 节 | https://github.com/typescript-eslint/typescript-eslint/releases |
| `typescript` | `6.0.3` | **7.1.2** | ⛔ **偏差：落地 6.0.3** | 被 typescript-eslint 稳定版 peer `>=4.8.4 <6.1.0` 阻塞；详见 3.4 | https://devblogs.microsoft.com/typescript/announcing-typescript-7-1/ |
| `eslint-plugin-react-hooks` | `^7.1.1` | 配套 | ✅ 7.1.1（=latest） | peer eslint `^3…^10`，满足 | npm view |
| `clsx` | `2.1.1` | — | ✅ 2.1.1（=latest） | — | npm view |
| `dompurify` | `3.5.1` | — | ✅ 3.5.1（=latest） | — | npm view |
| `qrcode` | `1.5.4` | — | ✅ 1.5.4（=latest） | — | npm view |
| `tailwind-merge` | `3.4.0` | — | ⬆ 候选 3.7.3（minor） | 见第 4 节 | npm view |
| `lucide-react` | `0.544.0` | — | ⚠️ 候选 1.94.0（0.x→1.x 大版本） | 见第 4 节 | npm view |
| `@testing-library/dom` | `10.4.1` | — | ⬆ 候选 10.4.2（patch） | 见第 4 节 | npm view |
| `@testing-library/jest-dom` | `6.9.1` | — | ⚠️ 候选 8.0.0（大版本） | 见第 4 节 | npm view |
| `@testing-library/react` | `16.3.1` | — | ⬆ 候选 16.3.3（patch） | 见第 4 节 | npm view |
| `@testing-library/user-event` | `14.6.1` | — | ⬆ 候选 14.6.15（patch） | 见第 4 节 | npm view |
| `@types/node` | `22.19.17` | — | ⚠️ 候选 26.6.12（大版本） | 见第 4 节 | npm view |
| `@types/qrcode` | `1.5.5` | — | ⬆ 候选 1.5.6（patch） | 见第 4 节 | npm view |
| `wxlike-core` | `file:../../packages/wasm-client` | 保留 | ✅ 原样保留 | 本地 file 依赖，由 rust 线产出；**不升级、不删除、不改路径** | — |

### 2.2 `apps/admin`（#599 → `e88763d`，Vite + React + TS；无 eslint/vitest/tailwind）

| 依赖 | 声明版本（main） | 目标版本 | 落地/状态 | 阻塞 / 备注 | 依据（2026-12-19） |
|---|---|---|---|---|---|
| `react` | `^19.3.1`（lock 19.3.1） | 18→19.3.1 | ✅ 19.3.1（=latest） | #599 前为 `^18.3.1` | https://react.dev/blog/2026/09/09/react-19-3 |
| `react-dom` | `^19.3.1`（lock 19.3.1） | 18→19.3.1 | ✅ 19.3.1（=latest） | #599 前为 `^18.3.1` | 同上 |
| `react-router-dom` | `^7.18.8`（lock 7.18.8） | 配套 | ✅ 7.18.8（=latest） | peer react `>=18`，满足 | npm view |
| `vite` | `^8.4.4`（lock 8.4.4） | 8.4.4 | ✅ 8.4.4（=latest） | #599 前为 `^8.4.2` | https://vite.dev/guide/migration |
| `@vitejs/plugin-react` | `^6.3.1`（lock 6.3.1） | 配套 vite8 | ✅ 6.3.1（=latest） | peer `vite ^8.0.0` | https://github.com/vitejs/vite-plugin-react/releases |
| `typescript` | `^7.1.2`（lock 7.1.2） | 7.1.2 | ✅ 7.1.2（=latest） | **无 typescript-eslint 约束**，可直接上 TS7；#599 前为 `^5.6.2`。对照见 3.4 | https://devblogs.microsoft.com/typescript/announcing-typescript-7-1/ |
| `@types/react` | `^19.3.4`（lock 19.3.4） | 19.3 | ✅ 19.3.4（=latest） | #599 前为 `^18.3.5` | npm view |
| `@types/react-dom` | `^19.3.0`（lock 19.3.0） | 19.3 | ✅ 19.3.0（=latest） | — | npm view |

> admin 的 direct dependencies 经 `npm view` 核对**全部为 latest**，无候选升级项。

### 2.3 `design/ui-v2/prototype`（#599 → `e88763d`，Vite + React + Tailwind 原型）

| 依赖 | 声明版本（main） | 本轮目标 | 落地/状态 | 阻塞 / 备注 | 依据（2026-12-19） |
|---|---|---|---|---|---|
| `vite` | `8.4.4` | 8.4.4 | ✅ 8.4.4（=latest） | #599 前为 `7.3.8` | https://vite.dev/guide/migration |
| `@vitejs/plugin-react` | `6.3.1` | 配套 vite8 | ✅ 6.3.1（=latest） | #599 前为 `5.1.1`（不支持 vite8） | https://github.com/vitejs/vite-plugin-react/releases |
| `tailwindcss` | `4.3.5` | 4.3.5 | ✅ 4.3.5（=latest） | #599 前为 `4.1.17` | https://tailwindcss.com/docs/upgrade-guide |
| `@tailwindcss/vite` | `4.3.5` | 4.3.5 | ✅ 4.3.5（=latest） | — | 同上 |
| `react` | `19.2.6` | 任务仅点名 vite | ⏸ 未升（latest 19.3.1） | 不在 #599 范围；候选见第 4 节 | https://react.dev/blog/2026/09/09/react-19-3 |
| `react-dom` | `19.2.6` | 任务仅点名 vite | ⏸ 未升（latest 19.3.1） | 同上 | 同上 |
| `typescript` | `5.9.3` | 任务仅点名 vite | ⏸ 未升（latest 7.1.2） | 不在 #599 范围；无 tseslint 约束；候选见第 4 节 | https://devblogs.microsoft.com/typescript/announcing-typescript-7-1/ |
| `@types/react` | `19.2.7` | — | ⬆ 候选 19.3.4 | 与 react 19.3 配套 | npm view |
| `@types/react-dom` | `19.2.3` | — | ⬆ 候选 19.3.0 | 同上 | npm view |
| `tailwind-merge` | `3.4.0` | — | ⬆ 候选 3.7.3（minor） | 见第 4 节 | npm view |
| `lucide-react` | `^1.61.0`（lock 1.61.0） | — | ⬆ 声明范围已允许 1.94.0 | caret `^1.61.0` 允许 `<2.0.0`；再生 lock 可到 1.94.0，需验证图标 | npm view |
| `@types/node` | `22.19.17` | — | ⚠️ 候选 26.6.12（大版本） | 见第 4 节 | npm view |
| `clsx` | `2.1.1` | — | ✅ 2.1.1（=latest） | — | npm view |
| `vite-plugin-singlefile` | `2.3.4` | — | ✅ 2.3.4（=latest） | — | npm view |

---

## 3. 关键升级与阻塞说明

### 3.1 Vite 7→8 与 `@vitejs/plugin-react` 5.1→6.3（强制配套）

- Vite 8 破坏性变更（Node 版本、`build.target`、CJS/ESM、`resolve` 行为、plugin API、`server.fs` 等）见官方迁移指南：https://vite.dev/guide/migration （核查 2026-12-19）。
- `@vitejs/plugin-react@5.1.1` 的 peer 仅覆盖 vite ^7；vite 8 必须使用 6.x。#600 落地 `6.3.1`，其 peer 为 `vite: ^8.0.0`（`npm view @vitejs/plugin-react@6.3.1 peerDependencies`，2026-12-19）。
- 代码侧迁移：`apps/desktop-web/vite.config.ts` 将 `build.rollupOptions` 更名为 `build.rolldownOptions`（`external`/`input` 语义不变；显式 `target: "es2022"` 不受默认值变化影响）。

### 3.2 React 19.2→19.3（desktop-web）与 admin 18→19.3.1

- desktop-web：`react`/`react-dom` 19.2.6→19.3.1，`@types/react` 19.3.4、`@types/react-dom` 19.3.0。
- apps/admin：#599 从 React 18.3.1 跨到 19.3.1（含 `@types/react` 18.3.5→19.3.4）。
- 依据：React 19.3 Release（2026-09-09）https://react.dev/blog/2026/09/09/react-19-3 。

### 3.3 Vitest 5.0→5.1、jsdom 27→31、Tailwind 4.1→4.3、ESLint 10.17

- `vitest` 5.0.5→5.1.2（https://vitest.dev/guide/migration.html ）。
- `jsdom` 27.0.1→31.3.0（https://github.com/jsdom/jsdom/releases ）。jsdom 31 原生 `window.URL.createObjectURL` 行为变化，叠加 vitest 5.1.2 的 jsdom 兼容层无法读取 jsdom31 Blob 内部字节，desktop-web 在 `src/test/setup.ts` 补 `URL.createObjectURL/revokeObjectURL` 测试桩（与既有 `matchMedia`/`ResizeObserver` 桩同模式，非 skip、非 eslint-disable）。
- `tailwindcss`/`@tailwindcss/vite` 4.1.17→4.3.5（https://tailwindcss.com/docs/upgrade-guide ）。
- `eslint` ^10.13.0→^10.17.0（https://github.com/eslint/eslint/releases ）；`@eslint/js` 保持 ^10.0.1（registry 最新即 10.0.1）。

### 3.4 TypeScript 5.9→6.0.3（desktop-web）；TS 7.1.2 被 typescript-eslint 封顶（核心偏差）

**desktop-web 落地 6.0.3，未升 7.1.2。** 证据（`npm view` 只读，2026-12-19）：

```text
$ npm view typescript-eslint@8.76.0 peerDependencies
{
  "eslint": "^8.57.0 || ^9.0.0 || ^10.0.0",
  "typescript": ">=4.8.4 <6.1.0"
}

$ npm view @typescript-eslint/parser@8.76.0 peerDependencies
{
  "eslint": "^8.57.0 || ^9.0.0 || ^10.0.0",
  "typescript": ">=4.8.4 <6.1.0"
}

$ npm view typescript-eslint dist-tags
{ "latest": "8.76.0", "canary": "8.76.1-alpha.17", "rc-v8": "8.0.0-alpha.62" }
# versions 列表中无 9.x

$ npm view typescript-eslint@canary peerDependencies   # 8.76.1-alpha.17
{
  "eslint": "^8.57.0 || ^9.0.0 || ^10.0.0",
  "typescript": ">=4.8.4 <6.1.0"
}
```

- 结论：typescript-eslint **最新稳定版 8.76.0 与 canary 8.76.1-alpha.17 的 peer 均封顶 `typescript <6.1.0`**，且无 9.x 稳定线；TS 7.1.2（≥6.1.0）不满足 peer。desktop-web 使用 `typescript-eslint` 推荐配置，按“官方明确不支持就不硬升”的原则，**未使用 `--legacy-peer-deps`/`overrides` 强装 TS7**，落地 peer 允许的最高稳定版 **6.0.3**（TS 6.0 弃用 `baseUrl`，#600 已移除 `baseUrl` 并把 `paths` 改为 `"./src/*"`，strict 未放宽）。
- TS 7.1 参考：https://devblogs.microsoft.com/typescript/announcing-typescript-7-1/ ；TS 6.0：https://devblogs.microsoft.com/typescript/announcing-typescript-6-0/ ；typescript-eslint Releases：https://github.com/typescript-eslint/typescript-eslint/releases 。

**对照：apps/admin 可直接使用 TS 7.1.2。** admin 的 `devDependencies` 中**没有** `typescript-eslint` / `@typescript-eslint/*`，不存在上述 peer 约束，#599 已声明 `typescript: ^7.1.2`（lock 解析 7.1.2）。`design/ui-v2/prototype` 同样无 typescript-eslint（当前 5.9.3，#599 未纳入 TS 升级范围）。因此三处 TS 版本不一致（desktop-web 6.0.3 / admin 7.1.2 / prototype 5.9.3）是**依赖约束与升级范围差异**，非遗漏。

**后续动作**：待 typescript-eslint 稳定版放宽 peer 上限或发布支持 TS7 的 9.x 后，desktop-web 再按“改 `package.json` + lock → push → CI 判定”升级 6.0.3→7.x，届时不在云主机本地编译。

### 3.5 typescript-eslint ^8.76.0

- desktop-web 由 ^8.72.0 升至 ^8.76.0（latest stable），与 TS 6.0.3 兼容；其 peer 同时覆盖 eslint ^10。

---

## 4. 可升候选清单（只读核查，本 PR 一律不升）

> 判定规则：`npm view <pkg> version` 取 latest；结合 `peerDependencies`/`engines` 判断是否跨 peer 冲突或跨大版本。**本 PR 不改动任何依赖**，原因：
> 1. 云主机新规：不安装、不编译、不测试，仅允许只读 `npm view`；无法在本机安全再生 `package-lock.json`（手改 lock 会使 CI `npm ci` 失配）。
> 2. `apps/admin`、`design/ui-v2/prototype` **无真实 CI 作业**（见第 5 节），其依赖升级无法由 gate 验证。
> 3. 任务允许“风险小的只列清单不升，不要为凑数硬升”。

### 4.1 `apps/desktop-web`

| 包 | 当前 | latest（2026-12-19） | 跨度 | peer / engines 要点 | 风险 | 建议 |
|---|---|---|---|---|---|---|
| `tailwind-merge` | 3.4.0 | 3.7.3 | minor | 无 peer/engines 输出 | 低 | 可在允许 `npm install` 再生 lock 的环境升级，随 `web-v2` 验证 |
| `@testing-library/dom` | 10.4.1 | 10.4.2 | patch | — | 低 | 同上 |
| `@testing-library/react` | 16.3.1 | 16.3.3 | patch | peer `react ^18\|\|^19`、`@testing-library/dom ^10`；desktop-web 满足 | 低 | 同上 |
| `@testing-library/user-event` | 14.6.1 | 14.6.15 | patch | — | 低 | 同上 |
| `@types/qrcode` | 1.5.5 | 1.5.6 | patch | — | 低 | 同上 |
| `@testing-library/jest-dom` | 6.9.1 | 8.0.0 | **大版本** | peer `vitest >=5 <6`（5.1.2 ✅）、`@testing-library/dom >=10 <11`（10.4.1 ✅）、`engines.node >=22`（22.23.4 ✅） | 中：6→8 跨大版本，matcher/配置可能 breaking | 单独 PR 升级，由 `web-v2` 全量单测判定 |
| `@types/node` | 22.19.17 | 26.6.12 | **大版本** | 无 peer/engines | 中：类型跟随 Node 26，运行时为 Node 22.23.4，可能引入新 API 类型/严格度变化 | 建议随 Node 运行时升级单独评估 |
| `lucide-react` | 0.544.0 | 1.94.0 | **大版本（0.x→1.x）** | peer `react ^16.5.1\|\|^17\|\|^18\|\|^19`、`@types/react *`（react19 满足） | 中高：1.x 图标命名/导出可能变更，需代码迁移与构建验证 | 不建议在台账 PR 硬升；单独立项 + `web-v2` |
| `typescript` | 6.0.3 | 7.1.2 | 大版本 | 被 typescript-eslint peer `<6.1.0` 阻塞 | 阻塞 | 待 tseslint 稳定支持 TS7（见 3.4） |

### 4.2 `apps/admin`

direct dependencies 全部为 latest（react/react-dom 19.3.1、react-router-dom 7.18.8、@types/react 19.3.4、@types/react-dom 19.3.0、@vitejs/plugin-react 6.3.1、typescript 7.1.2、vite 8.4.4），**无候选**。

### 4.3 `design/ui-v2/prototype`

| 包 | 当前 | latest（2026-12-19） | 跨度 | 风险 | 建议 |
|---|---|---|---|---|---|
| `react` / `react-dom` | 19.2.6 | 19.3.1 | minor | 中：prototype 无专用 CI | 补 CI 或人工构建验证后升级 |
| `@types/react` | 19.2.7 | 19.3.4 | minor | 低-中：与 react 19.3 配套 | 随 react 升级 |
| `@types/react-dom` | 19.2.3 | 19.3.0 | minor | 低-中 | 随 react 升级 |
| `tailwind-merge` | 3.4.0 | 3.7.3 | minor | 低 | 再生 lock 时升级 |
| `typescript` | 5.9.3 | 7.1.2 | **大版本** | 中：跨两大版本，需 `tsc` 验证；无 tseslint 约束；prototype 无 CI | 补 CI 后单独升级 |
| `@types/node` | 22.19.17 | 26.6.12 | **大版本** | 中 | 随 Node 运行时评估 |
| `lucide-react` | `^1.61.0`（lock 1.61.0） | 1.94.0 | 声明范围已允许 | 低-中：再生 lock 即到 1.94.0，需核对图标 | 再生 lock 时更新并验证 |

---

## 5. 验证与 CI 说明

- **本台账 PR 为 docs-only**：仅新增 `docs/ops/dependency-upgrade-ledger-2026-12-19.md`，不改动代码/依赖/门禁。按云主机新规，本轮未在本地编译或测试；**编译/测试结论以本 PR 的 CI run 为准**（建 PR 后在 PR 正文与回报中回填 `gh pr checks` 终态与 run 链接）。
- **desktop-web 已合入升级（#600）的 CI 证据**：合并前 `web-v2` 检查通过（run https://github.com/bear20252026/wxlike/actions/runs/50313659754 ，job `155198191859`：`C7b install / typecheck / lint / production build / unit tests` 均 success）。
- **admin / prototype 无真实 CI 作业**：`.github/workflows/ci.yml` 中 `web-v2` 仅覆盖 `apps/desktop-web` 与 `packages/mini-sdk`；`grep` 确认 `.github/workflows/` 无 `apps/admin` / `ui-v2/prototype` 引用。`docs/ops/ci-proposals/apps-admin-build.job.yml` 与 `ui-v2-prototype-build.job.yml` 仅为**提案文件**，未被 workflow 引用。
- **mobile-android 已知跨线现象（非本台账引入）**：#602（`93b6236`）将 `compileSdk` 升至 37.1，而 CI workflow 预装 `platforms;android-37.1` 的改动在 PR #605 尚在跑 CI、未合入；若本 PR 的 `mobile-android` check 因此变红，属该跨线依赖的已知现象，按要求不改代码，仅在回报中如实说明。

---

## 6. 回滚点

- 升级前基线：`230a187ebc862a7f3a75ec5ed349863f75afc83c`（origin/main，wave1 起点）。
- #600 squash 提交：`6a3c87f5a4758d4ebd2b6664cff1b62455e8208f`（desktop-web 依赖与迁移改动）。
- #599 squash 提交：`e88763d`（apps/admin、prototype 前端升级及 gov 文档/脚本；含非前端文件，整体 revert 需评估）。
- 本台账 PR：分支 `up-web2`，仅新增本文件；回滚直接删除该文件或 `git revert <本 PR 提交 sha>`（提交 sha 建 PR 后回填）。
- 依赖回滚：desktop-web 可 `git revert 6a3c87f` 后在 `apps/desktop-web` 执行 `npm ci` 恢复旧依赖树；admin/prototype 随 #599 整体回滚评估。

---

## 7. 依据 URL 汇总（核查日期 2026-12-19）

- Vite Migration Guide（v7→v8）：https://vite.dev/guide/migration
- @vitejs/plugin-react Releases：https://github.com/vitejs/vite-plugin-react/releases
- React 19.3 Release：https://react.dev/blog/2026/09/09/react-19-3
- TypeScript 7.1 Announcement：https://devblogs.microsoft.com/typescript/announcing-typescript-7-1/
- TypeScript 6.0 Announcement：https://devblogs.microsoft.com/typescript/announcing-typescript-6-0/
- typescript-eslint Releases：https://github.com/typescript-eslint/typescript-eslint/releases
- Vitest Migration Guide：https://vitest.dev/guide/migration.html
- jsdom Releases：https://github.com/jsdom/jsdom/releases
- Tailwind CSS Upgrade Guide：https://tailwindcss.com/docs/upgrade-guide
- ESLint Releases：https://github.com/eslint/eslint/releases
- @tauri-apps/cli Releases：https://github.com/tauri-apps/tauri/releases
- npm registry 只读核查：`npm view <pkg> version / peerDependencies / engines / dist-tags`（2026-12-19）
