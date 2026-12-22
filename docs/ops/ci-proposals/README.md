# 前端子工程 CI 编译作业补全提案（audit-gov 线，2026-12-18）

> 状态：**提案 / 未激活**。本目录的 `.job.yml` 是可直接复制的片段，**不在**
> `ci/jobs/` 下，因此不会被 `ci/jobs/compose.py` 组装，也不影响当前 PR 的 CI。
> 激活需 web 线 / G00 域主按下方步骤操作；`.github/workflows/**` 推送需要
> `workflow` scope（本线 gh token 仅有 `gist,read:org,repo`）。

## 1. 为什么补

本 PR（#599）升级了两个前端子工程，但它们在仓库 CI 中**没有专用编译作业**：

| 子工程 | package.json name | 本 PR 升级 | 现有 CI 覆盖 |
| --- | --- | --- | --- |
| `design/ui-v2/prototype` | `react-vite-tailwind` | vite `7.3.8 → 8.4.4`，配套 `@vitejs/plugin-react 6.3.1`、`@tailwindcss/vite 4.3.5`、`vite-plugin-singlefile 2.3.4`、`tailwindcss 4.3.5` | **无**。`web-v2` 作业只构建 `apps/desktop-web` + `packages/mini-sdk` |
| `apps/admin` | `wxlike-admin-console` | React `18.3.1 → 19.3.1`、`@types/react 19.3.4`、`@types/react-dom 19.3.0`、`typescript 5.6.2 → 7.1.2`、vite `8.4.2 → 8.4.4`、`react-router-dom 7.18.8`；修复 React 19 全局 `JSX` 命名空间移除（`JSX.Element` → `ReactNode`） | **无**。历史上 `image` 作业的 `C9 build adminx image` 构建的是 `containers/admin/Dockerfile` 里的 **Rust 二进制 `wxlike-admin`**，不是本 React 控制台；该独立镜像已于 #683 PR2（2026-12-22）删除，admin 现嵌入 `wxlike-server` 镜像 |

证据（2026-12-18，只读 grep）：

- `grep -rln "ui-v2/prototype" --include='*.yml' --include='*.yaml' --include='*.sh' --include='Dockerfile*' .`
  仅命中 `.github/dependabot.yml` 与 `integration-requests/G11/G11-01.yaml`、`G12/G12-01.yaml`（规划文档）。
- `grep -rln "apps/admin" --include='*.yml' --include='*.yaml' --include='*.sh' --include='Dockerfile*' .`
  仅命中 `.github/dependabot.yml`。
- `ci/jobs/build/web_v2.job.yml` 的 `working-directory` 只有 `apps/desktop-web` 与 `packages/mini-sdk`。

## 2. 新规合规说明（2026-12-18 起）

云主机本地**不做任何编译/测试**（不跑 `npm run build`/`tsc`/`vitest`、`cargo`、`gradle` 等）。
因此本 PR 不对这两个子工程声称"本地构建通过"；其编译/测试结论以 CI run 为准：

- `packages/mini-sdk`：由 `web-v2` 作业覆盖（`npm ci` + `npm run typecheck` + `npm test`）。
- `apps/desktop-web`：由 `web-v2` 作业覆盖（`npm ci` + `typecheck` + `build` + `test`）。
- `design/ui-v2/prototype`、`apps/admin`：**当前无 CI 作业**，编译结论待本提案激活后由 CI 给出，
  或由域主在干净环境（Node 22、`npm ci`）人工验证。本线不因此放弃升级或降低门禁。

> 本 PR 早期（新规生效前）曾在云主机跑过 `npm run build`，那属于历史操作，**不作为 CI 证据**；
> PR 正文已按新规改为"结论以 CI run 为准"。

## 3. 激活步骤（web 线 / G00 域主）

1. 复制片段：
   - `docs/ops/ci-proposals/ui-v2-prototype-build.job.yml` → `ci/jobs/build/ui_v2_prototype.job.yml`
   - `docs/ops/ci-proposals/apps-admin-build.job.yml` → `ci/jobs/build/apps_admin.job.yml`
2. 在 `ci/jobs/workflows/ci.workflow.yml` 的 `x-wxlike-fragments` 列表追加：
   ```yaml
     - build/ui_v2_prototype.job.yml
     - build/apps_admin.job.yml
   ```
3. 路径分类：确认 `ci/jobs/build/select_targets.py` 的 `ui` 目标覆盖
   `design/ui-v2/prototype/**` 与 `apps/admin/**`；若不覆盖，新增专用 output
   （如 `prototype`/`admin`）并在片段 `if:` 中引用，避免作业永远 skipped。
4. 重新生成 compose 产物（纯 Python 静态步骤，不编译）：
   ```bash
   python3 ci/jobs/compose.py --output-dir ci/jobs/generated
   ```
   并把渲染后的 `ci/jobs/generated/ci.yml` 复制为 `.github/workflows/ci.yml`
   （`compose.py --check-live` 要求二者逐字节一致），`SHA256SUMS` 由 compose 自动更新。
5. 推送需 `workflow` scope（当前 audit-gov token 为 `gist,read:org,repo`，无法写 `.github/workflows/`）。
6. 开 PR 后以 CI run 结论为准；若 `npm ci`/`build` 报错，按 CI 错误信息在域内修复，不在云主机本地试错编译。

## 4. 备注

- 两个片段均复用 `web_v2.job.yml` 的 action pin（`actions/checkout@v7`、`actions/setup-node@v7`）与 Node 22、npm cache 配置。
- `apps/admin` 的 `build` 脚本本身是 `tsc --noEmit && vite build`，片段另列 `typecheck` 步骤以便定位失败阶段；如域主希望去重可只保留 `build`。
- 提案不改变任何现有门禁基线，也不复活已删除的 Flutter 作业（`ci/jobs/mobile/job.yml`、`mobile-release/job.yml` 在 `230a187` 已是 `jobs: {}`）。
