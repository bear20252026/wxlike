# quality-gate.py `audit` CI 失败只读诊断与拆分方案

- 仓库：`/home/user/Doubao/chats/38455306599034882/wt/prefill`
- 分支：`build/prefill-server`，HEAD `263c0d5`（`style: apply rustfmt to checkpoint changes`）
- 诊断时间：2026-12-13（Asia/Shanghai）
- 约束：**不改代码、不 commit、不调阈值、不加 allowlist**；只做静态扫描、落盘日志与本报告。
- 原始日志：`/home/user/qa-logs/quality-gate-baseline.log`（已复制到本目录 `quality-gate-baseline.log`）；8f2fe96 对照日志 `quality-gate-checkpoint-8f2fe96.log`；函数级归因 `compare-fns.txt`。

---

## 0. 结论摘要（先看这里）

1. **CI 失败已在本机原样复现，退出码 `1`**。CI 步骤 `ci/jobs/audit/job.yml:29-30` 跑的是
   `python scripts/quality-gate.py --diff --slack 5`。该步骤**没有设置 `CI_BASE_SHA`**，
   脚本 `resolve_diff_base()`（`scripts/quality-gate.py:450-483`）按 `CI_BASE_SHA → origin/main → main`
   取基线；本机解析到 `origin/main = b821c9e`（CI 里 `git fetch origin main:main` 后等价），
   因此 `--diff` 扫描的是 **`origin/main...HEAD` 共 582 个文件、19 个提交、+58778/-6902** 的整分支 diff。
2. **任务描述里的 `8f2fe96` 是 HEAD~1 检查点提交，不是 CI 基线**。`8f2fe96...HEAD` 只有 1 个提交、
   11 个文件、+204/-85，跑同一命令 **EXIT=0、全部指标 0 增量**（见 §1.3）。也就是说：
   最后一个 rustfmt 提交本身不红；**红灯来自整分支相对 `origin/main` 的累计新增/膨胀**。
   本报告以 CI 真实口径（`origin/main`）为主，同时保留 8f2fe96 对照，供确认评审范围。
3. **本门只扫 Rust，不扫 Kotlin**。探针 `docs/bench/quality_probe.py:36` 的 `ROOTS=["crates","server/src","ui/src-tauri/src"]`，
   `rust_files()` 只收 `*.rs`。任务提示里的 `ui/v2/pages/PagesA.kt`（2189 行）、`PagesD.kt`（1219 行）
   **不在 quality-gate.py 度量范围内**，不是本门热点（证据见 §7）。
4. **红灯构成（`--slack 5` 下）**：
   - 5 个标量指标超容错：函数>60 行、魔法数字、认知复杂度总量、顶层 impl 块总数、单文件 impl 峰值；
   - 5 个**名单类**红灯（名单集合差**不吃 slack**）：3 个新增长函数（>100 行）、2 个新增认知热点函数（>20 决策点）；
   - 21 项文件体量红灯：16 项生产文件净增长超 `50+5=55` 行、3 项新越过 800 硬线、2 项测试文件净增长超 55 行。
5. **一个必须当面讲清的口径事实**：`认知复杂度总量`、`顶层 impl 块总数` 是**跨文件求和**指标。
   把代码在**同一 diff 文件集内**从一个文件挪到新文件，决策点/impl 块总数**不变**，因此**纯拆文件不会让这两个总量下降**。
   它们要过关，只能靠：(a) 真正减少决策点/合并 impl 块（降复杂度），或 (b) 修正 diff 基线/新增文件口径（见 §8）。
   拆文件能直接解决的是：**文件行数、函数长度、单文件 impl 峰值、impl>8 文件数、认知峰值/>20 函数名单、文件增长**。
6. **未发现“生成代码被误算”**：67 个被扫生产 Rust 文件均无 `@generated/DO NOT EDIT/auto-generated` 标记；
   `crates/ffi` 的 `#[uniffi::export]/#[derive(uniffi::*)]` 是**手写导出属性**，不是生成的 Rust 源码。
   因此“排除生成物”修法在本仓库当前热点上**无证据适用**（§6.3）。

---

## 1. 复现方法与原始输出

### 1.1 权威复现（与 CI 一致，落盘）

```bash
cd /home/user/Doubao/chats/38455306599034882/wt/prefill
python3 scripts/quality-gate.py --diff --slack 5 2>&1 | tee /home/user/qa-logs/quality-gate-baseline.log
# 退出码：1（tee 后用 ${PIPESTATUS[0]} 取 python 退出码；日志末尾已追加 EXIT_CODE=1）
```

- 脚本**没有 `--base` 参数**；基线只能通过环境变量 `CI_BASE_SHA` 或本地 `origin/main`/`main` 选择
  （`quality-gate.py:450-483`、`quality_probe.py:78-106`）。任务提示中的 `--base origin/main` 写法不存在，
  正确等价写法是 `CI_BASE_SHA=origin/main`（或直接依赖默认解析）。
- `--diff` 模式会：取 `git diff --name-only <base>...HEAD`（582 个文件）→ 把同一份文件列表分别喂给
  HEAD 工作树与 `origin/main` 临时 worktree 的探针，做**同文件集比较**（`quality-gate.py:624-637`、`513-552`）。
- `--slack 5` 只放宽**标量 delta** 与**单文件净增长容差**（`FILE_GROWTH_LINES=50` → 55）；
  **名单集合差、800/1200 绝对硬线不被 slack 豁免**（`quality-gate.py:664-689`、`302-351`）。

### 1.2 原始失败输出（逐字，退出码 1）

```text
增量模式：只检查 582 个 diff 文件（与 base 同文件集比较）
  .gitignore
  Cargo.lock
  README.md
  VERSION
  apps/desktop-web/package-lock.json
  apps/desktop-web/package.json
  apps/desktop-web/public/builtin-emoji/emoji_builtin_001.webp
  ... 等共 582 个

指标                              基线      当前      容错      变化
函数 >60 行                        12      20      +5      +8 ✗
函数 >100 行                        3       5      +5      +2
嵌套 >3 层                          5       7      +5      +2
跨文件重复窗口                          0       0      +5      +0
魔法数字总数                          29      55      +5     +26 ✗
认知复杂度总量                       2182    2801      +5    +619 ✗
单函数认知峰值                         28      32      +5      +4
认知复杂度>20 函数                      5       7      +5      +2
顶层 impl 块总数                     64     106      +5     +42 ✗
单文件 impl 块峰值                     6      14      +5      +8 ✗
impl>8 的文件数                      0       2      +5      +2
生产文件 >800 行                      3       6      +5      +3
生产文件 >1200 行                     1       1      +5      +0
测试文件 >800 行                      0       0      +5      +0
测试文件 >1200 行                     0       0      +5      +0
  ✓ 已消除：server/src/identity_mount.rs::qr_create
生产文件体量：>800 行 6 个、>1200 行 1 个（单文件净增长容差 +55 行；800/1200 为硬线）
测试文件体量：>800 行 0 个、>1200 行 0 个（物理行数；单文件净增长容差 +55 行；800/1200 为硬线）

质量闸门未通过：
  ✗ 函数 >60 行：12 → 20（+8，容错 +5）
  ✗ 魔法数字总数：29 → 55（+26，容错 +5）
  ✗ 认知复杂度总量：2182 → 2801（+619，容错 +5）
  ✗ 顶层 impl 块总数：64 → 106（+42，容错 +5）
  ✗ 单文件 impl 块峰值：6 → 14（+8，容错 +5）
  ✗ 新增长函数（>100 行）：crates/client/src/execute/handlers.rs::build_send_body
  ✗ 新增长函数（>100 行）：server/src/history/conv_search.rs::search
  ✗ 新增长函数（>100 行）：server/src/history/handlers.rs::send_message
  ✗ 新增认知热点函数（>20 决策点）：crates/features/commerce/src/redpackets.rs::create_red_packet
  ✗ 新增认知热点函数（>20 决策点）：crates/features/media/src/uploads.rs::upload_start
  ✗ 生产文件变大：crates/client/src/execute/handlers.rs（605 → 768，+163，容差 +55）
  ✗ 生产文件变大：crates/ffi/src/client/mod.rs（1317 → 1959，+642，容差 +55）
  ✗ 生产文件变大：crates/ffi/src/types.rs（320 → 542，+222，容差 +55）
  ✗ 生产文件变大：crates/platform/src/domain/devices.rs（54 → 177，+123，容差 +55）
  ✗ 生产文件变大：crates/platform/src/domain/friends.rs（232 → 345，+113，容差 +55）
  ✗ 生产文件变大：crates/platform/src/domain/groups.rs（432 → 624，+192，容差 +55）
  ✗ 生产文件变大：crates/platform/src/domain/groups_admin.rs（324 → 463，+139，容差 +55）
  ✗ 生产文件变大：crates/platform/src/domain/repo/groups_admin.rs（258 → 320，+62，容差 +55）
  ✗ 生产文件变大：crates/platform/src/domain/repo/users.rs（580 → 677，+97，容差 +55）
  ✗ 生产文件变大：crates/platform/src/domain/users.rs（308 → 409，+101，容差 +55）
  ✗ 生产文件变大：crates/platform/src/groups_admin.rs（274 → 387，+113，容差 +55）
  ✗ 生产文件变大：crates/platform/src/storage/migrate.rs（484 → 560，+76，容差 +55）
  ✗ 生产文件变大：crates/platform/src/validate.rs（141 → 202，+61，容差 +55）
  ✗ 生产文件超过 800 行阈值：crates/translation/src/direct.rs（新增 → 854）
  ✗ 生产文件超过 800 行阈值：crates/translation/src/hunyuan.rs（新增 → 896）
  ✗ 生产文件变大：server/src/ai_mount.rs（432 → 505，+73，容差 +55）
  ✗ 生产文件超过 800 行阈值：server/src/discovery_mount.rs（671 → 864）
  ✗ 生产文件变大：server/src/history/handlers.rs（538 → 600，+62，容差 +55）
  ✗ 生产文件变大：server/src/history/model.rs（185 → 256，+71，容差 +55）
  ✗ 测试文件变大：crates/platform/tests/groups/roles_permissions.rs（201 → 279，+78，容差 +55）
  ✗ 测试文件变大：crates/platform/tests/groups_admin.rs（445 → 740，+295，容差 +55）

容错率 +5 已用尽。
要么把改动改小，要么按 docs/code-quality-audit.md 的修法拆开。
确实无法避免时，在 docs/bench/quality-allowlist.json 登记豁免并写明理由。
EXIT_CODE=1
```

> 说明：终端表中 `impl>8 的文件数 0→2（+2）` 行尾**没有 ✗**，失败清单也未收录——它在 +5 容错内（`+2 ≤ +5`）。
> 真正红的是同组的 `单文件 impl 峰值 6→14（+8）`。

### 1.3 对照：以 8f2fe96 为基线（任务描述口径，11 文件）

```bash
CI_BASE_SHA=8f2fe96 python3 scripts/quality-gate.py --diff --slack 5
# 退出码 0；11 个文件，所有标量 delta=0，无名单/体量红灯
```

日志：`quality-gate-checkpoint-8f2fe96.log`。这证明 **HEAD 相对 8f2fe96 的最后一个 rustfmt 提交是干净的**；
CI 红是 `origin/main...HEAD` 整分支（19 提交、582 文件）累计造成。**评审/修复范围需先与负责人确认是哪一个基线**：
- 若 CI 目标是合入 `main`，权威基线就是 `origin/main`（本报告主口径）；
- 若本轮只评审检查点之后的增量，则应在 audit 步骤显式设置 `CI_BASE_SHA`（coverage/unwrap 两个 job 已用该 env，
  见 `ci/jobs/audit/job.yml:92`、`124`），但这属于 **CI 配置/基线修正**，不是调阈值或加白名单；本任务不改 CI，仅建议。

---

## 2. 超限项总表（指标 / 基线 / 当前 / 允许值 / 超限幅度）

允许值口径：标量 = `基线 + 5`；文件净增长 = `基线 + 50 + 5 = 55` 行；800/1200 硬线与名单集合差**无容错**。

### 2.1 标量指标（diff 子集，base=origin/main 同文件集）

| 指标（key） | 基线 | 当前 | 允许(base+5) | 变化 | 超限幅度 | 判定 |
|---|---:|---:|---:|---:|---:|---|
| 函数 >60 行 `count_len_gt60` | 12 | 20 | 17 | +8 | **超 3** | ✗ |
| 魔法数字总数 `magic_total` | 29 | 55 | 34 | +26 | **超 21** | ✗ |
| 认知复杂度总量 `cognitive_total` | 2182 | 2801 | 2187 | +619 | **超 614** | ✗ |
| 顶层 impl 块总数 `impl_blocks_total` | 64 | 106 | 69 | +42 | **超 37** | ✗ |
| 单文件 impl 峰值 `impl_blocks_max` | 6 | 14 | 11 | +8 | **超 3** | ✗ |
| 函数 >100 行 `count_len_gt100` | 3 | 5 | 8 | +2 | — | ✓ 容错内 |
| 嵌套 >3 层 `count_nest_gt3` | 5 | 7 | 10 | +2 | — | ✓ |
| 跨文件重复窗口 `dup_windows`（净值） | 0 | 0 | 5 | 0 | — | ✓（原始 13，被 33 条全局豁免扣成 0，见 §4.5） |
| 单函数认知峰值 `cognitive_max` | 28 | 32 | 33 | +4 | — | ✓ |
| 认知 >20 函数 `count_cognitive_gt20` | 5 | 7 | 10 | +2 | — | ✓ |
| impl>8 文件数 `cohesion_impl_gt8` | 0 | 2 | 5 | +2 | — | ✓（但峰值红，见 §3.3） |
| 生产文件 >800 `prod_files_over_800` | 3 | 6 | 8 | +3 | — | ✓ 计数容错内；绝对硬线另判（§3.4） |
| 生产文件 >1200 `prod_files_over_1200` | 1 | 1 | 6 | 0 | — | ✓ |
| 测试文件 >800 / >1200 | 0 / 0 | 0 / 0 | — | 0 | — | ✓ |

> 探针 HEAD 侧原始值（`/home/user/qa-logs/probe-head.json`）：67 个生产 Rust 文件、26217 生产行、1085 个函数；
> BASE 侧（origin/main worktree）：54 文件、19570 行、817 函数。两边标量与门禁表完全对齐。

### 2.2 名单类红灯（集合差，**不吃 slack**）

| 名单 | 新增键（文件::函数） | 位置（HEAD 行区间） | 函数长度 | 认知 | 嵌套 | 备注 |
|---|---|---|---:|---:|---:|---|
| 新增长函数 >100 | `crates/client/src/execute/handlers.rs::build_send_body` | `handlers.rs:554-675` | 122 | 17 | 3 | 全新函数（base 无同名） |
| 新增长函数 >100 | `server/src/history/conv_search.rs::search` | `conv_search.rs:68-171` | 104 | 13 | 4 | 新文件 `conv_search.rs`（A） |
| 新增长函数 >100 | `server/src/history/handlers.rs::send_message` | `handlers.rs:185-345` | 161 | 32 | 3 | base 同名 99 行/cog21，本轮膨胀 |
| 新增认知热点 >20 | `crates/features/commerce/src/redpackets.rs::create_red_packet` | `redpackets.rs:98-167` | 70 | 24 | 1 | base 56 行/cog18，本轮新增分支 |
| 新增认知热点 >20 | `crates/features/media/src/uploads.rs::upload_start` | `uploads.rs:173-214` | 42 | 21 | 1 | base 41 行/cog20，越过 20 线 |

> 名单比对逻辑：`now_set - base_set - allowlist_set`（`quality-gate.py:675-689`）。
> 当前探针共 5 个 >100 行函数（`count_len_gt100=5`）：上述 3 个为新增名单红灯；另外 2 个**未进新增名单**——
> `crates/features/identity/src/qr_login.rs::bind_with_secret_with`（394-509，116 行/cog28，base 同名同值，非集合差新增）、
> `crates/features/identity/src/qr_login.rs::consume_exchange_with_device`（897-999，103 行/cog25，base 已存在且在 `long_fn_keys` 豁免名单）。
> 其余 60-100 行的长函数（`identity_mount.rs`、`direct.rs`、`ffi/client/mod.rs`、`hunyuan.rs` 中的方法，见 §3.2）不触发 >100 名单，
> 但计入 `count_len_gt60` 标量；存量项建议在全量模式处理（§5 P2）。

### 2.3 文件体量红灯（21 项；生产行数为探针口径，截到 `#[cfg(test)]` 前）

**A. 生产文件净增长超 55 行（16 项）**

| 文件 | base→HEAD | 增量 | 容差 | 状态 | 主要增量来源（函数/块） |
|---|---:|---:|---:|---|---|
| `crates/ffi/src/client/mod.rs` | 1317→1959 | **+642** | 55 | M | WxlikeClient impl 111-1790 约 55 个方法；identity/qr、media、messages、friends 等 |
| `crates/ffi/src/types.rs` | 320→542 | +222 | 55 | M | 新增 FFI Record/Enum（uniffi 类型） |
| `crates/platform/src/domain/groups.rs` | 432→624 | +192 | 55 | M | `impl Platform` 76-495、513-612；add_members 等 |
| `crates/platform/src/domain/groups_admin.rs` | 324→463 | +139 | 55 | M | 5 个 `impl Platform` 块（47/88/163/325/395） |
| `crates/platform/src/domain/devices.rs` | 54→177 | +123 | 55 | M | `impl Platform` 46-173 |
| `crates/platform/src/domain/friends.rs` | 232→345 | +113 | 55 | M | `impl Platform` 108-347 |
| `crates/platform/src/groups_admin.rs` | 274→387 | +113 | 55 | M | HTTP handler 60-307（announcement/mute/invite/approval/mention） |
| `crates/platform/src/domain/repo/users.rs` | 580→677 | +97 | 55 | M | Sqlite/Postgres/Backend 三后端 impl（49/283/558） |
| `crates/platform/src/domain/users.rs` | 308→409 | +101 | 55 | M | `impl Platform` 112-338 |
| `crates/client/src/execute/handlers.rs` | 605→768 | +163 | 55 | M | `build_send_body` 554-675（122 行） |
| `server/src/ai_mount.rs` | 432→505 | +73 | 55 | M | 翻译接入（HunyuanProvider） |
| `crates/platform/src/storage/migrate.rs` | 484→560 | +76 | 55 | M | 迁移 SQL/字面量（与 schema.rs 重复窗口） |
| `server/src/history/model.rs` | 185→256 | +71 | 55 | M | `message_json_with_seq` 61-113（nest4） |
| `server/src/history/handlers.rs` | 538→600 | +62 | 55 | M | `send_message` 185-345（161 行） |
| `crates/platform/src/domain/repo/groups_admin.rs` | 258→320 | +62 | 55 | M | 公告/静音/邀请/审批/提及自由函数 |
| `crates/platform/src/validate.rs` | 141→202 | +61 | 55 | M | 新增校验器（phone/handle/remark 等） |

**B. 新越过 800 硬线（3 项，slack 不豁免）**

| 文件 | base→HEAD | 说明 |
|---|---:|---|
| `crates/translation/src/hunyuan.rs` | 新增→**896** | A 新文件；13 个顶层 impl 块、cog +71 |
| `crates/translation/src/direct.rs` | 新增→**854** | A 新文件；14 个顶层 impl 块、cog +44 |
| `server/src/discovery_mount.rs` | 671→**864** | M；qr/geo/shake/scan 多组 handler |

> `crates/ffi/src/client/mod.rs` 1959 行已 >1200，但 base 1317 也 >1200，**不触发“新越过 1200”**，只判净增长 +642；
> 全量模式下它仍是头号巨石（见 §5 P2）。

**C. 测试文件净增长超 55 行（2 项，物理行数）**

| 测试文件 | base→HEAD | 增量 |
|---|---:|---:|
| `crates/platform/tests/groups_admin.rs` | 445→740 | **+295** |
| `crates/platform/tests/groups/roles_permissions.rs` | 201→279 | +78 |

---

## 3. 逐项定位：指标 → 文件:行/函数/区间

### 3.1 认知复杂度总量 +619（2182→2801）归因

探针按函数体扁平决策点（`if/for/while/match/&&/||/?`）求和。HEAD/BASE 函数级 dump 对比
（`/home/user/qa-logs/fns-head.json`、`fns-base.json`、`compare-fns.txt`）：

- **13 个新增（A）生产文件合计 cog +254、impl +38、生产行 +3489**；
- **54 个修改（M）文件合计 cog +365、impl +4、生产行 +3158**。

认知增量 Top 文件（`dcog = HEAD cog − BASE cog`）：

| dcog | HEAD cog | BASE cog | 状态 | 文件 |
|---:|---:|---:|---|---|
| 71 | 71 | 0 | A | `crates/translation/src/hunyuan.rs` |
| 66 | 229 | 163 | M | `crates/ffi/src/client/mod.rs` |
| 49 | 108 | 59 | M | `crates/platform/src/domain/groups.rs` |
| 44 | 44 | 0 | A | `crates/translation/src/direct.rs` |
| 35 | 35 | 0 | A | `crates/platform/src/domain/call_signaling.rs` |
| 32 | 109 | 77 | M | `crates/platform/src/domain/groups_admin.rs` |
| 28 | 28 | 0 | A | `crates/ffi/src/client/commerce.rs` |
| 22 | 22 | 0 | A | `crates/platform/src/domain/repo/call_signaling.rs` |
| 21 | 25 | 4 | M | `crates/platform/src/domain/devices.rs` |
| 19 | 59 | 40 | M | `server/src/discovery_mount.rs` |
| 17 | 35 | 18 | M | `crates/client/src/execute/handlers.rs` |
| 17 | 57 | 40 | M | `crates/platform/src/domain/users.rs` |
| 14 | 147 | 133 | M | `crates/features/commerce/src/redpackets.rs` |
| 14 | 59 | 45 | M | `crates/platform/src/domain/friends.rs` |
| 14 | 59 | 45 | M | `crates/platform/src/domain/repo/groups_admin.rs` |
| 14 | 89 | 75 | M | `crates/platform/src/domain/repo/users.rs` |
| 14 | 14 | 0 | A | `server/src/history/conv_search.rs` |
| 11 | 85 | 74 | M | `server/src/history/handlers.rs` |
| 9 | 9 | 0 | A | `crates/ffi/src/client/translation.rs` |
| 9 | 30 | 21 | M | `crates/platform/src/groups_admin.rs` |
| 9 | 39 | 30 | M | `crates/platform/src/validate.rs` |
| 9 | 18 | 9 | M | `server/src/history/model.rs` |
| 9 | 9 | 0 | A | `ui/src-tauri/src/translate_local.rs` |
| 8 | 157 | 149 | M | `crates/features/media/src/uploads.rs` |

> 说明：`cognitive_total` 是**求和**，拆函数/拆文件不改变决策点总数；它的下降只能来自真正的分支简化、
> 去重（如客户端 `build_send_body` 与服务端 `send_message` 重复的 voice 校验）、表驱动/早返回，或基线口径修正（§8）。

### 3.2 函数 >60 行 +8（12→20）与 >100 名单

HEAD 侧 20 个 >60 行函数（探针 `long_fns`/`fns`，按长度降序）：

| 文件:行 | 函数 | 长度 | 认知 | 嵌套 | 新增名单 |
|---|---|---:|---:|---:|---|
| `server/src/history/handlers.rs:185` | `send_message` | 161 | 32 | 3 | ✗ >100 新 |
| `crates/client/src/execute/handlers.rs:554` | `build_send_body` | 122 | 17 | 3 | ✗ >100 新 |
| `crates/features/identity/src/qr_login.rs:394` | `bind_with_secret_with` | 116 | 28 | 3 | 存量（base 同值） |
| `server/src/history/conv_search.rs:68` | `search` | 104 | 13 | 4 | ✗ >100 新 |
| `crates/features/identity/src/qr_login.rs:897` | `consume_exchange_with_device` | 103 | 25 | 3 | 存量+豁免 |
| `server/src/identity_mount.rs:896` | `qr_exchange` | 96 | 7 | 3 | 存量 |
| `server/src/identity_mount.rs:555` | `qr_create` | 91 | 5 | 3 | 本轮已消除（见日志 ✓） |
| `ui/src-tauri/src/lib.rs:85` | `run` | 88 | 11 | 6 | 未进 >100 名单（len<100） |
| `crates/translation/src/direct.rs:751` | `translate` | 85 | 13 | 3 | 新文件 |
| `server/src/identity_mount.rs:262` | `login_challenge` | 81 | 4 | 4 | 存量 |
| `server/src/identity_mount.rs:1057` | `privacy_evaluate` | 78 | 6 | 4 | 存量 |
| `crates/ffi/src/client/mod.rs:1711` | `qr_login_exchange` | 77 | 12 | 1 | 存量 |
| `crates/translation/src/direct.rs:498` | `translate` | 75 | 5 | 2 | 新文件 |
| `crates/platform/src/groups.rs:114` | `add_members` | 73 | 10 | 2 | M |
| `crates/features/commerce/src/redpackets.rs:98` | `create_red_packet` | 70 | 24 | 1 | ✗ 认知新 |
| `server/src/identity_mount.rs:346` | `login_verify` | 69 | 5 | 3 | 存量 |
| `server/src/history/conversations_list.rs:71` | `list` | 67 | 4 | 2 | 新文件 |
| `crates/ffi/src/client/mod.rs:815` | `media_upload_begin_voice` | 61 | 12 | 1 | 存量 |
| `crates/translation/src/hunyuan.rs:302` | `process_line` | 61 | 14 | 3 | 新文件 |
| `server/src/discovery_mount.rs:372` | `qr_encode` | 61 | 6 | 3 | M |

> `count_len_gt60` 标量超容错 3 个；名单类只对 **>100 行的集合差**报错（3 个）。
> 把上述 >100 函数拆到 ≤60，可同时把 `count_len_gt60` 拉回容错内并清空新增名单。

### 3.3 impl 块峰值 +8（6→14）与 impl 总数 +42（64→106）

- 峰值 14 来自 **`crates/translation/src/direct.rs`（14 个顶层 impl）**，13 来自 **`crates/translation/src/hunyuan.rs`（13）**；
  二者都是新增（A）文件，也是 `impl>8 文件数 0→2` 的来源（该计数 +2 在 slack 内，但峰值 +8 红）。
- impl 总数 +42 中，**新增文件（A）贡献 +38**：direct +14、hunyuan +13、`ffi/src/client/translation.rs` +3、
  `ui/src-tauri/src/translate_local.rs` +3、`ffi/src/client/commerce.rs` +2、`platform/src/domain/call_signaling.rs` +2、
  `platform/src/domain/conversations.rs` +1；**修改文件（M）仅 +4**：`server/src/ai_mount.rs` +2、
  `crates/features/identity/src/qr_login.rs` +1、`crates/platform/src/domain/groups_admin.rs` +1。
- 其余 impl 较多的文件（HEAD）：`crates/platform/src/domain/repo/users.rs` 6、`qr_login.rs` 5、
  `platform/src/domain/groups_admin.rs` 5、`server/src/ai_mount.rs` 5、`commerce/src/config.rs` 4、
  `identity/src/preferences.rs` 4、`ffi/src/error.rs` 4。
- **注意**：`impl_blocks_total` 是求和，拆文件不减少总数；能降总数的是“合并同一类型的多个 `impl` 块”
  （探针按列 0 `impl` 行计数，`quality_probe.py:259-260,279`）。direct/hunyuan 的 14/13 个块分属不同类型/trait，
  无法跨类型合并，因此该总量红灯主要靠 §8 的口径/基线修正或真实合并，而非单纯拆文件。

### 3.4 文件体量硬线与增长（21 项，见 §2.3）

- 硬线 800：`hunyuan.rs` 896（新）、`direct.rs` 854（新）、`discovery_mount.rs` 864（671→864 跨越）。
- 增长最猛：`ffi/src/client/mod.rs` +642（1317→1959）、`ffi/src/types.rs` +222、`platform/domain/groups.rs` +192、
  `platform/domain/groups_admin.rs` +139、`platform/domain/devices.rs` +123、`platform/domain/friends.rs` +113、
  `platform/groups_admin.rs` +113、`platform/domain/users.rs` +101、`repo/users.rs` +97。
- 测试巨石：`platform/tests/groups_admin.rs` 445→740（+295）、`roles_permissions.rs` 201→279（+78）。

### 3.5 魔法数字 +26（29→55）位点

按文件（探针口径，const/static 行与常见值已排除；`/home/user/qa-logs/magic-per-file.txt`）：

| 数量 | 文件 | 代表位点（行:值） |
|---:|---|---|
| 13 | `crates/platform/src/db/schema.rs` | 43:2026、43:12、177:10000、221:19、346:12、469:13、724:6 |
| 8 | `crates/platform/src/storage/migrate.rs` | 87:11、92:12、97:13、102:14、127:19 |
| 7 | `crates/ffi/src/client/mod.rs` | 833:40、892:40、1067:40、1547:2000、1798:128、1806:128、1813:64 |
| 7 | `crates/translation/src/hunyuan.rs` | 787:599、788:299、888:11/12/13/14/15 |
| 3 | `crates/platform/src/domain/devices.rs` | 51:512、144:64、155:32 |
| 3 | `crates/translation/src/direct.rs` | 469:30、587:504、589:503 |
| 2 | `crates/client/src/execute/handlers.rs` | 629:40、708:128 |
| 2 | `crates/client/src/lib.rs` | 369:256、471:256 |
| 2 | `server/src/history/handlers.rs` | 37:50、558:20 |
| 1 | `crates/features/commerce/src/redpackets.rs` | 126:64 |
| 1 | `crates/ffi/src/error.rs` | 186:407 |
| 1 | `crates/platform/src/domain/groups_admin.rs` | 389:128 |
| 1 | `crates/platform/src/domain/repo/friends.rs` | 193:11 |
| 1 | `crates/platform/src/groups_admin.rs` | 381:50 |
| 1 | `crates/platform/src/lib.rs` | 339:32 |
| 1 | `crates/platform/src/validate.rs` | 174:32 |
| 1 | `server/src/history/conversations_list.rs` | 83:20 |

> 抽成具名 `const` 后，const 行被探针排除（`quality_probe.py:348-350`），可直接降低 `magic_total`。
> schema/migrate 的 21 个 SQL DDL/迁移字面量是最集中、最适合抽常量的一批。

### 3.6 跨文件重复窗口（净值 0，但原始 13 个窗口需人工确认）

门禁表 `dup_windows 0→0` 是**净值**：探针原始 13 个窗口，被 `docs/bench/quality-allowlist.json` 中 **33 条全局 `dup_windows` 豁免**
（admin/ledger 的 trait 签名镜像）扣减到 0（`net_metric_value` 按豁免条数全局扣减，`quality-gate.py:251-270`）。
原始 13 个窗口（`probe-head.json.dup_sample`）多为本轮新增/膨胀代码：

- `crates/platform/src/db/schema.rs:161/301-305` ↔ `crates/platform/src/storage/migrate.rs:494/512-516`（SQL DDL/迁移重复，6 个窗口）；
- `crates/platform/src/domain/call_signaling.rs:123-125` ↔ `crates/platform/src/domain/repo/call_signaling.rs:11-13`（3 个）；
- `crates/platform/src/groups.rs:377` ↔ `crates/platform/src/domain/groups.rs:190`；
- `crates/ffi/src/types.rs:396` ↔ `crates/platform/src/domain/friends.rs:35`；
- `crates/ffi/src/client/translation.rs:83` ↔ `ui/src-tauri/src/translate_local.rs:60`。

> 该指标当前**不红**（净值 0），但“全局豁免条数扣减”不区分是否在本 diff 子集，可能掩盖新增重复；
> 建议在拆分时顺手去重（尤其 schema↔migrate 的 DDL），但**不需要为此加 allowlist**。

---

## 4. 逐项拆分方案（新文件名 / 预计行数 / 调用点影响 / 红线核查）

> 行数为**生产行预估**（探针口径，含模块/use 样板，拆分后以复跑探针为准）。
> Rust 拆分统一采用仓库已有的“**同类型多文件 `impl`**”模式（先例：`crates/ffi/src/client/commerce.rs`、`internal.rs`、`pump.rs`
> 都在 `impl WxlikeClient`；`crates/features/media/src/access.rs`、`backup/*.rs` 都在 `impl MediaService`），
> 因此**方法调用点基本不变**，主要改动是 `mod` 声明、`use` 导入与 `pub use` 再导出。

### 4.1 P0-A：`crates/translation/src/hunyuan.rs`（新增 896 行 / 13 impl / cog+71 / 魔法 7）

现状顶层结构（`wc -l` 物理 1427，探针生产 896，`mod tests` 从 898 起）：常量与 `normalize_language`(73)、
`TransportError`(104-147)、`HttpResponse/HttpTransport/UreqTransport/post_blocking`(149-237)、
`SseOutcome/SseDecoder/process_line/parse_json_body`(239-398)、`HunyuanFailure/HunyuanError`(400-543)、
`AuthCache`(545)、`HunyuanProvider`(559-864)。

拆为目录模块 `crates/translation/src/hunyuan/`（把 `hunyuan.rs` 改为 `hunyuan/mod.rs`）：

| 新文件 | 承接区间/职责 | 预计生产行 |
|---|---|---:|
| `hunyuan/mod.rs` | 模块声明 + `pub use` 再导出 + `HunyuanProvider` 结构体与构造器（559-632） | ~130 |
| `hunyuan/lang.rs` | 常量（30-71）+ `normalize_language`（73-102） | ~85 |
| `hunyuan/transport.rs` | `HttpResponse/HttpTransport/UreqTransport/post_blocking`（149-237） | ~100 |
| `hunyuan/sse.rs` | `SseOutcome/SseDecoder/process_line/parse_json_body`（239-398） | ~170 |
| `hunyuan/error.rs` | `HunyuanFailure/HunyuanError` + Display/Error/From（400-543） | ~150 |
| `hunyuan/auth.rs` | `AuthCache` + `ensure_auth/login/cached_auth`（545-557、644-720） | ~95 |
| `hunyuan/provider.rs` | `translate_blocking/parse_response/translate`（746-864） | ~150 |

- 每个文件 ≤~170 行、impl 块 ≤3，直接消除 896 硬线与 13 峰值。
- **调用点影响**：`crates/translation/src/lib.rs:9` 现为 `pub mod hunyuan;`，目录化后保持不变；
  `lib.rs:19-22` 的 `pub use hunyuan::{...}` 需在 `hunyuan/mod.rs` 内 `pub use` 原公开项
  （`HunyuanProvider`、`normalize_language`、`SUPPORTED_LANGS` 等）。外部调用方
  `crates/ffi/src/client/translation.rs:30`、`server/src/ai_mount.rs:36`、`crates/translation/tests/hunyuan.rs`
  只依赖 `wxlike_translation::hunyuan::*` 与 `wxlike_translation::*` 再导出，**无需改调用点**。
- 测试模块（898 行起，物理测试代码）可保留在 `hunyuan/tests.rs` 或随 `provider.rs` 迁移，不影响生产指标。

### 4.2 P0-B：`crates/translation/src/direct.rs`（新增 854 行 / 14 impl / cog+44 / 魔法 3）

现状：`TranslationMode`(49-113)、`ConsentStore/MemoryConsentStore/LocalConsent`(124-218)、
`LocalRateLimiter`(220-280)、`DirectErrorCode/DirectTranslationError`(282-435)、
`DirectTranslation/DirectTranslateRequest/DirectClientConfig`(437-483)、
`ServerProxyClient/map_proxy_error`(485-602)、`DirectTranslationClient`(604-837，含两个 `translate` 498/751)。

拆为 `crates/translation/src/direct/`：

| 新文件 | 职责 | 预计生产行 |
|---|---|---:|
| `direct/mod.rs` | 声明 + `pub use` + `DirectTranslationClient` 编排（604-837） | ~240 |
| `direct/mode.rs` | `TranslationMode` + Default（49-113） | ~70 |
| `direct/consent.rs` | `ConsentStore/MemoryConsentStore/LocalConsent`（124-218） | ~100 |
| `direct/rate_limit.rs` | `LocalRateLimiter`（220-280） | ~65 |
| `direct/error.rs` | `DirectErrorCode/DirectTranslationError` + Display/Error/From（282-435） | ~150 |
| `direct/config.rs` | `DirectTranslation/DirectTranslateRequest/DirectClientConfig`（437-483） | ~55 |
| `direct/proxy.rs` | `ServerProxyClient` + `map_proxy_error`（485-602） | ~120 |

- 每文件 ≤~240 行、impl ≤3，消除 854 硬线与 14 峰值。
- **调用点影响**：`crates/translation/src/lib.rs:7` `pub mod direct;` 不变；`lib.rs:13-17` 的 `pub use direct::{...}`
  改为从 `direct/mod.rs` 再导出。外部 `crates/ffi/src/client/translation.rs`、`crates/translation/examples/direct_translate.rs`、
  `crates/translation/tests/translation.rs` 走 crate 根再导出，无需改。

### 4.3 P0-C：`crates/ffi/src/client/mod.rs`（1317→1959，+642；WxlikeClient impl 111-1790 约 55 方法）

仓库已有 `client/{commerce,internal,mappers,pump,translation}.rs` 多文件 `impl WxlikeClient` 先例。
把 `mod.rs` 中 111-1790 的巨型 impl 按域迁出（**方法体原样移动，不改逻辑**），`mod.rs` 只留
`WxlikeClient` 结构体、`new`、生命周期与 `mod`/`use` 声明：

| 新文件（`crates/ffi/src/client/`） | 承接方法（现 mod.rs 行号） | 预计生产行 |
|---|---|---:|
| `lifecycle.rs` | `new/register/login/session/logout/connect/disconnect/live_info`（118-427） | ~330 |
| `friends.rs` | `direct_conv_id/friends/friend_requests_*/profile/me/update_profile/set_avatar`（211-393） | ~190 |
| `conversations.rs` | `conversations/history/unread/mark_read`（455-540） | ~95 |
| `outbox.rs` | `register_push_token/send_text/flush_outbox/outbox_status/retry_outbox/drop_outbox`（540-665） | ~135 |
| `media_upload.rs` | `media_upload_begin/part/complete/begin_voice/complete_voice/status/progress`（665-980、1133-1150） | ~300 |
| `media_send.rs` | `send_image/send_voice/media_blob_get`（980-1132） | ~160 |
| `messages.rs` | `send_text_reply/forward_message/recall_message/favorite_message/search_messages`（1151-1367） | ~220 |
| `identity_login.rs` | `identity_login_challenge/verify/resend`（1367-1512） | ~150 |
| `qr_login.rs` | `qr_login_create/bind/scan/approve/reject/decide/poll/exchange`（1513-1790） | ~280 |
| `identity_helpers.rs` | 自由函数 `valid_qr_id/valid_pkce_verifier/.../identity_data/map_sms_challenge/friend_from_json/...`（1791-1959） | ~170 |

- 拆分后 `mod.rs` 约 350-450 行（结构体 + `new` + `mod` 声明），各新文件 ≤~300；
  原文件净增长从 +642 降到 `≤55`（迁出约 1500 行），并消除单文件 >1200 的全量模式隐患。
- 注：上表行号是各方法在 `mod.rs` 中的**所在行**；方法在 `impl WxlikeClient` 块内按域交错排列，
  拆分时按**方法名整体移动**（不是连续行段切割），在新文件写 `impl WxlikeClient { ... }` 即可。
- **调用点影响（低）**：
  - `crates/ffi/src/lib.rs:35` `mod client;`、`:45` `pub use client::{direct_conv_id, WxlikeClient};` 不变；
  - 内部 `commerce.rs:23`、`internal.rs:6`、`pump.rs:9`、`translation.rs` 均 `use super::WxlikeClient;`，
    新文件同样 `use super::WxlikeClient;` 即可，**方法调用点（含 `crates/ffi/tests/client.rs:275`）零改动**；
  - 只需在 `client/mod.rs` 增加 `mod lifecycle; mod friends; ...` 并按需 `pub(super) use`。
- 注意：拆成更多 `impl WxlikeClient` 块会让 `impl_blocks_total` 求和**略增**（每文件 1 块），
  该总量红灯不靠此拆分解决（§8）；但文件体量与可维护性直接改善。

### 4.4 P0-D：三个新增长函数（名单红灯，无 slack）

#### 4.4.1 `crates/client/src/execute/handlers.rs::build_send_body`（554-675，122 行/cog17）

`match kind` 分派 text/image/voice + quote 解析。拆为目录 `crates/client/src/execute/send_body/`：

| 新文件 | 职责 | 预计行 |
|---|---|---:|
| `send_body/mod.rs` | `build_send_body` 编排：取公共字段、分派、quote、组装（554-575、657-675） | ~45 |
| `send_body/text.rs` | text 分支校验与插入（577-586） | ~20 |
| `send_body/image.rs` | image 分支 media_id/text（587-601） | ~25 |
| `send_body/voice.rs` | voice 分支 duration/waveform 校验（602-647） | ~55 |
| `send_body/quote.rs` | `quote_of/reply_to` 解析（657-672） | ~20 |

- 父函数降到 ~45 行，各分支 ≤55；`build_send_body` 离开 >100 名单。
- **调用点**：`handlers.rs:10` 的 `HANDLERS` 表以 `pub(super) fn build_send_body` 注册；
  拆模块后在 `handlers.rs` 内 `use send_body::build_send_body;`（或 `pub(super) use`），表项不变。
  同文件 `str_param`(529)、`path_id`(689) 等辅助函数保持原位或一并迁入 `send_body/util.rs`。

#### 4.4.2 `server/src/history/handlers.rs::send_message`（185-345，161 行/cog32）

拆为目录 `server/src/history/send/`：

| 新文件 | 承接区间 | 预计行 |
|---|---|---:|
| `send/mod.rs` | `send_message` 编排：鉴权、kind 校验、quote、to、分派、幂等、hub 提交、响应（185-210、316-344） | ~70 |
| `send/image.rs` | image ingress（212-246） | ~40 |
| `send/voice.rs` | voice ingress + `validate_voice_send`（247-308） | ~70 |
| `send/text.rs` | text 分支（309-315） | ~15 |
| `send/idempotency.rs` | 幂等键/重放/冲突回读（319-342） | ~40 |

- 父函数 ≤~70 行，voice 子函数 ≤70；离开 >100 名单，认知峰值从 32 下降。
- **调用点**：`server/src/history/mod.rs:17` `mod handlers;`、`:20` `use handlers::{...}`、
  路由 `:75` `.route("/api/conv/{conv_id}/send", post(send_message))`。
  把 `send_message` 留在 `handlers.rs` 做 re-export（`pub(crate) use send::send_message;`）即可让 `history/mod.rs` 零改动；
  或把 `mod send;` 加到 `history/mod.rs` 并更新 `use`。

#### 4.4.3 `server/src/history/conv_search.rs::search`（68-171，104 行/nest4，新文件）

该文件仅 171 生产行，`search` 占 68-171。拆为 `server/src/history/conv_search/`：

| 新文件 | 职责 | 预计行 |
|---|---|---:|
| `conv_search/mod.rs` | `search` 编排 + `ConvSearchQuery`（39-45、68-171 主体） | ~70 |
| `conv_search/query.rs` | 分页/扫描/裁剪参数与 `clip_snippet`（28-66） | ~50 |
| `conv_search/scan.rs` | 翻页扫描与结果映射（search 内循环） | ~55 |

- 父函数 ≤~70；离开 >100 名单。**调用点**：`history/mod.rs:15` `mod conv_search;`、`:80` `conv_search::search`，
  目录化后路径不变。

### 4.5 P0-E：`server/src/discovery_mount.rs`（671→864，新越 800 硬线；物理 980）

顶层已有清晰分组：QR（`qr_encode`372、`encode_qr`434、`parse_qr_target`466、`group_qr_*`508-551）、
geo（`geo_opt_in/publish/presence/revoke/nearby/block/report`600-735 + `presence_json/peer_json/band_str`736-773）、
shake（`shake_start/join/ticket/cancel/confirm`775-864）、scan（`scan_payload/dispatch/json/confirm`227-371）、
policy（`signing_key/deeplink_policy/geo_config/classify/discovery_reply/join_reply`139-225）。

拆为 `server/src/discovery/` 目录（`discovery_mount.rs` → `discovery/mod.rs`，保留 `DiscoveryMount`/`assemble`/`routes`）：

| 新文件 | 职责 | 预计行 |
|---|---|---:|
| `discovery/mod.rs` | `DiscoveryMount`、`assemble`(76)、`routes`(106)、`DiscoveryState` | ~150 |
| `discovery/policy.rs` | 密钥/深链/geo 配置/错误分类/回复（139-225） | ~110 |
| `discovery/scan.rs` | scan 系列 handler（227-371） | ~150 |
| `discovery/qr.rs` | qr_encode/encode/parse/group_qr（372-551） | ~190 |
| `discovery/geo.rs` | geo 系列 + JSON 映射（600-773） | ~180 |
| `discovery/shake.rs` | shake 系列（775-864） | ~100 |

- 每文件 ≤~190，原文件降到 <200，消除 864 硬线。
- **调用点（低）**：`server/src/lib.rs:30` `pub mod discovery_mount;` 与 `server/src/stack/mod.rs:16,145,266,275,283`
  使用 `discovery_mount::DiscoveryMount`、`::assemble`、`.router`；目录化 + `pub use` 后这些路径不变。

### 4.6 P1-A：两个新增认知热点函数（名单红灯）

- **`crates/features/commerce/src/redpackets.rs::create_red_packet`（98-167，70 行/cog24）**：
  校验（108-136）→ digest/key（137-146）→ 事务/replay/fund（147-165）。
  拆为 `crates/features/commerce/src/redpackets/` 目录：
  - `redpackets/mod.rs`：`Commerce` impl 与 `create_red_packet` 编排（~35 行）；
  - `redpackets/validate.rs`：`validate_create_input`（108-136，~30 行）；
  - `redpackets/fund.rs`：`fund_escrow`（172-224）+ `insert_packet_and_shares`(439)、`split_shares`(521)；
  - `redpackets/claim.rs`：`claim_red_packet`（230-~275，cog24，存量热点）+ `grab_share`(484)、`expire_locked`(542)；
  - `redpackets/store.rs`：`load/load_by_key/scan/build/load_claim/direct_participant`（572-690）；
  - `redpackets/types.rs`：`RedPacketStatus/RedPacket/RedPacketClaim/RedPacketView/RawPacket`（12-68、610-638）。
  - 父函数降到 ≤35、校验子函数 ≤30，`create_red_packet` 离开 >20 名单。
  - **调用点**：`commerce/src/lib.rs:16` `pub mod redpackets;` 不变；`commerce/src/http.rs:583,603`
    以 `commerce.create_red_packet(...)` / `commerce.claim_red_packet(...)` 方法调用，跨子模块 `impl Commerce` 不变，**零改动**。
- **`crates/features/media/src/uploads.rs::upload_start`（173-214，42 行/cog21）**：
  拆为 `crates/features/media/src/uploads/` 目录：`uploads/mod.rs`（`MediaService` impl 与 `upload_start` 编排，~30 行）、
  `uploads/start.rs`（`validate_voice_upload_meta`(56)、`purpose_cap`(127)、`UploadStart` 类型）、
  `uploads/session.rs`（`session_of`(157)、`row_from_sql`(136)、`to_sql`(153)）、
  `uploads/finish.rs`（`finish_upload_locked`(530-586，cog25 存量热点)）、`uploads/progress.rs`（`UploadProgress/CompletedUpload`）。
  - `upload_start` 降到 ≤20 决策点；`finish_upload_locked` 顺带拆到 ≤20。
  - **调用点**：media crate 已普遍用 `impl MediaService` 多文件（`access.rs`、`backup/*.rs`），
    `use crate::MediaService;` 的调用方（`access.rs:16`、`backup/cache.rs:7` 等）无需改；`uploads` 模块声明在 media `lib.rs`，目录化保持路径。

### 4.7 P1-B：platform 增长簇（M 文件，净增长超 55；按职责外迁新增代码）

> 原则：**只外迁本轮新增的职责块**，不重写历史代码，避免范围爆炸。下列文件均为 M（已存在），
> 外迁后原文件净增长降到 ≤55，新文件均 <800。

| 原文件（base→HEAD） | 建议新文件（`crates/platform/src/`） | 外迁内容 | 预估原文件降至 |
|---|---|---|---:|
| `domain/groups.rs` 432→624 (+192) | `domain/groups/members.rs`、`domain/groups/notice.rs`、`domain/groups/qr.rs`、`domain/groups/types.rs` | `impl Platform` 76-495 成员/加人；504-612 公告/二维码；`GroupInfo/MemberRow/GroupSummary/GroupQrJoinability` | ~300 |
| `domain/groups_admin.rs` 324→463 (+139) | `domain/groups_admin/{announcement,invite,approval,mute,mention}.rs` | 5 个 `impl Platform` 块（47/88/163/325/395）按职责拆 | ~200 |
| `domain/users.rs` 308→409 (+101) | `domain/users/profile.rs`、`domain/users/auth.rs` | `impl Platform` 112-338 中 profile 与 auth 段；`auth_reply/mint_refresh` | ~260 |
| `domain/friends.rs` 232→345 (+113) | `domain/friends/requests.rs`、`domain/friends/relations.rs` | `impl Platform` 108-347；`RequestRecord/FriendRecord/ChangeRow` | ~220 |
| `domain/devices.rs` 54→177 (+123) | `domain/devices/register.rs`、`domain/devices/view.rs` | `impl Platform` 46-173 注册/视图；`DeviceRow/DeviceView/DeviceReg` | ~90 |
| `domain/repo/users.rs` 580→677 (+97) | `domain/repo/users/{sqlite,postgres,backend,profile_ext}.rs` | 三后端 impl（49/283/558）+ `load_profile_ext/update_profile_ext/find_id_by_phone` | ~350 |
| `domain/repo/groups_admin.rs` 258→320 (+62) | `domain/repo/groups_admin/{announcement,mute,invite,approval,mention}.rs` | 自由函数按域分组（27-299） | ~180 |
| `groups_admin.rs` 274→387 (+113，HTTP 层) | `groups_admin/{announcement,mute,invite,approval,mention}.rs` | axum handler 60-307；`routes()` 留 mod.rs | ~120 |
| `validate.rs` 141→202 (+61) | `validate/{name,contact,phone,handle}.rs` | 新增校验器（phone/handle/remark 等）；`mod.rs` 保留 `pub use` | ~150 |
| `storage/migrate.rs` 484→560 (+76) | `storage/migrate/{groups,call,media}.rs`（按迁移域） | 新增迁移段；与 `db/schema.rs` 重复 DDL 去重（§3.6） | ~480 |

- **调用点影响**：`domain/mod.rs`、`domain/repo/mod.rs` 已用 `mod`/`pub(crate) mod` 组织；目录化后更新 `mod` 声明与
  `pub use` 即可。`Platform` 方法跨文件 `impl Platform` 不变，HTTP 层（`platform/src/groups_admin.rs` 的 `routes()`）
  与 `domain` 服务层方法调用保持不变。repo 层 `UsersRepo`/`GroupsAdminRepo` trait 实现拆分后，`BackendUsersRepo`
  枚举分发（544-586）需在新文件间 `use`，属局部改动。

### 4.8 P1-C：其余生产增长文件

- `crates/ffi/src/types.rs` 320→542（+222）：按域拆 `ffi/src/types/{friend,profile,message,identity,media}.rs`
  （uniffi Record/Enum），`types.rs` 改 `types/mod.rs` 并 `pub use`；`ffi/src/lib.rs:48` `pub use types::{...}` 不变。
- `server/src/ai_mount.rs` 432→505（+73）：把翻译 provider 装配/handler 抽到 `server/src/ai/translate.rs`，
  `ai_mount.rs` 保留 `assemble`/路由；`server/src/stack/mod.rs:16` 引用不变。
- `server/src/history/model.rs` 185→256（+71）：`message_json_with_seq`(61-113, nest4) 抽到 `history/model/message_json.rs`，
  序列化辅助按消息类型分文件；`history/mod.rs:24-25` 的 `pub(crate) use model::...` 保持。
- 测试：`crates/platform/tests/groups_admin.rs` 445→740（+295）拆为 `tests/groups_admin/{announcement,mute,invite,approval,mention}.rs`
  （集成测试目录，物理行数，每文件 <800）；`crates/platform/tests/groups/roles_permissions.rs` 201→279（+78）
  把新增角色用例迁到 `tests/groups/roles_permissions_extra.rs`。测试拆分**不影响生产指标**，只清测试体量 ratchet。

### 4.9 红线核查：是否触碰“禁止新增 PagesX 合集页”

- **quality-gate.py 不扫描 Kotlin**（§0.3、§6.1），上述全部是 Rust 拆分，**不涉及 `PagesA.kt/PagesD.kt`，不触碰该红线**。
- 若后续单独处理 Kotlin 合集页（**不在本门、本任务不改**），必须遵守：**拆出来的每个文件是单页单文件**，
  禁止把 `PagesA.kt` 换名成 `PagesA2.kt`/`PagesContacts.kt` 继续做合集。按现有 `ui/v2/pages/{contacts,profile,discover,money}/`
  单页目录范式，建议目标（仅作后续参考，非本次交付）：
  - `PagesA.kt`（2189 行，含 `ChatPage`@119、`ContactsPage`@1550、`ProfilePage`@1732、`NewFriendsPage`@1905）
    → `chat/ChatPage.kt`、`contacts/ContactsHomeScreen.kt`（已存在 `contacts/ContactsHomeScreen.kt`，应复用而非新建）、
    `profile/MeHomeScreen.kt`（已存在）、`contacts/NewFriendsScreen.kt`（已存在）；
  - `PagesD.kt`（1219 行，含 `LoginPage`@104、`StatusPage`@772、`MyCodePage`@794、`FavoritesPage`@871、
    `CardsPage`@891、`StickersPage`@913、`SettingsPage`@1040）→ `login/LoginPage.kt`、`status/StatusPage.kt`、
    `profile/MyCodeScreen.kt`、`favorites/FavoritesScreen.kt`、`cards/CardsScreen.kt`、`stickers/StickersScreen.kt`、
    `settings/SettingsPage.kt`。
  - 路由接线在 `apps/mobile-android/.../ui/v2/WxNav.kt`（`import ...PagesA.ChatPage`@26、`PagesD.LoginPage`@57、
    `SettingsPage`@88；分发 `WxPage.CHAT -> ChatPage`@179、`SETTINGS`@215、`LOGIN`@216、二级页 @229-243）。
    拆分后需更新 import 与 `WxPage` 映射；`WxDestination.kt` 已存在路由枚举。**这属于 Kotlin UI 质量门，不是本次 quality-gate 红灯。**

---

## 5. 新增代码 vs 历史存量：分类与优先级

### 5.1 本次新增（A，应拆，P0/P1）

13 个被扫生产 Rust 新文件（合计 cog +254、impl +38、+3489 行）：

| 文件 | 红灯 | 优先级 |
|---|---|---|
| `crates/translation/src/hunyuan.rs` | 硬线 896、impl 13、cog+71、魔法 7 | **P0** |
| `crates/translation/src/direct.rs` | 硬线 854、impl 14、cog+44、魔法 3 | **P0** |
| `crates/ffi/src/client/commerce.rs` | cog+28、impl+2 | P1（已按 impl 拆分，文件 390 行，可再按方法域分） |
| `crates/platform/src/domain/call_signaling.rs` | cog+35、impl+2、254 行 | P1 |
| `crates/platform/src/domain/repo/call_signaling.rs` | cog+22、93 行 | P1 |
| `server/src/history/conv_search.rs` | 新增长函数 search | **P0** |
| `crates/ffi/src/client/translation.rs` | cog+9、impl+3、193 行 | P2（<800，随 ffi 拆分） |
| `ui/src-tauri/src/translate_local.rs` | cog+9、impl+3、184 行 | P2 |
| `server/src/history/conversations_list.rs` | 137 行、`list` 67 行 | P2 |
| `crates/platform/src/call_signaling.rs` | 136 行 | P2 |
| `crates/platform/src/domain/conversations.rs` | 61 行、impl+1 | P2 |
| `crates/platform/src/conversations.rs` | 38 行 | P2 |
| `crates/translation/examples/direct_translate.rs` | 82 行（example，非生产主路径） | P2 |

### 5.2 本次修改（M，新增膨胀代码应拆，P0/P1）

- **P0**：`crates/ffi/src/client/mod.rs`(+642)、`crates/client/src/execute/handlers.rs`(+163，build_send_body)、
  `server/src/history/handlers.rs`(+62，send_message)、`server/src/discovery_mount.rs`(+193 越线)。
- **P1**：`crates/features/commerce/src/redpackets.rs`（create_red_packet 新热点）、
  `crates/features/media/src/uploads.rs`（upload_start 新热点）、
  platform 增长簇（`domain/groups.rs`、`domain/groups_admin.rs`、`domain/users.rs`、`domain/friends.rs`、
  `domain/devices.rs`、`domain/repo/users.rs`、`domain/repo/groups_admin.rs`、`groups_admin.rs`、`validate.rs`、
  `storage/migrate.rs`）、`crates/ffi/src/types.rs`、`server/src/ai_mount.rs`、`server/src/history/model.rs`。
- **P1 测试**：`platform/tests/groups_admin.rs`(+295)、`platform/tests/groups/roles_permissions.rs`(+78)。

### 5.3 历史存量（被 diff 连带触及但非本轮 delta 红灯，标注暂不动，P2）

- `server/src/identity_mount.rs`（1135 生产行，base 已 >800；本轮净增长在容差内，未报体量红；
  含 `qr_exchange/login_challenge/privacy_evaluate/login_verify` 等存量长函数；`qr_create` 本轮已消除）。
- `crates/features/identity/src/qr_login.rs`（1000 行，base 已 >800；`bind_with_secret_with`/`consume_exchange_with_device`
  为存量长函数，后者在 long_fn 豁免名单）。
- `crates/features/commerce/src/redpackets.rs::claim_red_packet`（cog24，base 同值，非新增名单）、
  `crates/features/media/src/uploads.rs::finish_upload_locked`（cog25，base 同值）。
- `docs/bench/quality-allowlist.json` 中 33 条 `dup_windows`（admin/ledger trait 签名镜像）、
  7 条 `file_size`（`favorites/service.rs`、`features/calls/call_state.rs`、`features/content/{articles,http,moments,status,videos}.rs`，
  均不在本 diff 子集）、2 条 `long_fn_keys`（`content/http.rs::dispatch`、`qr_login.rs::consume_exchange_with_device`）。
- 这些在 `--diff` 模式下**不阻塞**（ratchet 只比同文件集 delta 与名单集合差）；建议在全量模式里程碑
  （`docs/bench/quality-targets.json` M1 已到期 2026-12-10）中单独排期，避免本轮范围爆炸。

### 5.4 建议执行顺序（优先级）

1. **P0 名单 + 硬线 + 峰值**（机械拆分、风险低、直接清红灯）：
   hunyuan/direct 目录化 → ffi/client/mod 按域拆 → 三个新增长函数（build_send_body/send_message/search）→ discovery_mount 目录化。
2. **P1 标量与增长簇**：魔法数字抽常量（schema/migrate 优先）→ redpackets/uploads 热点拆分 → platform 增长簇与 ffi/types、ai_mount、history/model → 两个测试文件拆分。
3. **P2 存量标注**：identity_mount/qr_login/存量热点/豁免位点登记到后续全量治理，本轮不动。
4. 每拆完一批复跑 `python3 scripts/quality-gate.py --diff --slack 5` 验证，**不要用改阈值/加 allowlist 凑绿**。

---

## 6. 红线与口径核查

### 6.1 “禁止新增 PagesX 合集页”

- quality-gate 探针只扫描 Rust（`quality_probe.py:36` ROOTS、`:143-158` 仅 `*.rs`），**不扫描 Kotlin**；
  本报告全部拆分方案均为 Rust，**不新增/修改任何 PagesX 合集页**。
- Kotlin 侧 141 个 `.kt` 在 diff 中（含 `apps/mobile-android/.../ui/v2/pages/PagesA.kt` 2189 行、`PagesD.kt` 1219 行），
  但它们不进入本门指标。若后续拆 Kotlin，必须单页单文件（§4.9），不得换名继续做合集。

### 6.2 不许调阈值 / 不许加 allowlist

- 本报告**未建议**修改 `--slack 5`、`FILE_LARGE_THRESHOLD=800`、`FILE_HUGE_THRESHOLD=1200`、`FILE_GROWTH_LINES=50`，
  也未建议向 `docs/bench/quality-allowlist.json` 新增条目。
- 所有建议均为“拆文件 / 抽常量 / 降复杂度 / 修正 diff 基线接线”。其中“修正 audit 步骤 `CI_BASE_SHA` 接线”
  （§1.3、§8）属于**基线口径对齐**（coverage/unwrap job 已有先例），不是放宽阈值或白名单；是否采用由负责人决定，本任务不改 CI。

### 6.3 “生成代码被误算”核查（不适用，附证据）

- 对 67 个被扫生产文件检索 `@generated|DO NOT EDIT|auto-generated|generated by`：**0 命中**。
- `crates/ffi/src/client/mod.rs`、`types.rs` 中的 `#[uniffi::export]`、`#[derive(uniffi::Record/Enum/Object)]`
  是**手写 Rust 导出属性**（UniFFI 据此生成其他语言绑定，生成产物不在 `crates/ffi/src` 内），不是被误算的生成源码。
- 因此当前热点**不存在“排除生成物”的正确修法**；若未来引入 `build.rs` 生成的 `.rs`（如 `OUT_DIR` 下），
  正确做法是在探针 `rust_files()` 中按路径/`@generated` 标记排除（口径修正，不碰阈值），并在报告中留证。

### 6.4 脚本自身口径注意点（非阈值问题，供决策）

1. **`--diff` 基线解析**：audit 步骤未设 `CI_BASE_SHA`，默认 `origin/main`（CI fetch 后即 PR 目标 main）。
   本地 `main` 分支（7e0ec8f，0.4.1）与 `origin/main`（b821c9e，0.5.0）不同，脚本优先 `origin/main`，
   因此本地复现与 CI 一致（582 文件）。任务描述的 8f2fe96 是 HEAD~1，需显式 `CI_BASE_SHA=8f2fe96` 才会用。
2. **净值扣减是全局条数**：`dup_windows` 原始 13 被 33 条豁免扣成 0；`magic_total` 等无豁免。
   豁免条数不区分是否在当前 diff 子集，可能让子集指标被全局豁免抵消（当前 dup 即如此），但这不是本次红灯。
3. **名单集合差不吃 slack**：`long_fn_keys`/`cognitive_hot_keys` 只要 `now-base-allowlist` 非空即失败，
   与 `--slack 5` 无关；这就是为什么 3+2 个函数即使数量增量在 slack 内也单独报红。
4. **文件体量双规则**：绝对硬线（新越过 800/1200）不被 slack 豁免；已在阈值以上的文件只判净增长（容差 55）。
   `ffi/client/mod.rs` 已 >1200 但 base 也 >1200，故只报 +642 增长，不报“新越过 1200”。

---

## 7. 拆完后预计再过门禁的关键数字

> 预估基于当前探针口径与 §4 的外迁方案；**最终以拆完后复跑 `python3 scripts/quality-gate.py --diff --slack 5` 为准**。
> 标“拆分可直接下降”的指标由文件/函数拆分与常量抽取驱动；标“求和不变”的指标必须配合降复杂度或基线口径修正。

| 指标 | 当前 | 门禁目标(base+5) | 拆分/重构后预估 | 达成手段 |
|---|---:|---:|---:|---|
| 函数 >60 行 | 20 | ≤17 | **12~15** | 拆 5 个 >100 函数 + 5~8 个 61-100 函数到 ≤60 |
| 函数 >100 新增名单 | 3 | 0（名单） | **0** | build_send_body/search/send_message 拆到 ≤100（目标 ≤60） |
| 认知 >20 新增名单 | 2 | 0（名单） | **0** | create_red_packet/upload_start 拆到 ≤20 决策点 |
| 单函数认知峰值 | 32 | ≤33（容错内，非红） | **≤20~24** | send_message 等拆分后峰值下降（顺带更稳） |
| 单文件 impl 峰值 | 14 | ≤11 | **≤8** | direct/hunyuan 目录化，每文件 impl ≤3 |
| impl>8 文件数 | 2 | ≤5（容错内） | **0** | 同上 |
| 生产文件 >800 硬线 | 3 个新越线 | 0 | **0** | hunyuan/direct/discovery 拆到 <800 |
| 生产文件净增长 | 16 项超 55 | 0 项 | **0** | 外迁使原文件净增长 ≤55，新文件 <800 |
| 测试文件净增长 | 2 项超 55 | 0 项 | **0** | groups_admin/roles_permissions 测试拆分 |
| 魔法数字总数 | 55 | ≤34 | **28~34** | 抽 ≥21 个字面量为 const（schema/migrate/ffi/hunyuan/devices/direct） |
| 认知复杂度总量 | 2801 | ≤2187 | **拆分后约 2801（求和不变）**；需降 ≥614 决策点或基线修正 | 见 §8 |
| 顶层 impl 块总数 | 106 | ≤69 | **拆分后约 106（求和不变）**；需合并 impl 或基线修正 | 见 §8 |

**关键诚实结论**：

- 拆文件能确定性解决 **函数长度、文件行数、impl 峰值/超 8 文件、认知峰值与热点名单、文件增长、魔法数字（抽常量）**，
  这些覆盖了本次 21 项文件红灯 + 5 个名单红灯 + 3 个标量红灯（gt60、magic、impl 峰值）。
- **`cognitive_total`(+619) 与 `impl_blocks_total`(+42) 两个求和标量，纯拆分不下降**。
  - `impl_blocks_total`：+42 中 38 来自 13 个新文件的新 impl 块；direct/hunyuan 的块分属不同类型，无法跨类型合并。
  - `cognitive_total`：+619 中新增文件 +254、修改文件 +365；拆函数只移动决策点。
  - 这两项要在**不调阈值、不加白名单**前提下过门禁，现实路径是：
    1. **降复杂度**：对 Top 贡献函数做真正的分支简化/去重（如客户端 `build_send_body` 与服务端 `send_message`
       重复的 voice 校验抽到共享 crate；schema↔migrate 重复 DDL 去重；表驱动替代 `match` 长分支；早返回减少嵌套），
       目标净减 ≥614 决策点、合并 ≥37 个 impl 块——工作量大，需逐函数评审；
    2. **基线/口径修正（推荐先确认）**：audit 步骤对齐 coverage/unwrap 的 `CI_BASE_SHA` 接线，使增量门禁比较
       真实 PR 基线；或在探针层面对**新增文件**采用“绝对阈值 + 单文件”口径（新文件 base=0 时不应把全部新增
       决策点/impl 块计入 `delta` 求和，而应只判 800/1200 与单函数/单文件峰值）。这属于**脚本/CI 口径修正**，
       不是放宽阈值或白名单，但本任务只读，仅给出建议，不实施。
  - 若负责人确认本轮评审范围就是 8f2fe96 检查点（11 文件），则该范围 **EXIT=0 已通过**（§1.3），无需上述大改。

---

## 8. 其余 C10 子门本地状态（quality-gate.py 之外，按任务要求顺带核查）

> 只跑离线可跑项；需要网络/缺失二进制的标 SKIP 并写原因。日志在 `/home/user/qa-logs/subgate-*.log`。

| CI 步骤（`ci/jobs/audit/job.yml`） | 本地结果 | 证据/原因 |
|---|---|---|
| C10 quality metrics（本报告主项） | **FAIL exit1** | 见 §1.2 |
| C10 domain layer SQL ratchet `check_domain_sql.py` | **PASS exit0** | `platform SQL gate ok: total=0, files=0, handler_db_locks=0` |
| C10 typos `typos` | **SKIP** | 本机未安装 `typos`（CI 由 taiki-e/install-action 安装） |
| C10 cargo deny `advisories bans sources` | **SKIP** | 本机无 `cargo-deny`；`advisories` 还需联网拉 advisory DB；`bans/sources` 装工具后可离线跑 |
| C10 root lock closed `cargo metadata --locked` | **PASS exit0** | `/home/user/qa-logs/cargo-metadata-root.status` = ROOT_META_EXIT=0 |
| C10 dependency graph `dep_graph_guard.py` | **PASS exit0** | `依赖图干净：46 成员，无环，分层方向合规，孤儿 8 个均在基线，孤岛 2 个均已登记 SEAM` |
| C10 ADR-28 scope `guard_scope_guard.py` | **本地超时未判定（exit124，>200s 无输出）** | 空闲复跑仍 124；CI 有完整 cargo 环境需复跑。注意 CI-of-CI 单测 `test_production_code_is_clean_now` 失败并列出 `crates/platform/src/domain/groups_admin.rs` 违规片段，提示该守卫可能有真实 finding，需在 CI/更长超时确认 |
| C10 progress snapshot `progress_snapshot.py --check` | **PASS exit0** | `进度快照校验：101 卡，漂移 0 条` |
| C10 desktop lock closed `cargo metadata --locked`（ui/src-tauri） | **PASS exit0** | TAURI_META_EXIT=0 |
| C10 root advisory audit `cargo audit` | **SKIP** | 无 `cargo-audit` 且需联网 advisory DB |
| C10 desktop advisory audit `cargo audit`（ui/src-tauri） | **SKIP** | 同上 |
| C10 action pins `check_pins.py --pins-only` | **PASS exit0** | `checked 25 workflow/fragment files; 0 policy violations` |
| C10 action pins 完整 `check_pins.py` | **PASS exit0** | `checked 9 workflow/fragment files; 0 policy violations` |
| C10 integration-requests `check_integration_requests.py` | **PASS exit0** | `integration-requests: 128/128 machine-readable` |
| C10 composed workflows `compose.py --check --check-live` | **PASS exit0** | `check release.yml: ok；live ci.yml: ok；live release.yml: ok` |
| C10 CI-of-CI unit tests `python -m unittest discover -s ci/jobs/tests` | **FAIL exit1** | `Ran 218 tests ... FAILED (failures=4, skipped=2)`，见下 |

**CI-of-CI 4 个失败（`/home/user/qa-logs/subgate-ci-unittest.log`）**：

1. `test_ci.Adr28AsyncDbGuardTest.test_production_code_is_clean_now`：断言非空列表，指向
   `crates/platform/src/domain/groups_admin.rs`（与 ADR-28 scope 守卫超时相互印证，**疑似真实漂移**，需 CI 复跑确认）。
2. `test_ci.OldUiRetirementTest.test_only_core_bridge_is_registered`：期望 bridge 仅 `core/win_control/win_state`，
   实际多出 `translate_cancel/translate_consent_grant/translate_consent_revoke/translate_get_mode/translate_set_mode/translate_consent_status/translate_local`
   （本轮新增翻译 FFI 命令，**疑似真实漂移**）。
3. `test_ci.OldUiRetirementTest.test_readme_command_lists_match_registry`：上述 7 个 `translate_*` 命令未同步到 `ui/README.md`（文档漂移）。
4. `test_dep_graph_guard.RealRepoWiringTest.test_guard_passes_on_real_repo`：`[Errno 2] No such file or directory: 'cargo'`
   ——**本地环境问题**（unittest 子进程 PATH 不含 `~/.cargo/bin`）；手动 `PATH=$HOME/.cargo/bin:$PATH python3 scripts/dep_graph_guard.py` 已 PASS，CI 有 cargo，不应据此判红。

> 以上 1-3 属 quality-gate.py 之外的 audit 子门，本任务只诊断不修复；建议与 quality-gate 拆分并行排期，
> 尤其 #1 与 §4.7 platform/groups_admin 拆分可协同。

---

## 9. 证据与复现清单

- 原始门禁日志：`/home/user/qa-logs/quality-gate-baseline.log`（本目录副本 `quality-gate-baseline.log`）
- 8f2fe96 对照日志：`/home/user/qa-logs/quality-gate-checkpoint-8f2fe96.log`（副本同名）
- HEAD/BASE 探针 JSON：`/home/user/qa-logs/probe-head.json`、`probe-base.json`
- 函数级 dump 与归因：`/home/user/qa-logs/fns-head.json`、`fns-base.json`、`compare-fns.txt`（副本 `compare-fns.txt`）
- 魔法数字按文件：`/home/user/qa-logs/magic-per-file.txt`
- diff 文件清单与状态：`/home/user/qa-logs/diff-files.txt`（582）、`diff-name-status.txt`
- 其余子门日志：`/home/user/qa-logs/subgate-*.log`、`cargo-metadata-*.status`
- 复现命令：
  ```bash
  cd /home/user/Doubao/chats/38455306599034882/wt/prefill
  python3 scripts/quality-gate.py --diff --slack 5            # CI 口径，EXIT=1
  CI_BASE_SHA=8f2fe96 python3 scripts/quality-gate.py --diff --slack 5   # 检查点对照，EXIT=0
  ```
- 本任务全程**未修改仓库源码、未 commit**；仅在 `/home/user/qa-logs/`（允许写入）与本报告目录落盘，
  临时 git worktree（`/home/user/qa-logs/base-wt`）已创建后移除。
