# QA 验证报告（2026-12-12，分支 `build/prefill-server`）

- 执行者：QA/验证子代理（只读验证 + 文档，**未改任何业务代码，未做任何 git 写操作，未连接生产服务器**）
- 工作树：`/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 基线 HEAD：`570f949433c655221bcdceb8ab3f3b7418534ffd`（短 `570f949`）
- 工具链：node v22.23.4 / npm / python3.12.11（**无 pytest**）/ cargo 1.100.0（`$HOME/.cargo/bin`）
- 本轮规范复跑：**qa-run-2**（`time_utc=2026-12-12T09:50:05Z`，即北京时间 17:50），完整跑通 S00–S56。

> 本报告只记录可由仓库文件、命令输出、CI run id 或任务给定产物核实的事实；未跑过的一律标 unverified/BLOCKED，不写成已完成。

---

## 1. 结论摘要（先读）

1. **可复跑脚本已落地并真实跑通**：`scripts/qa/verify-all.sh` 一条命令串起 git 快照 → Rust 构建/测试 → 绑定校验 → desktop-web typecheck/test/lint → CI 作业测试 → Android/iOS 静态盘点，输出每项 PASS/FAIL/SKIP、rc、原始命令与日志路径，失败不吞输出，仅在存在 FAIL 时退出码 1。qa-run-2 结果 **PASS=16 / FAIL=2 / SKIP=0**，退出码 1 来自下面两个**真实失败**，不是脚本错误。
2. **两个真实 FAIL 属于并行代理在途的 desktop-web 中间态，QA 未代修**：
   - **S30 `tsc --noEmit` rc=2**：4 条类型错误（`group-settings.tsx:82/166` 未用变量、`members.tsx:236` 可能 undefined、`app-service.ts:490` `AuthActions` 缺 `register`）。
   - **S31 `vitest run` rc=137（被 Killed）**：`group-settings.test.tsx` 12 个用例中 1 个失败（`settings.set 失败时回滚到旧 visibility 并展示真实错误`），随后 worker 超时被 SIGKILL，无最终 Test Files 汇总；属运行中资源/在途代码问题，需在稳定树复跑。
3. **Rust 与绑定、desktop-web lint、CI 作业测试、静态盘点均真实通过**（见 §3）。其中 S11 `wxlike-ffi` 56 tests passed；S40 因本机无 pytest 回退 `unittest`，218 tests OK（skipped=2）。
4. **静态盘点的工作树瞬时值 ≠ HEAD 基线**：qa-run-2 运行期间并行代理仍在改 `apps/mobile-android/**`（`WxMock.kt` 在 S50 时已被删除、`PagesD.kt` 被改），故 S50/S51/S52 是**时点中间态测量**（ABSENT / 3 引用 / 0 状态行）。HEAD `570f949` 基线已用 `git show HEAD:` 另行只读复核：**WxMock 17 个顶层演示 val、PagesD REAL 3/PARTIAL 23/DEMO 4、pages 内 `wx[A-Z]` 引用 59、Android `.kt` 56 个**（见 §4）。矩阵以 HEAD 为基线，并行改动只进「本轮并行批次结果」回填列。
5. **C 域（服务端/基础设施）11 项全部 BLOCKED**：未连接 `175.178.227.196`（不 curl/ssh/探测），逐项待用户批准，清单见 `docs/full-platform-delivery/pending-server-approval-2026-12-12.md`，无密码/密钥、无可直接执行的破坏性一键脚本。
6. **D 域 G1–G18 与 A/B/E 域**已在完成矩阵逐行标注状态与证据；无「未标注状态」行（共 81 个条目行：A13/B25/C12/D18/E13）。

---

## 2. 交付物清单与用法

### 2.1 本轮新增/追加文件（均在允许范围内）

| 文件 | 动作 | 说明 |
|---|---|---|
| `scripts/qa/verify-all.sh` | 新增（chmod +x，`bash -n` 通过） | 可复跑验证脚本，只读、不联网、不做 git 写操作 |
| `docs/full-platform-delivery/completion-matrix-2026-12-12.md` | 新增 | A/B/C/D/E 五表 81 行，基线 HEAD 570f949，含「本轮并行批次结果」回填列与回填说明 |
| `docs/full-platform-delivery/pending-server-approval-2026-12-12.md` | 新增 | C-01～C-11 逐项待批准清单（目标/命令意图/影响/回滚/验证/风险/外部输入） |
| `docs/mobile-native/known-gaps.md` | 文末追加 | 「2026-12-12 批次状态」G1–G18 表，未改历史结论 |
| `docs/win-real-demo-inventory.md` | 文末追加 §7 | 「第四轮（并行批次）待合并变更」，仅登记观察到的变化，不替并行代理断言完成 |
| `artifacts/agent-reports/qa-report.md` | 新增 | 本报告 |

未改动：`ci/jobs/policy/paths.json`、`ci/jobs/tests/**`（本轮无新增检测路径/测试的必要；本地 QA 脚本不参与 CI 选路）；未改任何 gate / required-checks；未改 `apps/mobile-android/**`、`apps/desktop-web/**`、`ui/**`、`crates/**`、`server/**`。

### 2.2 脚本用法

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill

# 标准复跑（日志默认落到 /tmp/wxlike-qa-XXXXXX，结束时打印目录）
bash scripts/qa/verify-all.sh

# 持久化日志到指定目录（本轮 qa-run-2/3 用法）
QA_LOG_DIR=/path/to/qa-run bash scripts/qa/verify-all.sh

# 查看用法
bash scripts/qa/verify-all.sh --help
```

- **退出码语义**：`0` = 无 FAIL（SKIP 与静态测量缺口不计失败）；`1` = 存在真实 FAIL（末尾汇总后退出）；`2` = 用法错误。
- **步骤**：S00 环境快照 → S01 git 只读快照 → S10 `cargo build -p wxlike-ffi` → S11 `cargo test -p wxlike-ffi` → S20/S21/S22 绑定校验 → S30 tsc → S31 vitest → S32 eslint → S40 CI 作业测试（pytest 优先，缺失回退 unittest）→ S50–S56 Android/iOS 静态盘点。
- **可重复性设计**：每步独立日志 `$QA_LOG_DIR/<id>.log` 并 `tee` 回显；`run_fn` 校验函数存在；`rc=3` 映射 SKIP；末尾写 `summary.txt` 并打印可粘贴结论；不跳过检查、不写死期望值、失败不吞输出。
- **只读与安全**：脚本内无 `git add/commit/push/checkout/reset/stash`，无 `curl/ssh/scp/wget/nc`（已 grep 自检，仅注释中出现这些词）；不连接生产服务器。
- **已知环境前提**：脚本会 `export PATH="$HOME/.cargo/bin:$PATH"`（保证 S40 的 dep-guard 子进程能找到 cargo）；desktop-web 直接调本地 `node_modules/.bin/tsc`，避免其 `pretypecheck` 重写未跟踪的 `src/generated/lock-policy.ts`；**不重装 node_modules**。

---

## 3. qa-run-2 逐项原始结果（完整复跑，PASS=16 / FAIL=2 / SKIP=0）

日志目录：`/home/user/.doubao/agent_mode/workspace/.sessions/38455306599034882/agents/s_000BV5yU7Ak/scratch/qa-run-2/`（`summary.txt` 与 `S00.log`…`S56.log`）。
下表「原始命令」取自 `summary.txt`；「关键真实输出」摘自对应日志（已去除 ANSI 颜色码）。

| 步骤 | 结果/rc | 原始命令 | 关键真实输出（摘录） |
|---|---|---|---|
| S00 | PASS / 0 | `env`、`node --version`、`python3 --version`、`cargo --version` | 环境与版本快照写入 `S00.log` |
| S01 | PASS / 0 | `git rev-parse` / `git status` / `git diff`（只读） | HEAD `570f949`、分支 `build/prefill-server`、工作树改动快照写入 `S01.log` |
| S10 | PASS / 0 | `cargo build -p wxlike-ffi` | `Finished dev profile [unoptimized + debuginfo] target(s) in 6.56s`（仅 1 条 workspace 依赖 warning：`x25519-dalek` 未使用，非错误） |
| S11 | PASS / 0 | `cargo test -p wxlike-ffi` | 5 个测试二进制：`21 passed` + `16 passed` + `7 passed` + `5 passed` + `7 passed` = **56 passed; 0 failed**；doc-tests 0 |
| S20 | PASS / 0 | `node scripts/mobile/verify-bindings.mjs --self-test` | `self-test 通过`，7 条断言（良好夹具 code=0、坏夹具退出 1、未知 action/缺失方法/缺失类型检出、KNOWN 兜底等） |
| S21 | PASS / 0 | `node scripts/mobile/verify-bindings.mjs --check-exports` | `期望导出 24 项（12 个符号 × 平台）；绑定语料文件 kotlin=1 swift=1`；`PASS: Round2 关键导出（CoreHandle token/outbox/secrets、WxlikeClient media 分片、OutboxSummary）均在生成绑定中` |
| S22 | PASS / 0 | `node scripts/mobile/verify-bindings.mjs --skip-build` | `shell files scanned: 80`；`crates/cmd actions indexed: 527; binding files: kotlin=1 swift=1`；`[types] FFI 类型引用 61 个`；`[methods] core 方法调用 115 个`；`PASS: 壳引用的 action / FFI 类型 / core 方法均能在命令表与生成绑定中找到`（静态契约校验，不替代编译/真机） |
| S30 | **FAIL / 2** | `apps/desktop-web/node_modules/.bin/tsc --noEmit -p apps/desktop-web/tsconfig.json` | 4 条 `error TS`：`group-settings.tsx(82,10) TS6133 'visibilityError' declared but never read`；`group-settings.tsx(166,9) TS6133 'onToggleVisibility' declared but never read`；`members.tsx(236,28) TS18048 'd.members' is possibly 'undefined'`；`app-service.ts(490,73) TS2345` 实参不满足 `AuthActions`（缺 `register`）。**并行代理在途代码，QA 未修** |
| S31 | **FAIL / 137** | `npm run test --prefix apps/desktop-web` | `group-settings.test.tsx (12 tests | 1 failed) 2310ms`；失败用例 `× settings.set 失败时回滚到旧 visibility 并展示真实错误`；随后 `Killed`（vitest fork worker 超时后 SIGKILL，无最终 Test Files 汇总）。**需在稳定树单独复跑** |
| S32 | PASS / 0 | `npm run lint --prefix apps/desktop-web`（eslint `--max-warnings 0`） | `> wxlike-desktop-web@0.5.1 lint` / `> eslint . --max-warnings 0`，无告警输出，rc=0 |
| S40 | PASS / 0 | `python3 -m pytest ci/jobs/tests -q`（本机无 pytest，回退 `python3 -m unittest discover -s ci/jobs/tests`） | `Ran 218 tests in 139.493s` / `OK (skipped=2)`。注：首次后台跑未 export cargo PATH 时曾有 1 个环境性失败（dep guard 子进程找不到 cargo），脚本内导出 `$HOME/.cargo/bin` 后 qa-run-2 通过 |
| S50 | PASS / 0（测量） | `grep -cE '^val wx[A-Z]' WxMock.kt` | 工作树瞬时：`ABSENT: WxMock.kt 不存在`（复跑中被并行代理删除，未提交）。**HEAD 基线=17，见 §4** |
| S51 | PASS / 0（测量） | `grep -rEo 'wx[A-Z][A-Za-z0-9_]*' …/ui/v2/pages` | 工作树瞬时：`wx[A-Z] 标识符出现总次数: 3`（`wxQrMatrix`×2、`wxCodeStyles`×1）。**HEAD 基线=59，见 §4** |
| S52 | PASS / 0（测量） | `grep -oE 'RouteStatus\(WxPage\.[A-Z_]+, "(REAL|PARTIAL|DEMO)"' PagesD.kt` | 工作树瞬时：REAL/PARTIAL/DEMO 均 0（文件被改/状态表格式变动）。**HEAD 基线 3/23/4，见 §4** |
| S53 | PASS / 0（测量） | `test -e gradlew / gradle-wrapper.jar` | `ABSENT gradlew`、`ABSENT gradlew.bat`、`ABSENT gradle/wrapper/gradle-wrapper.jar`、`PRESENT gradle/wrapper/gradle-wrapper.properties`（G2） |
| S54 | PASS / 0（测量） | `find apps/mobile-android/app/src/main/jniLibs -name '*.so'` | `*.so 数量: 0`；目录仅 `.gitkeep`（G1） |
| S55 | PASS / 0（测量） | `find apps/mobile-android/app/src/test -type f` | 2 个测试源：`SecretsInjectionTest.kt`、`ChatsPageStateTest.kt`；本机无 wrapper/SDK，**未编译运行**（G4） |
| S56 | PASS / 0（测量） | `find apps/mobile-ios …` | `*.xcodeproj 数量: 0`、`Package.swift 数量: 0`、`*Tests*.swift 数量: 0`、`xcframework 数量: 0`（G3/G4；本机 Linux 不做 xcodebuild） |

> 说明：S50–S56 的「PASS」表示**盘点命令本身成功执行并产出测量**，不表示被盘点对象满足完成标准；ABSENT/0 计数是真实测量结果，脚本不把它们判为失败（缺口测量与构建失败区分开）。

### 3.1 qa-run-1（开发期旧跑，已废弃）

脚本第一版 `run_fn` 参数顺序错误（把中文标题当命令执行，rc=127，17 步全 FAIL），已整体重写修复并经 `bash -n` 与 qa-run-2 验证。qa-run-1 日志仅留档于 agent scratch，**不作为结论依据**。

### 3.2 qa-run-3（最终复跑尝试，环境争用）

为确认可重复性另起 qa-run-3（`QA_LOG_DIR=…/scratch/qa-run-3`）。其 S00/S01 通过后，S10 `cargo build -p wxlike-ffi` 长时间停在 `Blocking waiting for file lock on build directory`——同一工作树有并行代理的 cargo 进程（`cargo build -p wxlike-platform`、`cargo test -p wxlike-translation` 等，已运行 17 分钟以上）持有 target 锁。这是**并行构建争用的环境现象，不是脚本缺陷**；qa-run-2 已在无争用窗口完整跑通，可复跑性已证明。qa-run-3 结束状态以本报告末尾「§9 最终复跑补记」为准（若完成则补 summary；若仍被锁阻塞则如实记录并停止该只读后台任务，不影响 qa-run-2 结论）。

---

## 4. HEAD `570f949` 基线静态复核（只读 `git show` / `git ls-tree`，不受工作树中间态影响）

| 测量 | 命令（只读） | HEAD 结果 |
|---|---|---|
| Android 顶层演示 val | `git show HEAD:…/ui/v2/data/WxMock.kt \| grep -cE '^val wx[A-Z]'` | **17** |
| PagesD 状态表 | `git show HEAD:…/ui/v2/pages/PagesD.kt \| grep -oE 'RouteStatus\(WxPage\.[A-Z_]+, "(REAL\|PARTIAL\|DEMO)"'` | **REAL=3 / PARTIAL=23 / DEMO=4** |
| pages 内 `wx[A-Z]` 引用 | 遍历 `git ls-tree -r HEAD …/ui/v2/pages` 各 `.kt` 后 `grep -oE 'wx[A-Z][A-Za-z0-9_]*' \| wc -l` | **59** |
| Android `.kt` 文件数 | `git ls-tree -r --name-only HEAD apps/mobile-android \| grep -c '\.kt$'` | **56** |
| Gradle wrapper | `git ls-tree -r --name-only HEAD apps/mobile-android \| grep -E 'gradlew\|gradle-wrapper.jar'` | **0**（仅 `gradle-wrapper.properties`） |
| jniLibs `.so` | `git ls-tree -r --name-only HEAD apps/mobile-android/app/src/main/jniLibs \| grep -c '\.so$'` | **0** |
| iOS 工程产物 | `git ls-tree -r --name-only HEAD apps/mobile-ios \| grep -E 'xcodeproj\|Package.swift\|xcframework'` | 实际工程产物 **0**（唯一命中是脚本名 `scripts/make-xcframework.sh`，非 xcframework 二进制）；HEAD 仅有 Swift 源码壳、`project.yml`（XcodeGen）、`scripts/build-rust.sh`、`make-xcframework.sh`、`NOT_BUILT.md` |

> 工作树磁盘上的 `apps/mobile-ios/` 与 HEAD 一致（源码壳 + project.yml + scripts），无 `.xcodeproj`/`Package.swift`/`*.xcframework`/`*Tests*.swift`。

---

## 5. 矩阵、待批准清单与文档追加

### 5.1 完成矩阵

- 路径：`docs/full-platform-delivery/completion-matrix-2026-12-12.md`
- 五表共 **81 个条目行**：A Android 13、B Windows 25（B-00～B-24 映射 win 盘点 §3）、C 服务端 12（C-01～C-12，与批准清单对齐）、D 移动端 G1–G18（18）、E 构建/QA/交付 13。
- 每行含：条目 ID、描述、状态（REAL/PARTIAL/BLOCKED/UNTOUCHED，验证类命令通过标 `REAL（验证类）` 并注明仅代表验证动作）、证据（commit/file:line/run id/产物路径/命令）、阻塞原因、下一步、「本轮并行批次结果（上层回填）」列（当前统一 `待回填`）。
- 状态纪律：产品/交付类条目无「代码提交 + 构建/测试证据 + 端到端可用」不得 REAL；C 域全部 BLOCKED 并写清外部输入；未把「代码写了」算 REAL。
- 文末有「回填说明」：上层合并并行批次并复跑后只回填最后一列，不覆盖 HEAD 基线列；升 REAL 必须补齐三类证据；C 域须逐项批准并留脱敏执行证据。

### 5.2 服务器待批准清单

- 路径：`docs/full-platform-delivery/pending-server-approval-2026-12-12.md`
- C-01～C-11：adminx 启动、SeaweedFS/S3 启动、`WXLIKE_WEB_DIR` 修复 `/app` 404、通话 UDP 40000-40010 映射、短信供应商配置、域名/TLS/Caddy/Nginx/Cloudflare、ICP 备案、SSH 密码轮换与密钥化、临时脚本清理、Trivy workflow scope 补齐、OSV 9 条 unmaintained 处置策略。
- 每项含：目标主机/容器、命令**意图**（引用仓库既有入口如 `deploy/production/up.sh`，不贴可直接复制的破坏性脚本）、影响面、回滚方式、验证方法、风险等级、所需外部输入；开头明确「**需用户逐项批准，禁止批量执行**」。
- 清单不含任何密码/密钥/令牌明文，不含一键破坏性脚本；本代理未连接 `175.178.227.196`（不 curl/ssh/探测）。

### 5.3 既有文档追加（仅文末，未改历史结论）

- `docs/mobile-native/known-gaps.md`：追加「2026-12-12 批次状态」G1–G18 表与口径说明；澄清 G16 中 `required-checks.json:21-22` 的 `android/ios` 是旧 Flutter job（`ci/jobs/mobile/job.yml:2,164`），新原生 `mobile-android`/`mobile-ios`（`ci/jobs/mobile-android/job.yml:21`、`mobile-ios/job.yml:26`）仍非阻断。
- `docs/win-real-demo-inventory.md`：追加「§7 第四轮（并行批次）待合并变更」，登记 `git diff --stat 4c61355..HEAD` 整分支 192 文件 +32730/-2328、win 域 18 文件 +1069/-21、未提交 `app-service.ts` register 在途观察；明确不替并行代理断言完成。

---

## 6. 本轮**无法验证**的项与原因（不猜测）

| 项 | 状态 | 原因 / 缺什么 |
|---|---|---|
| 生产服务器 `175.178.227.196:8099/9443` 及 C-01～C-11 实际状态 | 未验证 / BLOCKED | 任务明令禁止连接生产（不 curl/ssh/探测）；服务器操作仅写入待批准清单，需用户逐项批准并由获授权运维执行 |
| Android 编译/APK 本机复现（A-04/A-05、G1/G2） | 未验证 / BLOCKED | 本机无 Android SDK/NDK/JDK，仓库无 gradlew/wrapper jar、jniLibs 无 `.so`；S53/S54 为静态测量 |
| Android 真机/模拟器端到端（A-07、G5） | 未验证 / BLOCKED | 无设备矩阵/模拟器/真机证据；本代理为云 Linux 环境 |
| Android/iOS release 签名（A-08、G6） | 未验证 / BLOCKED | 无 keystore/证书与 `mobile-release` 环境 secret；仅有 CI run 48955763519 的 **debug** APK |
| iOS 构建（G3） | 未验证 / BLOCKED | 本机 Linux，无 macOS/Xcode；HEAD 无 `.xcodeproj`/`Package.swift`/`xcframework`，仅源码壳 + XcodeGen `project.yml` |
| Android/iOS 单元测试实际运行（A-06、G4） | 未验证 | 有 2 个 Android `.kt` 测试源、iOS 无 `*Tests*.swift`，但无 wrapper/SDK/Xcode 可执行；S55 仅列文件 |
| desktop-web S30 类型检查 | **当前失败 rc=2** | 并行代理在途代码（visibility/register），QA 按约束不改 `apps/desktop-web/**`；需稳定树复跑 |
| desktop-web S31 单测 | **当前失败 rc=137** | 1 个用例失败后 worker 被 Killed，无完整汇总；属在途代码 + 运行资源，需稳定树单独复跑 |
| CI 作业测试的 pytest 入口 | 部分验证 | 本机 python3.12 无 pytest，S40 以 `unittest discover` 回退通过（218 OK/skipped=2）；`python3 -m pytest ci/jobs/tests -q` 未在本机执行，需装 pytest 环境复跑 |
| 绑定生成产物的干净检出复现（E-04） | 未在干净检出验证 | `scripts/mobile/verify-bindings.mjs` 校验的生成绑定为 gitignored 本地产物；干净检出需先 `crates/ffi/regenerate.sh`，S20–S22 在当前已生成工作树通过 |
| APK 与 HEAD `570f949` 的对应关系（E-11） | 未证明 | 产物 `deliverable-0.5.2-real-contacts/android/app-debug.apk`（35,300,384 B，SHA256 前缀 `c96f82e9347e63194f5a`，debug 签名 0.5.2）位于主项目目录、worktree 内未检出；CI run 48955763519 细节来自任务给定，本代理未访问 GitHub 复核 run 日志 |
| 并行工作树改动的最终归属 | 时点快照 | qa-run-2/3 期间并行代理持续改 `apps/mobile-android/**`、`apps/desktop-web/**`、`crates/**`；S30/S31/S50–S52 为时点测量，合并后须以稳定树复跑为准 |
| git 提交 | 未执行 | 按约束只读 git（禁 add/commit/push/checkout/reset/stash）；脚本、文档与本报告由上层统一提交 |
| 域名/TLS/ICP/短信与生活服务凭据（C-05/C-06/C-07） | BLOCKED | 仓库外合规与供应商输入，需用户提供/批准 |

---

## 7. 复跑方式与日志

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill
QA_LOG_DIR=/home/user/.doubao/agent_mode/workspace/.sessions/38455306599034882/agents/s_000BV5yU7Ak/scratch/qa-run-final \
  bash scripts/qa/verify-all.sh
# 结束后查看：$QA_LOG_DIR/summary.txt 与 S*.log；退出码 0=无 FAIL，1=有 FAIL
```

- qa-run-2 完整日志（本轮结论依据）：`/home/user/.doubao/agent_mode/workspace/.sessions/38455306599034882/agents/s_000BV5yU7Ak/scratch/qa-run-2/`
- qa-run-3 日志（最终复跑尝试，见 §3.2/§9）：`…/scratch/qa-run-3/`
- 脚本默认日志目录为 `/tmp/wxlike-qa-XXXXXX`，运行结束时会在 stdout 打印实际路径。

## 8. 边界与安全声明

- 仅修改 `scripts/qa/**`、`docs/**`、`artifacts/agent-reports/qa-report.md`（本报告）；未改 `ci/jobs/policy/paths.json` 与 `ci/jobs/tests/**`（无登记新检测路径的必要），未改任何 gate/required-checks。
- 未改 `apps/mobile-android/**`、`apps/desktop-web/**`、`ui/**`、`crates/**`、`server/**`；对并行代理在途的失败只记录现象与命令，未代修。
- 未连接生产服务器（`175.178.227.196`、8099/9443），未 curl/ssh/探测；待批准清单不含密码/密钥与破坏性一键脚本。
- 未执行任何 git 写操作；提交由上层统一完成。

---

## 9. 最终复跑补记（qa-run-3，2026-12-12 18:0x CST）

- 已启动 `QA_LOG_DIR=…/scratch/qa-run-3 bash scripts/qa/verify-all.sh`，S00/S01 正常 PASS；S10 `cargo build -p wxlike-ffi` 长时间停在 `Blocking waiting for file lock on build directory`。
- 诊断：同一工作树有**并行代理**的 cargo 进程（`cargo build -p wxlike-platform`、`cargo test -p wxlike-translation` 等，已运行约 20 分钟、CPU≈0%、状态 D）持有 target 锁；本代理的 cargo 进程阻塞在 `fuse_setlk`（FUSE/网络文件系统锁），属并行构建 + 文件系统锁争用的环境现象，**非脚本缺陷**。
- 处置：为不干扰其他代理、也不无限等待，本代理**仅停止了自己启动的 qa-run-3 后台任务**（未 kill 其他代理的 cargo）；停止后 `pgrep -af qa-run-3` 无残留，`bash -n` 与 `--help` 正常，脚本可执行位保留。
- **结论口径**：脚本端到端可复跑性以 **qa-run-2（16 PASS / 2 FAIL / 0 SKIP，退出码 1 源于 S30/S31 真实失败）** 为准；qa-run-3 因环境锁争用未跑完，**不宣称其通过**。上层在并行批次落定、cargo 锁空闲的稳定窗口复跑 `bash scripts/qa/verify-all.sh` 即可得到最新结论；若 S30/S31 仍 FAIL，按 §6 由对应业务代理修复后再复跑。
- 复跑前建议先 `git status --short` 确认工作树已稳定（本轮复跑期间工作树持续被并行代理修改，S50–S52 为时点测量）。
