# 质量门禁重做与测试巨石治理报告（2026-12-03）

> 范围：`scripts/quality-gate.py`、`docs/bench/quality_probe.py`、`docs/bench/quality-targets.json`（新增）、
> `docs/bench/quality-allowlist.json`、`docs/code-quality-audit.md`，以及 4 个测试巨石拆分
> （`crates/features/media/tests/g04*`、`crates/platform/tests/{account_surfaces,g05_content,wallet}*`）。
> 未改 `scripts/count_unwraps.py`（现有 `--fail-on-increase` 已满足，仅被门禁复用）、
> 未改 `docs/bench/quality-baseline.json`（按要求**未运行 `--update`**，基线由汇总阶段统一刷新）、
> 未改 CI（`ci/jobs/workflows/**` 与 compose 无需变更）。

## 1. 结论（TL;DR）

1. **门禁升级完成**：在保留全部历史 ratchet 与退出码语义（变差即非 0、`--slack`/`--diff`/`--update`/`--explain`）
   的前提下，新增 10 个标量指标（认知复杂度 3、内聚 3、生产体量 2、测试体量 2）、分阶段下降里程碑
   （M1/M2/M3，到期未达标即失败）、测试文件体量 ratchet（独立豁免键 `test_file_size`），并在全量模式
   复用 `dep_graph_guard.py` 与 `count_unwraps.py --fail-on-increase` 两个守卫。`--explain` 逐指标写清口径。
2. **4 个测试巨石全部拆到单文件 ≤800 行**：最大单文件从 2199 行降到 559 行；测试数 **81 → 81**、
   断言数 **710 → 710**，零删除；`cargo test` 四个 target 实跑 **81 passed / 0 failed**。
3. **门禁可重复、可解释、CI 可跑**：`python3 scripts/quality-gate.py` 正常执行并给出表格化结论与
   `--explain`；当前全量退出码为 **1**，唯一红灯是 `跨文件重复窗口 4 → 10（净值）`，来自**并行生产代码拆分**
   （探针只扫生产代码，本次测试拆分不影响该指标），按红线未放宽阈值、未扩 allowlist、未手改基线、未跑 `--update`。
4. **未碰生产源码**（`crates/*/src/**`），未新增 `#[allow]`（仅 3 处 `#[path]` 指回共享夹具），
   未引入第三方 Python 依赖（探针/门禁仍纯标准库），未执行任何写操作型 git 命令。

---

## 2. 新指标清单（名称 / 口径 / 基线 / 目标 / 失败条件）

口径均为启发式、纯标准库；权威 ratchet 基线仍是 `docs/bench/quality-baseline.json`（本轮未刷新）。
"基线"列的 2026-12-03 实测值来自 `docs/bench/quality_probe.py` 实跑（并行拆分进行中，部分值会随生产拆分波动）。

### 2.1 里程碑驱动下降（全量模式取最近一个已到期里程碑；到期未达标即 exit 1）

| 键 | 名称 | 口径 | 初始基线 | M1 12-10 | M2 12-24 | M3 01-15 | 失败条件 |
|---|---|---|---|---|---|---|---|
| `dup_windows` | 跨文件重复窗口（净值） | 8 行归一化跨文件重复窗口数，扣 allowlist 豁免条数 | 4 | 4 | 3 | 2 | 到期净值 > 目标；未到期受 ratchet（不得高于基线净值 4） |
| `magic_total` | 魔法数字总数（净值） | 两位以上、非 const/static 行、非常见值（0/1/2/10/16/24/60/100/1000…）与 HTTP 状态码，扣豁免 | 170 | 170 | 155 | 140 | 到期净值 > 目标；靠按含义命名常量收口，不靠放宽白名单 |
| `cognitive_total` | 认知复杂度总量 | 函数体扁平决策点 `if/for/while/match/&&/\|\|/?` 计数之和（**非** Sonar 嵌套加权） | 17791（实跑 17761–17791） | 17791 | 17200 | 16500 | 到期总量 > 目标；热点名单另做集合差 ratchet |
| `count_cognitive_gt20` | 认知复杂度 >20 函数数 | 决策点计数 >20 的函数数 | 12 | 12 | 8 | 4 | 到期 > 目标；`cognitive_hot_keys` 新增即失败 |
| `cohesion_impl_gt8` | impl>8 的文件数 | 单生产文件列 0 顶层 `impl` 块 >8 的文件数（职责混装代理） | 7 | 7 | 5 | 3 | 到期 > 目标；靠按职责拆目录/门面 trait，不靠把 impl 挪进同一文件 |
| `prod_files_over_1200` | 生产文件 >1200 行 | 生产代码物理行数 >1200 的文件数 | 0 | 0 | 0 | 0 | 到期出现即失败（硬结构线，`--slack` 不豁免） |
| `prod_files_over_800` | 生产文件 >800 行 | 生产代码物理行数 >800 的文件数 | 1（`identity/src/session.rs` 826，拆分中已归零） | 1 | 0 | 0 | 到期 > 目标；逐文件净增长另受 `file_size` ratchet |
| `test_files_over_1200_count` | 测试文件 >1200 行 | 集成测试物理行数 >1200 的文件数（覆盖 `tests/`） | 4（本轮 4 个巨石） | 0 | 0 | 0 | 到期仍有 >1200 测试巨石即失败 |
| `test_files_over_800_count` | 测试文件 >800 行 | 集成测试物理行数 >800 的文件数 | 12（拆前）→ 8（本轮拆后） | 8 | 4 | 0 | 到期 > 目标；逐文件净增长另受 `test_file_size` ratchet |

### 2.2 仅 ratchet（只许变好，变差即非 0；基线 `--update` 后生效）

| 键 | 名称 | 口径 | 2026-12-03 实测 | 失败条件 |
|---|---|---|---|---|
| `cognitive_max` | 单函数认知峰值 | 单个函数扁平决策点计数最大值 | 29 | 当前 > 基线即失败 |
| `impl_blocks_total` | 顶层 impl 块总数 | 全部生产文件列 0 起始 `impl` 块计数之和 | 1111 | 总量反弹即失败 |
| `impl_blocks_max` | 单文件 impl 块峰值 | 单生产文件顶层 impl 块数最大值（实测峰值 `platform/src/storage/port.rs` = 26） | 26 | 峰值反弹即失败 |

### 2.3 保留的历史 ratchet 指标（基线 `quality-baseline.json`）

`count_len_gt60`（函数 >60 行，基线 0）、`count_len_gt100`（>100 行，0）、`count_nest_gt3`（嵌套 >3 层，0）、
`dup_windows`、`magic_total`，以及名单 `long_fn_keys` / `cognitive_hot_keys` 的集合差比对。
`>60` 行硬 0 **保留**：它仍是单函数过长的硬底线；本轮在其之外补复杂度与内聚轴，而非替换它。

### 2.4 文件体量逐文件 ratchet（生产 + 测试）

- 生产：探针 `file_lines`（全量路径→生产行数）、`files_over_800/1200`；门禁 `evaluate_file_sizes()`。
- 测试：探针新增 `test_file_lines`（`crates/*/tests/**` 与根 `tests/**` 的**物理行数**，整份测试文件都算）、
  `test_files_over_800/1200`（列表）与 `test_files_over_800_count/1200_count`（标量）；门禁 `evaluate_test_file_sizes()`。
- 通用规则 `evaluate_size_map()`：①新越过 800/1200 绝对硬线（`--slack` 不豁免，新文件出生即超限也失败）；
  ②已跟踪文件净增长 > `FILE_GROWTH_LINES`(50)+slack；豁免键分别为 `file_size` / `test_file_size`。
  `quality-allowlist.json` 中 `test_file_size` 为**空数组**（未塞任何豁免路径）。

### 2.5 复用守卫（不另建）

- **模块边界/依赖方向**：全量模式运行 `scripts/dep_graph_guard.py`（复用 `dep_graph_baseline.json`、`wiring-baseline.json`），
  权威判定依赖环（硬）、`wxlike-platform → wxlike-net` 分层反向边（硬）、新增孤儿（基线只降）、测而未接孤岛 SEAM；任一非 0 即门禁失败。
  不另建依赖图：cargo metadata 解析、dev/build 依赖区分、外部桌面入口闭包已有单一真相源与自测，另建会口径漂移。
- **unwrap=0**：全量模式运行 `scripts/count_unwraps.py --fail-on-increase`（生产 `unwrap()/expect()` 基线 total=0，回潮即非 0）。
- 门禁子进程给守卫补 `~/.cargo/bin` 到 `PATH`，解决直接 `python3` 跑找不到 `cargo` 的问题。

### 2.6 里程碑机制与净值口径

- 配置 `docs/bench/quality-targets.json`：M1=2026-12-10、M2=2026-12-24、M3=2027-01-15；全量模式按本机日期取最近一个已到期里程碑，
  当前值（`dup`/`magic` 为扣豁免后的净值）高于目标即失败；未到 M1 前只做 ratchet。`--diff` 不做日期里程碑（子集总量不可比）。
- 净值：基线标量存净值（`--update` 写盘时原始值 − 当时 allowlist 豁免条数）；检查时当前原始值先扣当前豁免条数再与基线净值比；
  `--update` 与比对共用 `net_metric_value()`，避免"更新按原始值拒绝、检查按净值放行"的漂移。
- 新指标首次进入基线（基线缺键）时表格显示"— / 新"并跳过该指标 ratchet（不把存量误判为新增），提示待 `--update`；
  `--update` 对缺键指标按首次快照写入、不按"变差"拒绝，且更新前要求两守卫干净。

---

## 3. 4 个测试巨石拆分结果（拆前/拆后行数与测试数）

形态：cargo 自动发现的稳定布局 **`tests/<name>/main.rs`（薄根）+ `tests/<name>/*.rs` 子模块**；
`cargo test -p <pkg> --test <name>` target 名不变。子模块顶部 `use super::*;` 复用根的 import 与 helper；
platform 三个文件的共享夹具 `mod common;` 因根文件下移一层，改为 `#[path = "../common/mod.rs"] mod common;`
指回 `tests/common/mod.rs`（`#[path]` 不是 `#[allow]`，未新增任何 `#[allow]`）。拆分只搬代码、不改逻辑、不删断言。

| target | 拆前行数 | 拆后文件数 | 拆后总行数（含模块样板） | 拆后最大单文件 | 测试数 拆前→拆后 | 断言数 拆前→拆后 |
|---|---:|---:|---:|---:|---:|---:|
| `wxlike-media --test g04` | 2199 | 7（main + 6） | 2234 | 559 | 33 → 33 | 241 → 241 |
| `wxlike-platform --test account_surfaces` | 1789 | 6（main + 5） | 1818 | 552 | 16 → 16 | 204 → 204 |
| `wxlike-platform --test g05_content` | 1575 | 5（main + 4） | 1600 | 553 | 9 → 9 | 115 → 115 |
| `wxlike-platform --test wallet` | 1343 | 5（main + 4） | 1369 | 520 | 23 → 23 | 150 → 150 |
| **合计** | **6906** | **23** | **7021** | **559** | **81 → 81** | **710 → 710** |

说明：

- 拆后各文件行数之和略增（6906 → 7021，+115），增量是每个子模块的模块头、`use super::*;`、`mod` 声明等机械样板；
  巨石的本质问题（单文件 2199 行）已消除（最大 559 行，全部 ≤800）。
- **拆前测试数**为对 `/tmp/test_monolith_backup/` 原始字节的静态计数（正则 `#[\s*(?:tokio::)?test\b`，含带参数的
  `#[tokio::test(flavor=...)]`）；**拆后测试数**为 cargo 实跑 `test result: ok. N passed`。两者逐 target 相等。
- 静态保全校验：每个原始非空行、每个测试/辅助函数名在新树中逐字保留（`missing_lines=0`、`missing_fns=0`），
  断言正则计数 710 → 710。

### 3.1 cargo 实跑结果（串行、一次一条，避免与并行代理抢 target 锁）

| 命令 | 结果 | 耗时 |
|---|---|---:|
| `cargo test -p wxlike-media --test g04` | `test result: ok. 33 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out` | 0.44s |
| `cargo test -p wxlike-platform --test account_surfaces` | `test result: ok. 16 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out` | 10.57s |
| `cargo test -p wxlike-platform --test g05_content` | `test result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out` | 3.11s |
| `cargo test -p wxlike-platform --test wallet` | `test result: ok. 23 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out` | 7.96s |

合计 **81 passed / 0 failed**，与拆前静态数 81 一致（不少于拆分前）。四个 target 的测试二进制均从
`tests/<name>/main.rs` 运行（日志 `Running tests/<name>/main.rs`）。

> 过程如实记录：首轮 `g05_content` 曾因并行生产代码瞬时编译/锁返回 rc=101（无测试结果行），
> 串行重试第 2 轮即 9 passed；`wallet`/`account_surfaces`/`g04` 首轮即绿。最终上表为各 target 最后一次绿色运行。

---

## 4. 门禁实跑摘要（`python3 scripts/quality-gate.py` 与 `--explain`）

### 4.1 `python3 scripts/quality-gate.py --explain`

- 退出码 **0**；输出逐指标说明：历史函数级口径、认知复杂度（扁平决策点、与 Sonar 加权的区别）、
  内聚（impl 块/长度分布）、模块边界（复用 dep_graph_guard 的理由）、生产+测试文件体量、里程碑机制、
  unwrap 守卫、三种模式、豁免与净值口径。`--explain` 不跑探针/守卫，可重复执行。

### 4.2 `python3 scripts/quality-gate.py`（2026-12-03 最终实跑）

退出码 **1**（门禁如实报红，非崩溃；输出可解释）。表格摘要：

```
指标                              基线      当前      容错      变化
函数 >60 行                         0       0              +0
函数 >100 行                        0       0              +0
嵌套 >3 层                          0       0              +0
跨文件重复窗口                          4      10              +6 ✗
魔法数字总数                         170     170              +0
认知复杂度总量                          —   17761               新
单函数认知峰值                          —      29               新
认知复杂度>20 函数                      —      12               新
顶层 impl 块总数                      —    1111               新
单文件 impl 块峰值                     —      26               新
impl>8 的文件数                      —       7               新
生产文件 >800 行                      —       0               新
生产文件 >1200 行                     —       0               新
测试文件 >800 行                      —       8               新
测试文件 >1200 行                     —       0               新
生产文件体量：>800 行 0 个、>1200 行 0 个（净增长容差 +50；800/1200 硬线）
测试文件体量：>800 行 8 个、>1200 行 0 个（物理行数；净增长容差 +50；800/1200 硬线）
里程碑：首个里程碑尚未到期，当前只做 ratchet（允许存量、不反弹）。
守卫通过：依赖图守卫 dep_graph_guard
守卫通过：unwrap 守卫 count_unwraps

质量闸门未通过：
  ✗ 跨文件重复窗口：4 → 10（+6，容错 +0）
```

**对唯一红灯的如实说明（不得靠放宽"通过"）**：

- `dup_windows` 基线净值 4（原始 7 − allowlist 3 条 identity/relations 存储错误枚举镜像豁免）；
  当前原始 13 − 当前豁免 3 = 净值 10。探针重复窗口**只扫生产代码**（`rust_files()` 排除 `tests/`），
  本次 4 个测试文件拆分不进入该指标；+6 来自并行生产代码拆分过程中的瞬时重复（与本轮测试治理无关）。
- 按任务红线：**未**修改 `quality-baseline.json` 的 dup 值、**未**动 allowlist、**未**运行 `--update`、
  **未**放宽阈值。该红灯应由汇总阶段在并行生产拆分落地、全量稳定后统一 `--update` 刷新基线；
  门禁的"变差即非 0"语义在此期间正确地保持了警觉。
- 新增 10 个标量因基线缺键显示"新"并跳过 ratchet（设计如此，避免把存量误判为新增），待 `--update` 后启用；
  `cognitive_hot_keys` 名单同理（缺键时跳过集合差）。
- 两守卫实跑：`dep_graph_guard.py` rc=0（42 成员、无环、分层合规、孤儿 6 均在基线、孤岛 1 已登记 SEAM）；
  `count_unwraps.py --fail-on-increase` rc=0（基线 0 → 当前 0）。
- 里程碑 M1（2026-12-10）尚未到期，当前只做 ratchet；到期后 `test_files_over_1200_count` 目标 0 已由本轮拆分达成，
  `test_files_over_800_count` 目标 8 也与本轮拆分后的实测 8 对齐。

---

## 5. 旧门禁 → 新门禁对照（哪条替换、哪条保留、为什么）

| 旧门禁条目 | 新门禁处置 | 理由 |
|---|---|---|
| 函数 `>60` 行硬 0（只量行数、无复杂度/职责/耦合） | **保留** `count_len_gt60` ratchet（基线 0），**补充**认知复杂度、impl 内聚、函数长度分布 | 行数是硬底线不能放松；但单看行数会漏掉"短函数高复杂度/god object"，故补轴而非替换 |
| 文件体量仅 ratchet 冻结（27 存量各允许 +50、不要求下降） | **保留**逐文件 ratchet（+50、800/1200 硬线），**新增** M1/M2/M3 里程碑下降目标 | ratchet 防反弹，里程碑驱动存量收敛，二者互补 |
| 重复窗口 4 / 魔法数 170 仅"不比基线差" | **保留**净值 ratchet，**新增**到期下降目标（dup 4→3→2、magic 170→155→140） | 旧规则只冻结不改善；里程碑给可解释、可排期的下降曲线，目标只许收紧 |
| 探针只扫生产代码，`tests/` 不在门禁内 | **新增**集成测试扫描 + 测试体量 ratchet/里程碑（`test_file_size` 独立豁免键） | 测试巨石同样不可评审、合并冲突集中，必须纳入门禁 |
| 无模块边界/依赖方向判定 | **复用** `dep_graph_guard.py`（全量模式子进程），不另建 | 单一真相源、避免口径漂移；分层/环/孤儿/SEAM 已有权威实现 |
| unwrap=0 由独立脚本守底 | **保留** `count_unwraps.py --fail-on-increase` 并接入全量门禁 | 退出码语义不变；一次 `quality-gate.py` 跑完 |
| 退出码语义（变差即非 0、`--slack`/`--diff`/`--update`/`--explain`） | **全部保留**；里程碑失败、守卫失败同样返回非 0 | CI 与本地习惯不变；`--explain` 逐指标写清口径/基线/目标/失败条件 |
| 豁免机制（allowlist + 理由） | **保留**；新增空数组 `test_file_size` 与 `_test_file_size_usage` 注释，未加任何豁免条目 | 豁免显式、有理由；本轮不靠扩 allowlist 通过 |
| 探针输出键 | **保留全部旧键**，仅追加新键（`cognitive_*`、`impl_*`、`fn_len_*`、`test_*`、`prod_files_over_*` 等） | 不破坏既有消费方（dashboard/CI/审计脚本） |

---

## 6. 改动文件清单（均在硬约束允许范围内）

| 文件 | 改动 |
|---|---|
| `scripts/quality-gate.py` | 重写：10 个新 METRICS、里程碑评估、生产/测试通用体量 ratchet、全量复用两守卫、`--explain` 重写、`--update` 净值自洽与守卫前置校验；保留旧函数与退出码语义 |
| `docs/bench/quality_probe.py` | 升级：认知复杂度、impl 内聚、函数长度分布、集成测试体量扫描；保留全部旧输出键；纯标准库 |
| `docs/bench/quality-targets.json` | **新增**：M1/M2/M3 里程碑、9 个指标 baseline/targets/failure、文件体量阈值、守卫复用声明 |
| `docs/bench/quality-allowlist.json` | 新增空数组 `test_file_size` 与用法注释（未加任何豁免条目） |
| `docs/code-quality-audit.md` | 追加"第十节 质量门禁重做与测试巨石治理"（新指标、里程碑、tests 覆盖、旧→新对照、复现、基线纪律） |
| `crates/features/media/tests/g04.rs` → `g04/main.rs` + 6 子模块 | 拆分（2199 → 7 文件，最大 559） |
| `crates/platform/tests/account_surfaces.rs` → `account_surfaces/main.rs` + 5 子模块 | 拆分（1789 → 6 文件，最大 552） |
| `crates/platform/tests/g05_content.rs` → `g05_content/main.rs` + 4 子模块 | 拆分（1575 → 5 文件，最大 553） |
| `crates/platform/tests/wallet.rs` → `wallet/main.rs` + 4 子模块 | 拆分（1343 → 5 文件，最大 520） |

未改动：`scripts/count_unwraps.py`、`docs/bench/quality-baseline.json`、`ci/jobs/workflows/**` 与 compose
（`ci/jobs/compose.py --check --check-live` 此前已一致，本次无需改 CI；CI audit job 已跑 `quality-gate.py --diff --slack 5`、
dep_graph_guard、count_unwraps，门禁升级向后兼容）。

## 7. 硬约束遵守自查

1. **只动允许路径**：`git status --porcelain` 过滤后仅上述文件；未触碰 `crates/*/src/**`（生产源码由并行代理处理）。
2. **不删断言 / 不加 `#[allow]`**：断言 710 → 710、测试 81 → 81；仅 3 处 `#[path]`（模块路径属性，非 allow）。
3. **不引第三方 Python 依赖**：探针与门禁仅用标准库（`json/subprocess/pathlib/datetime/tempfile/shutil` 等）。
4. **禁止写操作型 git 命令**：全程仅用只读 `git status`；未执行 checkout/restore/stash/reset/clean/commit/push。
5. **未运行 `quality-gate.py --update`**：基线 JSON 未改；`--update` 自洽性通过 import 方式调用
   `build_baseline_snapshot`/`net_metric_value`/`evaluate_milestones`/`evaluate_test_file_sizes` 等函数自测验证（未写盘）。
6. **未靠放宽阈值/扩 allowlist/删指标通过**：800/1200 硬线与 +50 增长容差不变；`test_file_size` 为空；指标只增不删。

## 8. 遗留与后续（如实说明）

- **全量门禁当前 exit 1（dup 净值 4→10）**：并行生产拆分的瞬时 churn，探针不扫测试、与本次改动无关；
  按红线未手改基线/未豁免/未 `--update`。建议汇总阶段待生产拆分落地、`python3 scripts/quality-gate.py` 稳定后统一 `--update`，
  届时新指标基线、全量 `file_lines`/`test_file_lines`、`cognitive_hot_keys` 名单差一并生效。
- **新指标在 `--update` 前显示"新"并跳过 ratchet**：这是迁移容错设计（避免存量被误判为新增），不是漏检；
  里程碑在 M1 到期前也只做 ratchet。
- **拆前 cargo 计数未单独实跑**：为避免与 4 个并行代理争抢同一 target 锁，拆前测试数采用原始备份文件的静态计数
  （与拆后 cargo 计数同口径正则）；拆后 4 个 target 已实跑全绿，合计 81 ≥ 拆前 81。
- 范围外仍有 8 个测试文件 >800 行（如 `crates/platform/tests/communities.rs` 1197、`crates/admin/tests/d3_rbac_mfa.rs` 979 等），
  已被新门禁的 `test_files_over_800_count` 与 M1=8 目标覆盖，留待后续批次拆分。

---

## 9. 追加收口（2026-12-03 晚）：`dup_windows` 逐个定位与样板口径修正

> 本节为 dup 指标的**最新结论**，覆盖第 4.2 节与第 8 节中修正前的 13/10 数字。

并行生产拆分落盘后，对全量门禁唯一红灯 `dup_windows` 净值 4→10（原始 13 − 豁免 3）逐窗口取命中行定性。**10 个净窗口并非主要是导入样板**：3 个导入前导样板（口径缺陷，已修）、2 个签名/结构声明镜像、5 个真实逻辑重复（如实上报，未靠改探针掩盖）。

### 9.1 口径修正（只修导入块误判）

`docs/bench/quality_probe.py` 新增 `is_boilerplate_window()`：哈希前剔除 `use`/`pub use`/`mod`/`pub mod`/`extern crate`/`//!`/`//`/块注释/空行；剔除后为空、或仅剩一个声明开头部（如 `impl MediaService {`）判为模块前导样板，不计重复。**含可执行语句/表达式（let、调用、SQL、字段映射、闭包）的窗口一律保留**；函数签名/结构体字段镜像也保留交人工判断。口径已写入 `quality-gate.py --explain` 与审计文档 10.9 节。

### 9.2 修正前 10 个净窗口分类（原始 13 − 豁免 3）

| 原# | 文件 A:行 ↔ 文件 B:行 | 性质 | 修正后 |
|---|---|---|---|
| 1 | `client-native/src/store.rs:292` ↔ `client-web/src/idb.rs:456` | 签名镜像：两后端 `Store::events_after` 签名（无函数体） | 保留（新#1） |
| 2 | `client-web/src/wire.rs:231` ↔ `core/src/types.rs:62` | **真实逻辑重复**：自定义 `deserialize` 函数体逐字相同 | 保留（新#2），上报 |
| 3 | `commerce/settlement/refund.rs:358` ↔ `commerce/settlement/topup.rs:162` | 结构声明镜像：`RawRefund`/`RawTopup` 6 字段相同 | 保留（新#3） |
| 4 | `commerce/settlement/refund.rs:371` ↔ `topup.rs:175` | **真实逻辑重复**：Row→struct `r.get(3..8)` 映射 | 保留（新#4），上报 |
| 5 | `commerce/settlement/refund.rs:372` ↔ `topup.rs:176` | **真实逻辑重复（#4 滑动窗口）** | 保留（新#5），上报 |
| 6 | `media/backup/cache.rs:13` ↔ `container.rs:13` | 导入前导样板（6 行 use + `impl` 头） | **剔除** |
| 7 | `media/backup/cache.rs:13` ↔ `export.rs:14` | 导入前导样板 | **剔除** |
| 8 | `media/backup/cache.rs:13` ↔ `import.rs:15` | 导入前导样板 | **剔除** |
| 12 | `admin/src/http/session.rs:68` ↔ `platform/src/domain/users.rs:40` | **真实逻辑重复**：ConnectInfo SocketAddr 提取片段 | 保留（新#9），上报 |
| 13 | `features/relations/src/friend.rs:158` ↔ `platform/src/domain/repo/relations.rs:205` | **真实逻辑重复**：`are_friends` COUNT SQL+闭包 | 保留（新#10），上报 |

另有 3 个原始窗口为 allowlist 已登记的 identity/relations 错误枚举镜像（`identity/src/lib.rs:64-66` ↔ `relations/src/lib.rs:58-60`），净值扣减。

### 9.3 修正后数字与门禁状态

- 探针原始 `dup_windows`：13 → **10**；门禁净值：10 − allowlist 3 = **7**（旧基线净值 4，ratchet 报 `4 → 7（+3）`，全量退出码 1）。
- 剩余 7 个净窗口 = 5 个真实逻辑重复（新#2/#4/#5/#9/#10）+ 2 个声明镜像（新#1/#3）；两守卫仍通过，M1 未到期。
- 5 个真实逻辑重复（4 处，#4/#5 同块）需组织者决策抽取共享或回退拆分：
  1. `client-web/src/wire.rs:230` ↔ `core/src/types.rs:61`（`deserialize`）；
  2. `commerce/settlement/refund.rs:354-375` ↔ `topup.rs:158-178`（结算行结构 + Row 映射）；
  3. `admin/src/http/session.rs:63` ↔ `platform/src/domain/users.rs:35`（ConnectInfo 提取）；
  4. `features/relations/src/friend.rs:156` ↔ `platform/src/domain/repo/relations.rs:199`（`are_friends`）。

### 9.4 基线写盘建议（汇总阶段 `--update`，本轮未写盘）

- 当前口径直接快照：`dup_windows` 期望净值 **7**（原始 10 − 豁免 3）；旧基线 4 为旧口径产物，不可直接比较。
- 先处置 5 个真实逻辑窗口后：原始 5（3 豁免 + #1/#3），净值 **2**；连声明镜像也消除则 **0**。
- M1（2026-12-10）dup 目标净值 4：即使先冻结到 7，到期前仍需降到 ≤4。
- `--update` 自洽性已只读自测（净值快照、里程碑、体量 ratchet 分支），未真正写盘。
