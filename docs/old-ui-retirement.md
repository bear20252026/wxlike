# 旧 UI 退役台账（`apps/desktop-web` 旧 Web 壳）

> 建立：2026-12-09，分支 `r2/docs`，代码基准 `f79cbe5`（`main` = `f79cbe5`）。
> 第二轮 `r2/docs2` 基线为 `bd8ef27`（集成分支 `release/0.4.1-r2`，已含第一轮两提交、`r2/web`
> 四提交与 0.4.1 版本 bump）；本文第 1–10 节的 `f79cbe5` 行号/计数为第一轮历史快照，仍可复跑，
> 第二轮门禁复跑见第 11 节。
> 本文只做**标记、入口判定与删除边界**，本轮**不删除** `index.html`、`src/main.tsx`、
> `src/app.tsx` 或 `src/features/**`（基准时 116 个文件）。
> 关联：`apps/desktop-web/src/features/DEPRECATED.md`（目录级标记）、
> `apps/desktop-web/index.html` 顶部 `@deprecated-old-ui` 注释。

---

## 1. 结论速览：新壳是不是唯一入口？

**分两层回答，不能笼统说"是"或"否"：**

1. **打包进 Tauri 的用户入口：是，唯一 = 新壳 `win.html` → `src/win/main.tsx`。**
   Windows 默认配置与 macOS override 的主窗口都显式 `"url": "win.html"`，
   打包产物校验也只认 `dist/win.html`。旧壳 `index.html` 不会被 Tauri 窗口加载。
2. **Vite 构建 / 开发服务器层：否，仍是双入口，旧壳仍可达。**
   `vite.config.ts` 的 `rollupOptions.input` 同时配置 `index`（旧）与 `win`（新）；
   `index.html` 仍挂载旧 `/src/main.tsx`；`vite dev` 访问根路径 `/` 进旧壳，
   `vite build` 仍产出 `dist/index.html`（旧壳）。且 `check:host --require-built`
   目前**强制要求 `dist/index.html` 存在**，所以本轮不能直接删 `index.html` 或其 Vite input。

> 因此本轮处置 = **克制标记 + 准确记录"仍未收敛"的具体位置 + 写清零引用删除边界**，
> 而不是贸然删 116 个文件。收敛动作与删除顺序见第 6、7 节。

---

## 2. 入口现状与证据（逐条可复核）

### 2.1 打包宿主层：新壳唯一（用户实际运行路径）

| 证据 | 位置 | 说明 |
|---|---|---|
| Windows 默认宿主 `frontendDist` | `ui/src-tauri/tauri.conf.json:7` | `"../../apps/desktop-web/dist"` |
| Windows 主窗口 URL | `ui/src-tauri/tauri.conf.json:15` | `"url": "win.html"` |
| macOS override `frontendDist` | `ui/src-tauri/tauri.macos.conf.json:7` | 同上 |
| macOS 主窗口 URL | `ui/src-tauri/tauri.macos.conf.json:15` | `"url": "win.html"` |
| 安装包产物断言 | `.github/workflows/windows-installer.yml:61` | `Test-Path dist/win.html`，缺失即抛 "Tauri would ship an empty shell" |
| 新壳 React 根 | `apps/desktop-web/src/win/main.tsx:228` | `createRoot(...).render(<Shell/>)` |
| 新壳 HTML | `apps/desktop-web/win.html:10` | `<script type="module" src="/src/win/main.tsx">` |

> 注：`ui/src-tauri/tauri.conf.new-ui.json` 是 `check-tauri-host.mjs` 第 5 节保留的
> **文档别名**（`scripts/check-tauri-host.mjs:250-260` 校验它与默认配置一致），
> 它没有显式 `url`，但**不被任何 CI `--config` 打包作业引用**（打包 override 只有
> `ci/jobs/desktop/tauri.bundle.override.json` 与 `tauri.release.override.json`，二者只覆盖 `bundle`）。
> 真正打包生效的窗口 URL 以 2.1 表中两份配置的 `win.html` 为准。

### 2.2 Vite / 开发层：尚未收敛（旧入口仍可达）

| 证据 | 位置 | 说明 |
|---|---|---|
| 双 input | `apps/desktop-web/vite.config.ts:94-98` | `input: { index: .../index.html, win: .../win.html }`，注释明写 "index.html 保留旧 Web 壳不动" |
| 旧壳 HTML 挂旧入口 | `apps/desktop-web/index.html`（`<script src="/src/main.tsx">`） | 旧壳根 `src/main.tsx:3` → `./app`（`src/app.tsx`） |
| 旧壳 React 根 | `apps/desktop-web/src/main.tsx:11-15` | `createRoot(...).render(<App/>)`，`App` 来自 `src/app.tsx` |
| 旧壳组合根 | `apps/desktop-web/src/app.tsx:13-42` | 静态 import 28 个 `src/features/**` 页面/API 模块 |
| dev server 端口 | `apps/desktop-web/vite.config.ts:82` | `server.port = 5183`；Vite 默认把 `/` 映射到 `index.html` |
| 构建仍产旧产物 | `apps/desktop-web/vite.config.ts:95` | `index` input 使 `vite build` 产出 `dist/index.html` |
| 守卫强制旧产物存在 | `scripts/check-tauri-host.mjs:220`、`:229-234` | `--require-built` 时 `dist/index.html` 缺失即 FAIL |
| 守卫读旧产物 CSP | `scripts/check-tauri-host.mjs:270` | `frontMetas()` 读取 `apps/desktop-web/dist/index.html` 的 CSP meta |

**准确结论（不许含糊）**：截至 `f79cbe5`，**Tauri 打包应用只加载新壳 `win.html`；
但 `vite dev` 根路径与 `vite build` 产物中的旧壳 `index.html` 仍可达，Vite 多入口未收敛，
`check:host` 还反向依赖 `dist/index.html` 存在。** 这是"仍未收敛 + 具体位置"的台账。

### 2.3 `package.json` scripts 与入口关系

`apps/desktop-web/package.json`：

- `dev` = `vite`（`:8`）：双入口都可访问，`/` 旧壳、`/win.html` 新壳。
- `build` = `npm run typecheck && vite build`（`:10`）；`prebuild` 先跑
  `scripts/gen-lock-policy-ts.mjs`（`:9`，生成 `src/generated/lock-policy.ts`，**不要提交**）。
- `check:host` = `node ../../scripts/check-tauri-host.mjs --require-built`（`:16`），
  必须在 `npm run build` 之后跑（它要读 `dist/index.html`）。
- `typecheck` = `tsc --noEmit`（`:12`），`tsconfig.json` 的 `include: ["src"]` 覆盖
  `src/features/**` 与 `src/win/**`，删除前旧代码必须一直过编译。

---

## 3. 旧 UI 边界：哪些文件属于旧 UI

### 3.1 明确属于旧 UI（本轮标记、禁止新增功能、未来零引用后可删）

- `apps/desktop-web/index.html`（旧 HTML 壳；注意 `win.html` 是新壳，**不要删**）。
- `apps/desktop-web/src/main.tsx`（旧 React 入口）。
- `apps/desktop-web/src/app.tsx`（旧壳组合根 / 路由 / 域门 / 旧 `src/shell` 装配）。
- `apps/desktop-web/src/features/**`（基准时 **116 个文件**，14 个域目录 + 23 个测试文件；
  目录级标记见 `src/features/DEPRECATED.md`）。
- 旧壳专属的 `src/shell/**` React/平台层（**注意 3.2 的共享例外，不能整目录删**），
  典型旧壳专属模块：`app-shell.tsx`、`store.tsx`、`router.tsx`、`ui.tsx`、`hooks.ts`、
  `actions-registry.ts`、`domain-injection.ts`、`server-setup.tsx`、`lock-policy.ts`、
  `connection-manager.ts`、`session-*.ts`、`resume-registry.ts`、`watermark-clear.test.ts`、
  `platform/detect.ts`、`platform/tauri-platform.ts`、`platform/web-platform.ts` 等
  （最终归属以第 5 节可达性命令为准，不要凭文件名猜）。
- `apps/desktop-web/src/lib/**`（旧 features / 旧 shell 使用；基准时 `src/win` 对 `src/lib`
  的 import 为 0，见 5.3）。
- 旧壳测试与测试助手：`apps/desktop-web/src/test/helpers.tsx`（`:4` import `../app`）、
  `src/domain-gate.test.tsx`，以及 `src/features/**/*.test.*`（23 个）。

### 3.2 不属于旧 UI、**禁止随旧壳删除**的共享层（新壳仍在依赖）

`src/win/service/**` 基准时仍 import 旧 `src/shell` 的以下模块（含测试）：

| 共享模块 | 新壳引用点（示例） | 依赖闭包 |
|---|---|---|
| `src/shell/core-contract.ts` | `src/win/service/app-service.ts:19`、`core-client.ts:27`、`cursor.ts:24`、`errors.ts:15` | 零 import（纯 `ACTIONS` 常量 / 类型） |
| `src/shell/adapters/index.ts` | `src/win/service/core-client.ts:28`（`selectCore`） | `./tauri-core`、`./fixture/fixture-core`、`./unavailable-core`、`../platform/port`、`../core-contract` |
| `src/shell/cursor-store.ts` | `src/win/service/cursor.ts:30` | 仅依赖 `./core-contract` 类型 |

> 删除 `src/features/**` 或旧 `src/shell` 前，必须先把这三个共享模块（及其依赖闭包）
> 从旧 `src/shell` 迁到 `src/win/service/` 或独立共享目录，并让 `src/win` 全部测试通过；
> 否则 `tsc` 会直接红。**严禁按目录名把整个 `src/shell/` 当旧 UI 删掉。**

### 3.3 不属于本次桌面 Web 旧 UI 债务的部分

- `ui/src-tauri/**`（Tauri Rust 宿主）：其"旧 UI 退役"由 `ci/jobs/tests/test_ci.py` 的
  `OldUiRetirementTest` 与 `ui/README.md` 命令面台账守卫（见第 8 节），与本文件的
  `apps/desktop-web/src/features` 不是同一批东西，不要混为一谈。
- `apps/desktop-web/src/win/**`（新壳，保留并继续真实化）。
- `apps/desktop-web/win.html`（新壳入口，保留；`docs/win-service-contract.md:376` 明确不得改其默认入口现状）。

---

## 4. 标记方式（克制、可机检）

本轮只做三处最小标记，**不改 116 个文件的每一行**：

1. `apps/desktop-web/index.html` 顶部 HTML 注释块，含机检 token `@deprecated-old-ui`
   与本文档 / `src/features/DEPRECATED.md` 指针。
2. `apps/desktop-web/src/features/DEPRECATED.md`：目录级废弃说明、硬规则、共享层例外、机检命令。
3. 本文档 `docs/old-ui-retirement.md`：入口证据、边界、删除判定与同步清单。

**刻意不做的事**：没有给 `src/features/**` 逐个文件加 `@deprecated` JSDoc。原因：

- 目录级 `DEPRECATED.md` + `index.html` 注释已构成可 grep / 可写测试的标记面；
- 批量改 116 个 `.ts/.tsx` 会让评审面过大，且按门禁要求触发 `tsc` + `vitest` 全量重跑；
- 真正启动删除时，应先用第 5 节可达性分析确定"零引用"集合，再用脚本统一加 JSDoc / 删除，
  而不是现在对全部文件做无差别注释。

机检：

```bash
cd apps/desktop-web
test -f src/features/DEPRECATED.md && echo "DEPRECATED.md OK"
grep -q "@deprecated-old-ui" index.html && echo "index.html marker OK"
# 新壳不得反向依赖旧 features（期望无输出）
grep -rn "from ['\"][^'\"]*features/" src/win --include="*.ts" --include="*.tsx"
```

---

## 5. 当前交叉引用清单（基准 `f79cbe5`，附可复跑命令）

### 5.1 旧 HTML 入口链

```bash
cd apps/desktop-web
grep -n "src/main.tsx" index.html          # 旧 script 标签
grep -n "from \"./app\"" src/main.tsx       # main.tsx:3 → App
```

链路：`index.html` → `src/main.tsx:3`（`import { App } from "./app"`）→ `src/app.tsx`
（`:13-42` 静态 import `src/features/**` 28 个页面/API；并装配旧 `src/shell/*` 与 `src/lib/domain-registry`）。

### 5.2 `src/features/**` 被 features 之外引用的位置

```bash
cd apps/desktop-web
grep -rln "features/" src --include="*.ts" --include="*.tsx" | grep -v "^src/features/"
```

基准时命中（去掉纯注释提及后，真实 import 如下）：

- `src/app.tsx:13-42`：旧壳页面根，import 各域页面与 `features/*/api`。
- `src/main.tsx:5`：`import "./shell/actions-registry"`（旧组合根副作用）。
- `src/shell/actions-registry.ts:21-27`：import `features/{calls,commerce,mini,discover,content,search,chat}/actions`。
- `src/shell/domain-injection.ts:20-23`：import `features/{commerce,content,search,discover}/actions` 的 dispatcher 注入。
- `src/test/helpers.tsx:4`：`import { App } from "../app"`（旧壳测试助手）。
- 测试消费方：`src/domain-gate.test.tsx` 与 9 个 features 测试
  （`auth/auth.test.tsx`、`auth/qr.test.tsx`、`chat/chat.test.tsx`、`chat/composer-image.test.tsx`、
  `chat/media-image.test.tsx`、`contacts/contacts.test.tsx`、`content/content.test.tsx`、
  `search/search.test.tsx`、`settings/server-settings-page.test.tsx`）经 `src/test/helpers.tsx` 渲染旧 `App`。

> `src/shell/core-contract.ts:186`、`src/shell/server-setup.tsx:6`、`src/lib/core-transport.ts`、
> `src/lib/http.ts`、`src/lib/domain-registry.ts` 中出现的 `features/...` 多为**注释/契约说明**
> 或目录名登记（`domain-registry.ts`），删除前仍需逐个确认是否有运行时 `import.meta.glob` / 字符串路径依赖。

### 5.3 新壳 `src/win` 对旧层的依赖（必须保留的共享面）

```bash
cd apps/desktop-web
# 对 src/features：期望无输出
grep -rn "features/" src/win --include="*.ts" --include="*.tsx"
# 对旧 src/shell：仅应出现 core-contract / adapters/index / cursor-store（及 win 本地 ../shell）
grep -rhoE "from ['\"][^'\"]*shell/[a-zA-Z0-9_/-]+" src/win --include="*.ts" --include="*.tsx" | sort -u
# 对 src/lib：期望无输出
grep -rn "src/lib\|@/lib\|\.\./\.\./lib" src/win --include="*.ts" --include="*.tsx"
```

基准时 `src/win` → 旧 `src/shell` 的真实模块仅：
`../../shell/adapters/index`、`../../shell/core-contract`、`../../shell/cursor-store`
（`src/win/pages/chat.tsx:9` 的 `../shell/conversation-draft` 是 **win 本地** `src/win/shell/`，不是旧层）。
`src/win` 对 `src/features`、`src/lib` 的 import 均为 0。

---

## 6. “零引用才可删除”的判定方法与命令

**原则：一个文件只有在「HTML/Vite 入口、运行时代码、测试、配置/脚本、文档契约」五类引用都为零时才可删；
测试引用也算引用（删文件必须同时删/改对应测试，不能让 `vitest` 红）。**

### 6.1 入口层先收敛（否则删了会直接断构建）

1. 先让新壳成为唯一 Vite 入口：改 `vite.config.ts:94-98` 移除 `index` input（保留 `win`），
   并把 `index.html` 旧 script 下线或改为跳转 `win.html`（**二选一，需同步第 7 节守卫**）。
2. 收敛后 `vite build` 只产 `dist/win.html` + `dist/assets/*`；`check:host` 改为校验 `dist/win.html`。

### 6.2 逐文件反向引用扫描

```bash
cd apps/desktop-web
# (a) 模块路径引用：把候选文件的无扩展名路径片段在全仓 src / index.html / vite.config 里搜
#     例：候选 src/features/chat/chat-page.tsx
grep -rn "features/chat/chat-page\|chat-page" src index.html vite.config.ts \
  --include="*.ts" --include="*.tsx" --include="*.html"
# (b) 符号引用：导出的组件/函数名（注意同名冲突，需结合 import 路径判断）
grep -rn "<ChatsPage\|ChatsPage" src --include="*.ts" --include="*.tsx"
# (c) 测试引用：测试文件本身就是引用，删除时一并处理
grep -rln "chat-page\|ChatsPage" src --include="*.test.*"
```

对每个候选文件，**至少**确认以下都为空（或已在同一变更中迁移）：

- `index.html` / `win.html` / `vite.config.ts` 的入口与 input；
- `src/**` 中除自身外的 `import` / `export from` / `import.meta.glob` / 字符串动态 import；
- `src/**/*.test.*` 与 `src/test/**`；
- `scripts/**`、`ci/**`、`ui/**` 中对该路径或产物名的引用；
- `docs/**` 中作为"现行入口"的引用（历史计划文档可保留，但应加退役指针）。

### 6.3 可达性闭包（从新壳入口反向求存活集）

以 `src/win/main.tsx` 为根做传递 import 闭包，闭包内的文件一律**保留**；
闭包外、且满足 6.2 零引用的旧文件才可进入删除候选。可先用下面的轻量脚本辅助
（朴素正则，仅用于初筛；最终以 `tsc --noEmit` 与 `vitest run` 为准）：

```bash
cd apps/desktop-web
python3 - <<'PY'
import os,re,sys
root="src/win/main.tsx"
seen=set(); stack=[root]
imp=re.compile(r"""from\s+['"]([^'"]+)['"]""")
def resolve(base,spec):
    p=os.path.normpath(os.path.join(os.path.dirname(base),spec))
    for cand in (p,p+".ts",p+".tsx",os.path.join(p,"index.ts"),os.path.join(p,"index.tsx")):
        if os.path.isfile(cand): return cand
    return None
while stack:
    f=stack.pop()
    if f in seen or not os.path.isfile(f): continue
    seen.add(f)
    for m in imp.finditer(open(f,encoding="utf-8").read()):
        r=resolve(f,m.group(1))
        if r: stack.append(r)
old=[f for f in seen if f.startswith("src/features/") or f in ("src/app.tsx","src/main.tsx") or f.startswith("src/lib/")]
print("新壳可达的旧 UI 文件（应为空或仅共享层）：")
print("\n".join(sorted(old)) or "(none)")
print("新壳可达的旧 src/shell 模块（共享保留集）：")
print("\n".join(sorted(f for f in seen if f.startswith("src/shell/"))))
PY
```

### 6.4 删除顺序建议（每步独立可评审、可回滚）

1. **先剥离共享层**：把 `core-contract.ts`、`adapters/**`、`cursor-store.ts` 迁到 `src/win/service/`
   （或 `src/shared/`），更新 `src/win` 引用，`tsc` + `vitest` 绿。
2. **收敛 HTML/Vite 入口与 `check:host`**（第 7 节），让 `dist/index.html` 不再是必需产物。
3. **删旧壳组合根**：`src/main.tsx`、`src/app.tsx`、旧 `src/shell` 专属模块、`src/lib`。
4. **删 `src/features/**` 与对应 23 个测试**、`src/test/helpers.tsx`、`src/domain-gate.test.tsx`。
5. 每步跑 `npm run build`、`npm run check:host`、`WX_WIN_BUILD=1 npx tsc --noEmit`、
   `npx vitest run --maxWorkers=1`，以及根目录 `python3 -m unittest ci.jobs.tests.test_ci.OldUiRetirementTest`。

---

## 7. 删除时必须同步修改 / 核对的东西

> 本轮**不修改** `.github/workflows/**`（推送权限层面不允许），也**不改弱**
> `OldUiRetirementTest` 的任何断言；以下为真正执行删除阶段的同步清单。

1. **Vite 多入口**：`apps/desktop-web/vite.config.ts:94-98` 移除 `index` input；
   保留 `win` input（`win.html` 是 Tauri 默认入口，`docs/win-service-contract.md:376` 要求维持现状）。
2. **`check:host` 守卫**：`scripts/check-tauri-host.mjs`
   - `:220` 与 `:229-234`：`--require-built` 目前强制 `dist/index.html`，收敛后应改为校验 `dist/win.html`；
   - `:270` `frontMetas()` 读 `dist/index.html` CSP，需改为 `dist/win.html`（或保留源码 `vite.config.ts` 的 `CSP_STRICT` 兜底，见 `:277-289`）；
   - 改脚本后同步 `apps/desktop-web/src/host-config.test.ts`（`:57` 断言 `frontendDist`、`:80` 断言 "本次核对：3 份宿主配置" 等；只在输出字符串变化时更新，不得放松 CSP/frontendDist 断言）。
3. **CI 作业**：`ci/jobs/build/web_v2.job.yml`（`npm run build` → `npm test` 顺序，`:32` 注释提到 `dist/index.html` CSP）；
   `ci/jobs/desktop/job.yml:38-42` 与 `:103-105`（`npm run build` + `npm run check:host`）。
   `.github/workflows/windows-installer.yml:61` 已只校验 `dist/win.html`，无需为删 `index.html` 改它（该路径本轮禁改，仅记录）。
4. **旧测试与测试助手**：`src/test/helpers.tsx`、`src/domain-gate.test.tsx`、`src/features/**/*.test.*`（23 个）、
   `src/features/resume-wiring.test.tsx`；删除 features 时一并删除或改写为 `src/win` 测试，禁止留下引用已删模块的测试。
5. **生成的 lock 策略**：`src/generated/lock-policy.ts` 由 `scripts/gen-lock-policy-ts.mjs`
   在 `pretypecheck`/`prebuild` 生成（`package.json:9,11`），**不要提交**；若旧 `src/shell/lock-policy.ts`
   被删，需同步更新生成器输入并重新 `npm run build` 验证。
6. **旧 UI 退役 CI 台账（`OldUiRetirementTest` 守护，不得改弱）**：
   - `ci/jobs/policy/known-gaps.json` 的 `OLD-UI-RETIREMENT`（已于 2026-12-26 按 `close_when` 关闭为 `status=closed`、`blocks_release=false`、`owner=G10`；证据保留在 `evidence`）；
   - `ui/README.md`「命令面」清单必须与 `ui/src-tauri/src/lib.rs` 的 `generate_handler!` 逐字相等
     （`test_readme_command_lists_match_registry` / `test_readme_lists_no_phantom_commands`）；
   - 仅当 desktop-web 覆盖旧 UI 全部独有能力（其 `close_when` 所列 calls/secret chat/local history/wallet/redpacket/video/favorites/session management）后，才由 owner 按 `close_when` 关闭该 gap。
7. **契约文档**：`docs/win-service-contract.md:375-376` 在 Wave1 真实化任务中冻结了
   `index.html`、`vite.config.ts`、`src/features/**`、`win.html` 的改动；进入退役阶段时必须更新该约束，
   避免"退役文档允许删、契约文档禁止改"的矛盾。
8. **历史计划文档**（`docs/plan/desktop-web-shell.md`、`docs/task-assignment.md` 等）中
   对 `dist/index.html` / 旧构建脚本的描述属历史记录，可保留，但建议在文首加"已被 `docs/old-ui-retirement.md` 取代"指针。

---

## 8. 与 `OldUiRetirementTest` 的关系（先读懂断言，绝不改弱）

`python3 -m unittest ci.jobs.tests.test_ci.OldUiRetirementTest`（`ci/jobs/tests/test_ci.py:1329`）
守的是 **`ui/` 旧 Tauri 宿主壳**，**不直接断言** `apps/desktop-web/src/features` 或 `index.html`。
基准时 6 个用例全绿：

| 用例 | 断言要点 |
|---|---|
| `test_gap_is_registered_and_not_release_blocking` (`:1369`) | `known-gaps.json` 有 `OLD-UI-RETIREMENT`，`status=closed`（2026-12-26 对等补齐后关闭）、`blocks_release=false`、有 `owner/close_when` 与各对等面证据 |
| `test_readme_command_lists_match_registry` (`:1389`) | `ui/README.md` 命令清单 ⊇ `generate_handler!` 注册命令 |
| `test_readme_lists_no_phantom_commands` (`:1395`) | 反向：README 不得列注册表里不存在的命令 |
| `test_default_host_still_points_to_desktop_web` (`:1405`) | `tauri.conf.json` 的 `frontendDist` 含 `desktop-web`；`tauri.conf.old-ui.json`、`scripts/build-old-ui.sh` 必须不存在 |
| `test_old_ui_archive_is_gone` (`:1417`) | `ui/src`、`ui/dist`、`ui/dist-web`、`scripts/build-web.sh` 必须不存在 |
| `test_only_core_bridge_is_registered` (`:1438`) | 注册命令精确等于 `core_dispatch/core_subscribe/core_capabilities` + `NATIVE_PLATFORM_COMMANDS` 白名单 |

本轮在 `apps/desktop-web` 与 `docs/` 下的标记改动不触碰上述任何文件，故该测试应保持绿；
**严禁为了让文档/注释"通过"而修改 `test_ci.py` 的断言或 `known-gaps.json` 的 `blocks_release`。**

---

## 9. 本轮门禁记录（真实输出）

> 以下命令在 `r2/docs` 分支、`f79cbe5` 工作树执行；输出为实际粘贴，失败必须如实记录。

- `python3 -m unittest ci.jobs.tests.test_ci.OldUiRetirementTest`：见提交前回填（第 10 节）。
- `cd apps/desktop-web && npm run build`（含 `pretypecheck` 生成 lock-policy、`tsc`、`vite build`）：见第 10 节。
- `cd apps/desktop-web && npm run check:host`（`--require-built`）：见第 10 节。

---

## 10. 本轮门禁记录（`r2/docs` @ `f79cbe5`，真实输出摘要）

> 本轮只改 `.html` / `.md`（`index.html` 注释、`src/features/DEPRECATED.md`、`docs/*.md`），
> **未改任何 `.ts/.tsx`**，故按任务约定不强制跑 `vitest`；`tsc --noEmit` 已随 `npm run build` 执行并通过。

1. `python3 -m unittest ci.jobs.tests.test_ci.OldUiRetirementTest`：

   ```
   ......
   ----------------------------------------------------------------------
   Ran 6 tests in 0.041s

   OK
   ```

2. `cd apps/desktop-web && npm run build`（`prebuild` 生成 `src/generated/lock-policy.ts`（不提交）→ `tsc --noEmit` → `vite build`）：

   ```
   > wxlike-desktop-web@0.1.0 build
   > npm run typecheck && vite build
   > tsc --noEmit
   ✓ 1925 modules transformed.
   dist/win.html                               0.75 kB │ gzip:   0.43 kB
   dist/index.html                             2.25 kB │ gzip:   1.39 kB
   ...（assets 略）...
   ✓ built in 27.11s
   ```

   双产物同时存在，再次印证第 2.2 节"Vite 层未收敛、`dist/index.html` 仍产出"。

3. `cd apps/desktop-web && npm run check:host`（`--require-built`，build 之后）：

   ```
   · frontendDist = ../../apps/desktop-web/dist（新 UI）
   · 产物已就位：apps/desktop-web/dist/index.html
   · 旧 UI 逃生阀已退役：tauri.conf.old-ui.json 不存在
   · tauri.conf.new-ui.json 与默认配置一致（保留为文档别名）
   · 前端 meta CSP #1 取自：apps/desktop-web/dist/index.html #1（构建产物）
   · 前端 meta CSP #2 取自：apps/desktop-web/vite.config.ts CSP_STRICT（源码）
   · 本次核对：3 份宿主配置 × 2 份前端 meta
   OK: 默认桌面宿主 = 新 UI，桥在双 CSP 交集下存活，产物已就位
   ```

   注意：`check:host` 仍要求 `dist/index.html`（见 `scripts/check-tauri-host.mjs:220,229-234`），
   这正是第 7 节"删除 index.html 前必须先改 check:host"的原因。

---

## 11. 第二轮门禁复跑（`r2/docs2` @ `bd8ef27`，真实输出摘要）

> 第二轮仅改 `docs/**`（两篇盘点文档 + 本台账），**未改任何 `.ts/.tsx`、未动 `.github/workflows/**`**，
> 故不跑全量 `vitest`；`tsc --noEmit` 随 `npm run build` 通过。基线 `bd8ef27` 已含 0.4.1 版本 bump。

1. `python3 -m unittest ci.jobs.tests.test_ci.OldUiRetirementTest`：

   ```
   ......
   ----------------------------------------------------------------------
   Ran 6 tests in 0.034s

   OK
   ```

2. `cd apps/desktop-web && npm run build`（`pretypecheck` 生成 `src/generated/lock-policy.ts`（不提交）→ `tsc --noEmit` → `vite build`）：

   ```
   ✓ 1925 modules transformed.
   dist/win.html                               0.75 kB │ gzip:   0.43 kB
   dist/index.html                             2.25 kB │ gzip:   1.40 kB
   ...（assets 略；chunk 体积/动态导入为既有非致命告警）...
   ✓ built in 24.81s
   ```

3. `cd apps/desktop-web && npm run check:host`（build 之后）：

   ```
   · 产物已就位：apps/desktop-web/dist/index.html
   · 旧 UI 逃生阀已退役：tauri.conf.old-ui.json 不存在
   · tauri.conf.new-ui.json 与默认配置一致（保留为文档别名）
   · 本次核对：3 份宿主配置 × 2 份前端 meta
   OK: 默认桌面宿主 = 新 UI，桥在双 CSP 交集下存活，产物已就位
   ```

   结论与第 10 节一致：打包宿主唯一加载 `win.html`，但 Vite 双入口与 `check:host` 对 `dist/index.html`
   的强制要求仍未收敛（见第 2、7 节）；本轮只做文档收尾，未删除旧入口。

---

## 12. 退役执行记录（`r42/ui` 分支，2026-12-10 落地）

> 本节是第 1–11 节「退役前台账」的**执行结果**。旧 Web UI
> （`index.html → src/main.tsx → src/app.tsx → src/features/**`）已在本分支彻底删除，
> 产品唯一前端入口为新 UI `win.html → src/win/main.tsx`。

### 12.1 退役决定

- **决定**：旧 Web 壳（demo/旧壳那一套）正式退役，不再维护、不再作为打包入口；
  Tauri 主窗口与 Vite 唯一 build input 均为 `win.html`。
- **执行分支**：`r42/ui`（基线 `7e0ec8f` = `origin/main`）；按主控要求**不 squash、不 push、不开 PR**。
- **退役前最后快照**：annotated tag **`legacy-ui-final`** 指向基线 commit **`7e0ec8f`**
  （`git rev-parse legacy-ui-final` = `c5deac5a4376655326a3f6326c81b24b1ce7d255` 为 tag 对象 SHA；
  `git rev-parse legacy-ui-final^{commit}` = `7e0ec8f`）。删除前的全部旧代码都可从该 tag 恢复。

### 12.2 删除清单与 commit

- `src/features/**` 完整 **117** 个文件清单（含目录内 `DEPRECATED.md`）：
  [`docs/legacy-ui-manifest.txt`](./legacy-ui-manifest.txt)（一行一个，仓库根相对路径）。
- 删除 commit（`src/features/**` + `src/app.tsx` + `src/main.tsx` + 经引用核查确认无保留方的旧 shell/lib/test 文件）：
  **`9b388db`**（`refactor(desktop-web): 退役旧 Web UI，Vite 收敛为 win.html 单入口`）。
- 本次删除文件总数：**151**（features 117 个 + 旧入口/样式/旧 shell/lib/test 34 个；以 `git show --stat 9b388db` 为准：160 files changed, 151 deletions, 8 modifications, 1 addition）。
- 守卫与测试修正、文档回填在后续 commit（`check-tauri-host.mjs` 断言更新、`core-transport.test.ts` 注入探针去旧路径化）。
- 配置收敛与守卫修正：Vite 收敛为 `win.html` 单入口、根 `index.html` 改为 `public/index.html` 静态跳转、
  `scripts/check-tauri-host.mjs` 改为断言 `dist/win.html` 与 Tauri `url=win.html`、`dist/index.html` 不得含旧壳 bundle 痕迹。

### 12.3 恢复命令

只恢复旧 UI 业务代码到工作区（不切分支、不影响当前新 UI 运行）：

```bash
git checkout legacy-ui-final -- apps/desktop-web/src/features \
  apps/desktop-web/src/app.tsx apps/desktop-web/src/main.tsx
```

如需恢复整个旧 Web 壳（含旧 `index.html`、旧 shell/lib 与旧测试；注意这会同时把
`apps/desktop-web` 下被本分支修改过的配置文件回退到 tag 版本）：

```bash
git checkout legacy-ui-final -- apps/desktop-web
```

恢复后的旧壳仅作历史参考：本分支已移除旧 Vite 双入口与 `check:host` 旧断言，
直接 `npm run build` 不会再构建旧壳；要重新跑通旧壳构建，需同时回退本分支的配置/守卫 commit。

### 12.4 保留的旧层文件（因仍被新 UI 或保留守卫引用，未删）

> 原则：`src/win/**` 传递 import 闭包内的共享模块、以及被保留脚本/测试作为数据源引用的模块一律保留；
> 逐文件引用证据如下（Grep 实测，非一刀切删除）。

- **新 UI 运行时传递依赖（`src/win/**` import 闭包，必须保留）**：
  - `src/shell/core-contract.ts`（win 直接引用，零依赖契约层）；
  - `src/shell/cursor-store.ts` + `cursor-store.test.ts`（win 会话游标存储）；
  - `src/shell/models.ts`（被 `adapters/fixture/fixture-core.ts`、`fixture-data.ts` 引用）；
  - `src/shell/platform/port.ts`（`adapters/tauri-core.ts` 的平台桥端口）；
  - `src/shell/adapters/**`（`index.ts`、`tauri-core.ts`、`wasm-core.ts`、`unavailable-core.ts`、
    `fixture/fixture-core.ts`、`fixture-data.ts` 及 `index/tauri-core/wasm-core` 三个测试；
    `win/service/core-client.ts` 经 `../../shell/adapters/index` 引用）。
- **被保留守卫/测试作为数据源引用（非 win 运行时，但删除会让保留门禁变红）**：
  - `src/lib/http.ts`、`src/lib/core-transport.ts`、`src/lib/domain-registry.ts` 及
    `core-transport.test.ts`（78 用例）：`scripts/check-core-transport.mjs`（#294 遗留出口守卫）
    的解析数据源与注入证明测试；
  - `src/shell/platform/web-platform.ts`：被 `src/lib/core-transport.ts` import `clearBrowserSecretCache`；
  - `src/shell/lock-policy.ts` + `lock-policy.test.ts`：代码生成管线 `scripts/gen-lock-policy-ts.mjs`
    生成 `src/generated/lock-policy.ts` 并由其消费，属自包含策略模块（新 UI 暂未直接引用；
    保留以避免拆代码生成契约，后续 win 若不采用可单独退役）。
- **测试/类型基础设施**：`src/test/setup.ts`（vitest `setupFiles`）、`src/host-config.test.ts`
  （`check:host` 守卫的 vitest 用例）、`src/vite-env.d.ts`、`src/wxlike-core.d.ts`；
  `src/generated/lock-policy.ts` 为生成产物（gitignore，不入库）。

### 12.5 验证结果（真实命令输出摘要，2026-12-10）

| 命令（`apps/desktop-web` 下按序） | 退出码 | 结果 |
| --- | --- | --- |
| `node ../../scripts/gen-lock-policy-ts.mjs` | 0 | 生成 `src/generated/lock-policy.ts`（allow=23 deny=9 deny_prefixes=2） |
| `WX_WIN_BUILD=1 npx tsc --noEmit` | 0 | 无类型错误 |
| `npm run build` | 0 | 仅产出 `dist/win.html` + `dist/assets/*`（win 入口）；`dist/index.html` 为 public 静态跳转 |
| `npm run check:host` | 0 | `OK: 默认桌面宿主 = 新 UI，桥在双 CSP 交集下存活，产物已就位`；3 份宿主配置 × 2 份前端 meta |
| `npx vitest run --maxWorkers=1` | 0 | **21 文件 / 219 用例全部通过**（397.94s）；基线 55 文件 / 476 用例，减少的 34 个测试文件全部属于被删旧 UI（features 23 + 旧 shell 8 + 旧 lib 2 + domain-gate 1），`src/win/**` 测试 14→14 未删 |
| `npx eslint .` | 0 | 0 error；4 warning 均在未改动的 `src/win/**` 文件（react-hooks/exhaustive-deps 既有告警） |

CI 自身脚本单测：`PATH=/home/user/.cargo/bin:$PATH python3 -m unittest discover -s ci/jobs/tests`
→ **Ran 214 tests, OK (skipped=2)，退出码 0**；本轮未修改任何 Python 断言（该套件不断言 `dist/index.html`）。

`npm run build` 后 `dist/` 清单：

```
dist/index.html
dist/win.html
dist/assets/core-BUhCcD2K.js
dist/assets/event-Cs6lN1fb.js
dist/assets/wasm-core-Bm4ApxU8.js
dist/assets/win-Bm88HHRY.css
dist/assets/win-D9AhevAq.js
dist/assets/wxlike-core-BUhCcD2K.js
dist/assets/wxlike-core_bg-BLJh8w-A.wasm
```

Tauri 自洽：`ui/src-tauri/tauri.conf.json` 与 `tauri.macos.conf.json` 主窗口 `url` 均为 `win.html`
（`check-tauri-host.mjs` 新增断言），`frontendDist=../../apps/desktop-web/dist` 下 `win.html` 与跳转
`index.html` 均存在；`beforeBuildCommand` 未改（CI 在打包前于 `apps/desktop-web` 显式
`npm run build` + `npm run check:host`）。`ui/src-tauri/` 无需改动。
