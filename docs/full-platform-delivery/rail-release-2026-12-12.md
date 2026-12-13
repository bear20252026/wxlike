# Rail 修复内部构建发布记录（2026-12-12，版本 0.6.0 目标）

> 分支 `build/prefill-server`，Commit `7d03948`（已 push 到 `bear20252026/wxlike`）。
> 本轮仅做**构建触发、只读诊断、产物下载与文档回填**；未改 `.github/workflows/**`（本机 gh token 无 workflow scope），未改业务代码。
> **红线：Windows 包未签名、macOS 包 ad-hoc 签名且未公证，均为内部测试包，不是公开发布；不得把 SKIP 写成 PASS，不得伪造截图/产物。**

## 0. 结论速览

| 平台 | Run ID | 结论 | 产物（CI artifact） | 本地下载目录 | 状态 |
|---|---|---|---|---|---|
| Windows x64 | **48966846381** | success（job 5m0s） | `wxlike-windows-0.6.0-7d03948`（20,658,833 B） | `/home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-windows/` | **REAL（内部未签名包）**：CI 构建成功 + 3 个安装包下载 + SHA256 与 CI 一致 + README；未做干净 Windows 真机安装/启动 |
| macOS universal | **48969655649**（重建，headSha `44fb971`） | success（约 5m54s） | `wxlike-macos-0.6.0-44fb971`（50,593,924 B） | `/home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-macos/` | **REAL（内部 ad-hoc 包 0.6.0）**：artifact 名/文件名/包内 Info.plist 均为 0.6.0，CI 与根 SHA256 校验通过，universal 双架构、ad-hoc 未公证；未在真实 Mac 安装验证。旧 run `48966850786`（0.5.1 误标）已废弃并在交付目录标注 |

> 首轮 Windows/macOS run（`48966846381` / `48966850786`，commit `7d03948`）均为 `workflow_dispatch` 手动触发；`gh api .../actions/runs?head_sha=7d03948` 确认该 commit 上**仅有这两条 run**，没有 `ci.yml` 运行。
> macOS 首轮因 `tauri.macos.conf.json:4` 仍为 0.5.1 误标，代码 owner 在 commit **`44fb971`** 修复后重建为 run **`48969655649`**（见 §3）。

---

## 1. Workflow 分析（触发 / 命名 / 下载 / 失败点）

### 1.1 触发与跟踪命令（已执行）

```bash
# 触发（仅 dispatch，不改 workflow 文件）
gh workflow run windows-installer.yml --ref build/prefill-server
gh workflow run macos-installer.yml  --ref build/prefill-server

# 取 run id
gh run list --workflow=windows-installer.yml --limit 3 --json databaseId,status,conclusion,headSha,createdAt
gh run list --workflow=macos-installer.yml  --limit 3 --json databaseId,status,conclusion,headSha,createdAt

# 跟踪（≥60s 间隔，避免高频轮询）
gh run watch 48966846381 --interval 60 --exit-status
gh run watch 48966850786 --interval 60 --exit-status

# 下载（cwd 非 git 仓库时必须 -R，否则 gh 报 not a git repository）
gh run download 48966846381 -R bear20252026/wxlike -D /home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-windows
gh run download 48966850786 -R bear20252026/wxlike -D /home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-macos
```

### 1.2 `windows-installer.yml`（`windows-latest`，`WX_WIN_BUILD=1`，timeout 60min）

- **触发**：仅 `workflow_dispatch`；`permissions: contents: read`；`concurrency` 按 ref 分组且 `cancel-in-progress: true`（同 ref 重复触发会取消旧 run）。
- **步骤**：checkout → Node 22（`cache: npm`，`cache-dependency-path: apps/desktop-web/package-lock.json`）→ Rust stable MSVC（target `x86_64-pc-windows-msvc`）→ rust-cache（`workspaces: ui/src-tauri -> target`，key `windows-installer-v1`）→ `npm ci`（`apps/desktop-web`）→ `npm run build` → `npm run check:host` → 断言 `dist/win.html` 与 `dist/assets` 存在 → `npx @tauri-apps/cli@2.9.0 build --ci --bundles nsis,msi`（工作目录 `ui`）→ 生成 `SHA256SUMS.txt`（pwsh `Get-FileHash`，三字段：hash/size/相对路径）→ 解析 artifact 名 → upload-artifact（`if-no-files-found: error`，retention 30d）。
- **Artifact 命名规则**：`wxlike-windows-<tauri.conf.json version>-<github.sha 前 7 位>`；本次 = `wxlike-windows-0.6.0-7d03948`。
- **下载命令**：`gh run download 48966846381 -R bear20252026/wxlike -D <dir>`；解压后目录 `wxlike-windows-0.6.0-7d03948/`，含 `msi/*.msi`、`nsis/*.exe`、`SHA256SUMS.txt`。
- **可能失败点（只读分析，未发生）**：
  1. `npm ci` 要求 `package-lock.json` 与 `package.json`（0.6.0）同步，否则锁文件校验失败；
  2. `npm run build`/`check:host` 或 `WX_WIN_BUILD=1` 下 vite 对 `wxlike-core` external 处理回归，会导致前端构建失败；
  3. Rust workspace（`ui/src-tauri` + `crates/**`）在干净 HEAD 上的跨 crate 编译错误（本次父代理已排除未提交的 `crates/server` 在途改动，CI 读到干净 `7d03948`）；
  4. Tauri CLI 2.9.0 运行时 `npx` 下载、NSIS/WiX 工具链或 `dist/win.html` 缺失（步骤内有显式断言）；
  5. 上传阶段 `if-no-files-found: error`（bundle 目录无 msi/exe）；
  6. Node 20 deprecation 警告（actions 被强制跑在 Node 24）当前仅警告，非失败。
- **签名**：**不复用** `release.yml`/`ci.yml` 的签名 secrets，产物天然 unsigned（设计如此）。

### 1.3 `macos-installer.yml`（`macos-latest`，`WX_WIN_BUILD=1`，timeout 120min）

- **触发**：仅 `workflow_dispatch`；`permissions: contents: read`；同样按 ref 并发取消。
- **步骤**：checkout → Node 22（npm cache）→ Rust stable + targets `aarch64-apple-darwin,x86_64-apple-darwin` → rust-cache（key `macos-installer-v1`）→ `npm ci` → `npm run build` → `check:host` → 断言 `dist/index.html` 与 `dist/win.html` → Tauri universal 构建（`--target universal-apple-darwin --bundles app,dmg`，若存在 `src-tauri/tauri.macos.conf.json` 则 `--config` 深合并）→ 定位 `.app`/`.dmg` → `codesign --force --deep --sign -`（ad-hoc，`--verify` 仅信息性 `|| true`）→ 用签名后 `.app` 重建 dmg（`ditto` + `hdiutil create -ov -format UDZO` + `hdiutil verify`）并 ad-hoc 签 dmg → 写 `SIGNING.txt`/`LIPO.txt` → 打 `.app.tar.gz` 并生成 `SHA256SUMS`（`shasum -a 256`，仅 dmg + tar.gz）→ `bash scripts/mac-verify.sh` 健康检查 → `bash scripts/mac-config-check.sh`（非致命）→ 解析 artifact 名 → upload。
- **Artifact 命名规则**：`wxlike-macos-<tauri.macos.conf.json version>-<short_sha>`；**本次 = `wxlike-macos-0.5.1-7d03948`（版本缺陷，见 §3）**。
- **下载命令**：`gh run download 48966850786 -R bear20252026/wxlike -D <dir>`；解压后含 `dmg/*.dmg`、`macos/WxLike.app/`、`WxLike_*.app.tar.gz`、`SHA256SUMS`、`SIGNING.txt`、`LIPO.txt`。
- **可能失败点（只读分析，未发生）**：
  1. 同 Windows 的 npm/前端/Rust 编译风险；universal 双架构编译耗时更长（timeout 120min）；
  2. `WX_WIN_BUILD=1` 是 macOS 侧必需（workflow 注释：`packages/wasm-client` 无预构建时 `wxlike-core` 解析失败，该 env 让 vite 将其设为 external）；
  3. `tauri.macos.conf.json` 覆盖配置缺失/格式错误（缺失时仅 warning 并用基础配置；存在时深合并，**其 version 直接决定产物名与包版本**）；
  4. `codesign`/`hdiutil`/`ditto` 失败、`hdiutil verify` 不通过、`scripts/mac-verify.sh` 健康检查失败；
  5. 上传 `if-no-files-found: error`；Node 20 deprecation 警告（非失败）。
- **签名/公证**：**ad-hoc 签名、无 Developer ID、未公证**（`SIGNING.txt` 明确 `Signature=adhoc`、`TeamIdentifier=not set`）；Gatekeeper 需手动放行。

---

## 2. Windows 内部包（Run 48966846381）

- 状态：**success**（job `build-windows-x64`，ID 150608468019，5m0s）。
- 产物目录：`/home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-windows/`
- 安装包（下载后本地 SHA256 与 CI `SHA256SUMS.txt` 比对 MATCH；根 `SHA256SUMS` 已 `sha256sum -c` 通过）：

| 文件 | 大小 (B) | SHA-256 |
|---|---:|---|
| `wxlike-windows-0.6.0-7d03948/msi/WxLike_0.6.0_x64_en-US.msi` | 7,815,168 | `ba1e6c8f899b6838c1f46b24e05e138789fedd4f06bf675efa1313e6cbef1043` |
| `wxlike-windows-0.6.0-7d03948/msi/WxLike_0.6.0_x64_zh-CN.msi` | 7,811,072 | `0e9328f614ea545be7de2356999835b885fe232bc5ed90f2205e040d6cacf4d1` |
| `wxlike-windows-0.6.0-7d03948/nsis/WxLike_0.6.0_x64-setup.exe` | 5,485,586 | `dfcd4b6ff0b236d539e97a90145445fe1400ebdb7f76f77ade7572e5b9fcb018` |

- 安装/卸载/限制：见该目录 `README.md`。**未签名、未在干净 Windows 真机安装启动验证**；CI 仅证明构建成功。

## 3. macOS 内部包（Run 48969655649，commit 44fb971，0.6.0）

- 状态：**success**（job `build-macos-universal`，约 5m54s，2026-12-12T11:38:07Z → 11:44:01Z）。
- 触发背景：首轮 run `48966850786`（`7d03948`）因 `tauri.macos.conf.json:4` 仍为 0.5.1 产出误标包；代码 owner 在 commit **`44fb971`** 将其升至 0.6.0 并重建本 run（QA 未改 `ui/**`）。
- 产物目录：`/home/user/Doubao/chats/38455306599034882/deliverable-0.6.0-macos/`
- 产物（CI `SHA256SUMS` 经 `sha256sum -c` 全部 OK；下载后根 `SHA256SUMS` 对 artifact 内 13 项常规文件 `sha256sum -c` 全部 OK）：

| 文件 | 大小 (B) | SHA-256 |
|---|---:|---|
| `wxlike-macos-0.6.0-44fb971/dmg/WxLike_0.6.0_universal.dmg` | 17,830,836 | `1878841330e7dffa142d385f0f3357da1906c79e680b7cfb28f9c77cbe32a0b2` |
| `wxlike-macos-0.6.0-44fb971/WxLike_0.6.0_universal.app.tar.gz` | 16,231,349 | `7886da9d96be9f85e1f809fb8df7e36fc4ebc37630823998bc3370103b8043bd` |

- **版本核实（已通过）**：`macos/WxLike.app/Contents/Info.plist` 的 `CFBundleShortVersionString=0.6.0`、`CFBundleVersion=0.6.0`；CI artifact 名 `wxlike-macos-0.6.0-44fb971` 与 dmg/tgz 文件名均为 0.6.0。
- 架构/签名证据：`LIPO.txt` 实测 `x86_64 arm64`（universal）；`SIGNING.txt` 实测 `Signature=adhoc`、`TeamIdentifier=not set`、`Format=app bundle with Mach-O universal (x86_64 arm64)`，**未公证**；构建证据 `VersionMin=720896`（约 macOS 11.0，实际兼容以真机为准）。
- 安装 / Gatekeeper 绕过（`xattr -dr com.apple.quarantine /Applications/WxLike.app`）/ 卸载 / 限制：见该目录 `README.md`。**ad-hoc 未公证、未在真实 Mac 安装启动验证、仅内部测试**。

### 3.1 旧 0.5.1 误标包（Run 48966850786，已废弃）

- 首轮 macOS run `48966850786`（commit `7d03948`，success，7m18s）产出 `wxlike-macos-0.5.1-7d03948`（dmg `cce08615a54976325b5154c8b26bc1dc9bb1a2819dccbbcd0eec3d9968afb419`、tar.gz `826ef53ed986cd71414286d53cbd8a9481bcd2a0a0bc4dd971d72aa76f4f2e37`，CI 校验当时 OK），但包内 `Info.plist` 为 0.5.1，与源码 0.6.0 目标不符，**属误标版本**。
- 处置：下载目录内已重命名为 `DEPRECATED-wxlike-macos-0.5.1-mislabeled-7d03948/` 并写入 `DEPRECATED-0.5.1-mislabeled.txt`；不进入交付根 `SHA256SUMS`，禁止与 0.6.0 混用/分发；保留仅为审计对照（QA 选择非破坏性重命名标注，未删除）。

## 4. CI 中 Rail 测试结果（诚实口径）

- **两条 installer workflow 均不运行 vitest**：其步骤为 `npm ci`、`npm run build`、`check:host`、Tauri 打包与签名/校验，没有 `npm run test`/`vitest` 步骤（见 §1.2/§1.3 与 workflow 原文）。
- `gh api .../actions/runs?head_sha=7d03948` 确认该 commit 上**仅有这两条 workflow_dispatch run**；`ci.yml` 最近一次运行在更早 commit（`b821c9e`，2026-12-12T03:46Z），**7d03948 无 ci.yml 运行**，因此没有该 commit 的 CI vitest 运行时证据。
- 本机 Rail 相关证据（分层，不得互相替代）：
  1. 静态契约 `node artifacts/agent-reports/rail-css-contract.mjs` → **16/16 PASS**（win.css 无 `.wx-rail{display:none}`、759/559 档布局锁、macos.css `display:flex` 锁、swipe/shell/main 渲染锁）；
  2. 另一代理的 Linux Chromium 布局/点击测量（`artifacts/agent-reports/rail-layout-evidence.txt`、`rail-click-evidence.txt`、`rail-evidence-*.png`）——浏览器 CSS 布局证据，非 Tauri 运行产物；
  3. **vitest 运行时（2026-12-12 晚补跑。口径：CI 未跑 vitest，以下为本机结果；本机 worker 池不稳定，threads 池为诊断性复跑，不等同 CI）**：
     - **Rail 用例在 threads 池下通过**：`src/win/shell/rail-compact.test.tsx` **7/7 passed**（threads 全量复跑内 231ms）、`src/win/shell/rail.test.tsx` **3/3 passed**、`src/win/macos/swipe-rail.test.ts` **2/2 passed**、`src/win/macos/integration.test.tsx` **9/9 passed**。
     - **默认 forks 池当前在本机启动握手超时**：单跑 `settings.test.tsx` 复现 `Failed to start forks worker … Timeout waiting for worker to respond`（60.04s，rc=1，no tests）；当时 overlay 10%、`/dev/shm` 225M、可用内存约 6.2G、load 低，故不能简单归因磁盘。此前 overlay 打满（95%/100%）确为已复现诱因之一，腾空间后 rail-compact 曾 7/7。`scripts/qa/verify-all.sh` S31 保留该签名分类为 `SKIP(环境级 NOT_RUN)`，**SKIP 不是 PASS**；真实断言失败仍判 FAIL。
     - **父代理 task-41 默认池全量日志 `/tmp/vitest-full.log` 不完整**：进程在写出最终汇总前结束（无 `Test Files/Tests` 汇总、无 `EXIT=`）；仅可见 6 个文件结果：`messages-flow` 12、`group-settings` 12、`contacts` 11、`chat` 12 全过，`settings.test.tsx` 9 用例中 1 failed（`app.info 无有效版本时回退构建常量 VITE_APP_VERSION，不伪造`，× 1016ms），`core-transport.test.ts` 0 test。**不得据此编造全量 passed/failed 总数。**
     - **QA 诊断性 threads 池全量复跑（task-57，`--pool=threads`，Duration 628s，`VITEST_EXIT=1`）**：cargo 高负载（load≈12）下 15 个文件 `Failed to start threads worker / Timeout waiting for worker to respond`，汇总仅覆盖成功起 worker 的 **19 个文件 / 108 用例：17 文件 passed、2 文件 failed；101 passed / 7 failed**。失败明细：
       1. `src/win/pages/notification-pipeline.test.ts`（15 用例，**7 failed**）：纯决策 `decideIncomingNotification` 2 条（`入站且非聚焦/非免打扰/窗口外 → ok`、`前台聚焦但在别的会话 → 仍通知`）实际得到 `{notify:false,reason:'deduped'}` 而非期望 `{notify:true,reason:'ok'}`（`notification-pipeline.test.ts:101`、`:116`）；`IncomingMessageNotifier` 控制器 5 条（`:157`、`:173`、`:189`、`:209`、`:221`）报 `expected "vi.fn()" to be called 1 times, but got 0 times`（系统桥 mock 未被调用）。
       2. `src/shell/adapters/wasm-core.test.ts`（0 test，收集错误）：`Failed to resolve import "wxlike-core" from "src/shell/adapters/wasm-core.ts"`——本机未设 `WX_WIN_BUILD=1`、未预构建 wasm-client 所致（CI workflow 设 `WX_WIN_BUILD=1` 并先 `npm run build`），属本地构建配置差异，非已确认业务缺陷。
     - **隔离 threads 单跑 `settings.test.tsx`（24.29s，8 passed / 1 failed）**：失败用例 `app.info 无有效版本时回退构建常量 VITE_APP_VERSION，不伪造`（`settings.test.tsx:257`）期望 `/v0\.5\.1-/`（测试注释称 vite define 注入 package.json version=0.5.1），实际渲染 `v0.0.0 - win · 真实服务态`、来源标注“构建常量 VITE_APP_VERSION”。即回退分支被走到，但本机直跑 `vitest`（非 `npm run`）下注入常量解析为 `0.0.0`，且测试硬编码期望仍为旧版本 `0.5.1`（版本已统一 0.6.0）。**QA 未改 `apps/desktop-web` 业务代码/测试，仅上报，由代码 owner 判定是测试期望过期还是 define/回退缺陷。**
     - **顺序 threads 复跑（task-61，`--pool=threads --no-file-parallelism`）+ 5 个小文件单独补跑，已覆盖磁盘全部 34 个测试文件**（`find src -name '*.test.{ts,tsx}'` = 34；两次运行文件集不相交，union `MISSING=[]`）：顺序运行在外部中断前刷出 29 个文件头（按文件头汇总 **307 用例、9 failed**，无最终 reporter 汇总行/`EXIT=`），其余 5 个文件（`shell/adapters/index`、`shell/cursor-store`、`shell/lock-policy`、`win/macos/swipe-rail`、`win/service/file-chunk`）单独 threads 复跑 **23/23 passed**。合计 **330 用例：321 passed / 9 failed**（307+23 求和；`wasm-core` 0 用例收集错误不计入）。9 个失败 = `notification-pipeline` 7 + `settings` 1 + `macos/context-menu` 1。
       - 新增 `macos/context-menu.test.ts` 失败（隔离 threads 复跑 8 passed / 1 failed，`context-menu.test.ts:117`）：`buildContactMenu`「真实联系人：星标切换走 contact.setStar」断言 `findItem(items,"取消星标").disabled` 期望 `false`，实际 `undefined`（菜单项缺 `disabled` 字段或未取到该项）；纯函数、可稳定复现，QA 未改码，上报 owner。
       - 其余 **30 个产出用例的文件全部通过**，含 `core-transport` 78、`app-service` 17、`core-client` 18、`tauri-core` 18、`window-size` 13、`host-config` 6 等；Rail 相关 `rail-compact` 7/7、`rail.test` 3/3、`swipe-rail` 2/2、`macos/integration` 9/9 全过。
     - **口径限制（务必保留）**：以上为本机 **threads 池诊断**结果（默认 forks 池在本机当前启动握手超时，见上），**不是 CI 结果**；installer workflow 不跑 vitest、`44fb971`/`7d03948` 无 ci.yml run。正式证据仍需 CI/稳定机默认池（`WX_WIN_BUILD=1`、预构建 wasm）复跑。
- **待补**：在 `ci.yml`/专门测试 workflow 的 runner（默认 forks 池、`WX_WIN_BUILD=1`、预构建 wasm）上对 `44fb971`（或后续 commit）复跑全量 vitest 并回填原始汇总；在此之前不得声称 Rail 已获 CI 测试通过，也不得把本机 threads 诊断结果等同于 CI。

## 5. QA 脚本本轮增强（`scripts/qa/verify-all.sh`）

- 新增 **S33 Rail 契约静态断言**：复用 `artifacts/agent-reports/rail-css-contract.mjs`（缺失则 SKIP），`node artifacts/agent-reports/rail-css-contract.mjs`。
- **S30 desktop tsc**：本轮实跑 `tsc --noEmit` rc=0（父代理补齐 `register` 绑定与 mock 类型后）。
- **S31 vitest 分类器收紧**：仅当命中启动握手签名（`Failed to start forks worker` / `Timeout waiting for worker to respond`）且无真实测试失败，或外层超时(124/137)且无断言失败时，才记 `SKIP(环境级 NOT_RUN)` 并把原始错误摘录写入日志；**真实断言失败（如 qa-run-2 的 1 failed + `×`）仍为 FAIL**（已用旧日志反例验证不会被裸 `vitest-pool` 误判为 SKIP）。注释根因口径已按父代理澄清更新：磁盘不足（overlay 95%/100%）是已复现诱因之一（腾空间后 rail-compact 曾 7/7），但 2026-12-12 晚在磁盘空闲时 forks 池仍复现 60s 握手超时、`--pool=threads` 可跑，故注释同时提示复跑前查 `df -h/df -i`、`/dev/shm`、残留进程，必要时用 threads 池诊断；签名保留以避免误判，SKIP 绝不写成 PASS。

## 6. 待回填 / 待批准

| 项 | 状态 | 所需外部输入 / 动作 |
|---|---|---|
| Windows 干净真机安装+启动+Rail 冒烟 | 待回填 | 内部 Windows 测试机与人工/自动化冒烟记录（截图/日志） |
| macOS 版本号修复并重建 0.6.0 包 | **DONE（内部 ad-hoc 包）** | commit `44fb971` 升 `tauri.macos.conf.json`→0.6.0；run `48969655649` success；产物/校验/Info.plist 均 0.6.0，见 §3；仍缺真机安装冒烟与公证 |
| macOS 真实 Mac 安装+Gatekeeper 放行+Rail 冒烟 | 待回填 | 内部 macOS 测试机（x86_64/arm64）与验证记录 |
| CI vitest（Rail 用例）正式结果 | BLOCKED（CI 触发）；本机仅有诊断性部分结果 | installer workflow 不跑 vitest、`44fb971`/`7d03948` 无 ci.yml run；需在 `ci.yml`/测试 workflow（默认 forks、`WX_WIN_BUILD=1`、预构建 wasm）对 `44fb971` 或后续 commit 复跑并回填。本机 threads 诊断见 §4（Rail 用例通过；notification-pipeline 7 failed、settings 1 failed 待 owner 判定） |
| 公开发布 / 签名 / 公证 | BLOCKED | Windows 代码签名证书、macOS Developer ID + 公证、域名/分发渠道；当前仅内部包 |
| 生产服务端联调 | BLOCKED | 见 `pending-server-approval-2026-12-12.md` C-01..C-11，需用户逐项批准 |

## 7. 复跑与校验命令

```bash
# 重新触发（仅在需要重建时；会取消同 ref 旧 run）
gh workflow run windows-installer.yml --ref build/prefill-server
gh workflow run macos-installer.yml  --ref build/prefill-server

# 下载并校验
gh run download <run-id> -R bear20252026/wxlike -D <dir>
cd <dir> && sha256sum -c SHA256SUMS        # macOS 用 shasum -a 256 -c

# 本机 QA 汇总（含 S30/S31/S33）
bash scripts/qa/verify-all.sh
```
