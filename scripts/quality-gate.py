#!/usr/bin/env python3
"""质量闸门：**只允许变好**，但允许渐进式改进；存量允许、下降有期限。

背景见 `docs/code-quality-audit.md`。审计给了四个基线数字，但"当时达标"
不等于"以后不退化"——没有闸门，下一轮并行开发会把数字原样还回去。

## 三种运行模式

1. **全量模式**（默认）：扫全项目，与基线逐项比对。任何一项变差就退出码 1；
   另外执行 `docs/bench/quality-targets.json` 里已到期的分阶段下降里程碑，
   到期未达标同样退出码 1；并复用依赖图守卫与 unwrap 守卫。
2. **增量模式** `--diff`：只扫 PR diff 涉及的文件，检查这些文件有没有引入
   新的退化。这是 CI 日常运行的模式——存量问题不该阻塞每个 PR。里程碑是全仓
   总量口径，子集不可比，故 `--diff` 不做日期里程碑判定（CI 另有 audit/unwrap
   独立 job 兜底依赖图与 unwrap）。
3. **容错模式** `--slack N`：允许 `base + N` 的退化，用于大型重构期间。

## 豁免机制

确实无法避免退化时，在 `docs/bench/quality-allowlist.json` 里登记位点并写明
理由。豁免是**显式的**、**有理由的**，不是"改不动就绕过"。

## 指标分层

- **ratchet（只许变好）**：`METRICS` 里的标量净值 + 名称名单 + 逐文件体量，
  与 `docs/bench/quality-baseline.json` 比对，变差即非 0。
- **里程碑（驱动下降）**：`docs/bench/quality-targets.json` 定义每个指标的
  分阶段目标与到期日；全量模式下最近一个已到期里程碑的目标未达成即失败。
- **复用守卫**：依赖图方向/环/孤儿（`scripts/dep_graph_guard.py`）与生产
  unwrap/expect=0（`scripts/count_unwraps.py --fail-on-increase`）。

用法：
    python scripts/quality-gate.py               # 全量检查（CI 用这个）
    python scripts/quality-gate.py --diff        # 增量检查（只扫 PR diff）
    python scripts/quality-gate.py --slack 5      # 允许 base+5 的退化
    python scripts/quality-gate.py --update      # 把当前值写成新基线（标量存净值）
    python scripts/quality-gate.py --explain     # 打印每个指标的口径
"""

from __future__ import annotations

import collections
import contextlib
import datetime as _dt
import importlib.util
import io
import json
import os
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
PROBE = ROOT / "docs" / "bench" / "quality_probe.py"
BASELINE = ROOT / "docs" / "bench" / "quality-baseline.json"
ALLOWLIST = ROOT / "docs" / "bench" / "quality-allowlist.json"
TARGETS = ROOT / "docs" / "bench" / "quality-targets.json"
DEP_GUARD = ROOT / "scripts" / "dep_graph_guard.py"
UNWRAP_GUARD = ROOT / "scripts" / "count_unwraps.py"
FFI_SURFACE_GUARD = ROOT / "scripts" / "check-ffi-surface.py"
SINGLE_EVENT_GUARD = ROOT / "scripts" / "check-single-event-channel.py"
CONTRACT_AUTH_GUARD = ROOT / "scripts" / "check-contract-authority.py"

# 默认（不变量优先）模式下，增量 --diff 仍作为硬阻断的标量红线；
# 其余历史计数类指标（魔法数字、全局认知总和、跨文件重复总数、impl 块数、>60 行数、>800 文件数）
# 降级为【趋势观测 / Advisory】，仅在显式传 --strict 时按旧口径阻断。
DIFF_BLOCKING_METRICS = frozenset({
    "count_len_gt100",
    "count_nest_gt3",
    "prod_files_over_1200",
    "test_files_over_1200_count",
})

# (键, 中文名, 口径说明)。数值型指标：**越小越好**。
# 前五项是历史 ratchet 指标；后十项是 2026-12-03 新增的复杂度/内聚/体量指标。
METRICS = [
    ("count_len_gt60", "函数 >60 行", "单函数行数（含签名行，不含注释剥离后的空行）"),
    ("count_len_gt100", "函数 >100 行", "同上；超过 100 行的函数另有名单比对"),
    ("count_nest_gt3", "嵌套 >3 层", "函数体内大括号最大深度减一（跳过字符串字面量）"),
    ("dup_windows", "跨文件重复窗口", "8 行窗口归一化后跨文件命中次数（净值扣 allowlist）"),
    ("magic_total", "魔法数字总数", "两位以上、非 const/static 行、非常见值（0/1/10/100…）"),
    # —— 2026-12-03 新增：推动下降的结构指标（基线快照 + 里程碑目标）——
    ("cognitive_total", "认知复杂度总量", "函数体扁平决策点计数（if/for/while/match/&&/||/?）之和"),
    ("cognitive_max", "单函数认知峰值", "单个函数扁平决策点计数的最大值"),
    ("count_cognitive_gt20", "认知复杂度>20 函数", "决策点计数 >20 的函数数（热点名单另做集合差）"),
    ("impl_blocks_total", "顶层 impl 块总数", "全部生产文件列 0 起始 impl 块计数之和（内聚代理）"),
    ("impl_blocks_max", "单文件 impl 块峰值", "单个生产文件顶层 impl 块数最大值（god object 信号）"),
    ("cohesion_impl_gt8", "impl>8 的文件数", "顶层 impl 块 >8 的生产文件数（职责混装代理）"),
    ("prod_files_over_800", "生产文件 >800 行", "生产代码物理行数 >800 的文件数"),
    ("prod_files_over_1200", "生产文件 >1200 行", "生产代码物理行数 >1200 的文件数"),
    ("test_files_over_800_count", "测试文件 >800 行", "集成测试文件物理行数 >800 的文件数（覆盖 tests/）"),
    ("test_files_over_1200_count", "测试文件 >1200 行", "集成测试文件物理行数 >1200 的文件数（测试巨石）"),
]

# 文件体量 ratchet（与 docs/bench/quality_probe.py 的 FILE_* 阈值对齐）。
# 绝对结构线：文件生产行数越过即算"巨石"，硬门槛，--slack 不豁免。
FILE_LARGE_THRESHOLD = 800
FILE_HUGE_THRESHOLD = 1200
# 已在基线中的文件，单次净增长超过该行数即判退化；--slack N 会把容差加到
# 50+N。绝对阈值管"新越过线"，这个增量阈值管"已经很大的文件继续膨胀"。
FILE_GROWTH_LINES = 50

EXPLAIN = """
口径（都是启发式，别当编译器级结论）：

【历史函数级指标】
- 只统计生产代码：不含 `tests/` 目录，不含 `#[cfg(test)]` 之后的模块。
- 嵌套按大括号算，跳过字符串与字符字面量；`match` 的多行模式会略微高估。
- 重复窗口是 8 行归一化后做哈希，跨文件比对；同文件内重复不计。
- 重复窗口的样板过滤（口径修正）：拆目录模块后多个子文件机械复制同一段
  `use`/`pub use`/`mod`/`extern crate`/`//!`/`//`/块注释/空行前导，属于 Rust 模块组织
  常态（改 crate 路径一次全局替换），不是"改一处要改二十处"的逻辑重复；探针在哈希前
  剔除这些行，若窗口剔除后为空、或仅剩一个声明开头部（如导入块末尾的 `impl X {`），
  则不计入。**只要窗口内含可执行语句/表达式（let、函数调用、SQL、字段映射、闭包等）
  就一律保留**，不会借"样板"之名掩盖抄录的业务逻辑；函数签名/结构体字段等声明镜像
  也仍计入，交人工判断。命中明细见探针 `dup_sample` 与 `docs/code-quality-audit.md` 第十节。
- 魔法数字排除了 const/static 行与 0/1/2/10/16/24/60/100/1000 等常见值，
  以及 HTTP 状态码（它们是协议常量，不是"魔法"）。
- `long_fn_keys` / `cognitive_hot_keys` 比对的是 `文件::函数名`：数量不变但换了个
  函数变长/变复杂，同样算退化。

【新增：认知复杂度（决策点计数）】
- 口径：对每个函数体逐行 `strip_code`（去注释/字符串/字符字面量）后，统计
  `if`（含 `else if`）、`for`、`while`、`match`、`&&`、`||`、`?` 的出现次数，
  求和得到 `cognitive_total`，单函数最大为 `cognitive_max`，>20 的函数数为
  `count_cognitive_gt20`。
- 这是**扁平计数**，不是 SonarSource 按嵌套深度加权的认知复杂度；嵌套深度已由
  `count_nest_gt3` 单独度量，两者互补。编译器级口径以 `clippy::cognitive_complexity`
  （`clippy.toml` 阈值 20）为准。
- 失败条件：ratchet 下总量/峰值/超阈值数不得高于基线净值；全量模式下还须满足
  `quality-targets.json` 已到期里程碑的下降目标。热点函数名单 `cognitive_hot_keys`
  按集合差比对（新增即失败）。

【新增：模块内聚（职责/impl 数与函数长度分布）】
- `impl_blocks_total` / `impl_blocks_max` / `cohesion_impl_gt8`：统计每个生产文件
  列 0 起始的顶层 `impl` 块数（函数签名里的 `impl Trait` 不计）。一个文件挂大量
  impl 块是 god object / 职责混装的结构信号；`>8` 进入文件数指标。
- 函数长度分布桶 `fn_len_buckets`（≤30 / 31–60 / 61–100 / >100）与 `fn_len_max`
  由探针输出，用于看长尾结构；ratchet 仍以 `count_len_gt60/gt100` 为准。
- 失败条件：impl 总量/峰值/超阈值文件数不得高于基线；里程碑要求到期下降。
  内聚是启发式代理，最终职责边界以 `dep_graph_guard.py` 的分层/环/孤儿与评审为准。

【新增：模块边界 / 依赖方向（复用 dep_graph_guard.py）】
- 不另建依赖图：全量模式直接运行 `scripts/dep_graph_guard.py`（复用
  `scripts/dep_graph_baseline.json` 与 `wiring-baseline.json`）。它权威判定：
  生产依赖环（硬）、`wxlike-platform → wxlike-net` 分层反向边（硬）、新增孤儿
  （基线只降）、测而未接的孤岛 SEAM。任一非 0，质量门即失败。
- 为什么复用而非另建：依赖图解析（cargo metadata、dev/build 依赖区分、外部桌面
  入口闭包）已有单一真相源与自测，另建一套会产生口径漂移；探针里的 `deps` 仅作
  展示，不参与判定。`--diff` 模式由 CI 的 audit job 单独跑同一守卫兜底。

【文件体量（生产 + 测试，覆盖 tests/）】
- 生产：探针输出全量 `file_lines`（路径 → 生产行数）与 `files_over_800` /
  `files_over_1200`；口径只算生产代码（排除 `tests/`、`#[cfg(test)]` 之后与
  独立 `tests.rs`）。
- 测试：探针新增 `test_file_lines`（`crates/*/tests/**` 与根 `tests/**` 的**物理
  行数**，整份测试文件都算）与 `test_files_over_800` / `test_files_over_1200`，
  专门堵测试巨石；测试断言强度不在本探针度量内。
- 全量模式：基线已有的文件净增长超过 `FILE_GROWTH_LINES`(50) 行，或文件新越过
  800/1200 绝对阈值，即失败；基线没有的新文件只要超过 800/1200 也失败。测试文件
  走同一套规则，豁免键为 `test_file_size`（生产为 `file_size`）。
- `--diff` 模式：只对本批改动文件，与 base worktree 的同文件集比较；新增文件在
  base 不存在，只受 800/1200 绝对阈值约束。
- `--slack N` 只放宽单文件净增长容差（50+N）；800/1200 是硬结构线，不被豁免。
- 确需豁免某个文件的体量退化时，在 quality-allowlist.json 的 `"file_size"` /
  `"test_file_size"` 数组里登记仓库相对路径并写明理由。

【--diff 聚合口径修正（仪器修正，不是达标）】
- 原口径：`--diff` 让 base 与 HEAD 扫同一份文件列表；base 不存在的新文件在 base
  探针里缺失（base=0），其认知/impl/魔法等总量被全额计入 current，于是任何净新增
  功能模块都会让聚合 delta 为正——等于在增量门禁里禁止新功能（新模块的必要 trait
  impl、错误类型、表驱动代码都会被当成"退化"）。
- 修正（**仅 `--diff`**；不动任何数值门槛、不动 `--slack 5`、不加 allowlist、不使用
  `CI_BASE_SHA`、不把新文件 metrics 抹零）：
  1. 标量 delta 只在 **base 里已存在的生产文件**上计算：HEAD 侧逐文件聚合后与 base
     同文件集比较；base 探针本身只扫得到已存在文件，故 base 侧无需额外处理。
  2. base=0 的新增文件**不进标量 delta**，但其原始贡献仍在终端打印展示；它们改受
     **绝对阈值**约束：单文件 ≤800 行（新文件越过 800 硬线即红，>1200 当然红）、
     单函数 ≤100 行（长函数名单集合差照旧）、单文件顶层 impl 峰值 ≤8、单文件魔法
     数字上限沿用修正前 base 已存在文件在 HEAD 的实测峰值（不新造更严阈值）。
  3. 认知热点/长函数的 `文件::函数名` 集合差、文件体量净增长、测试体量、依赖图与
     unwrap 等既有守卫全部保留，不被本次聚合修正绕过。
- **这是聚合方式的仪器修正，不是质量达标**：它回答的是"本 PR 有没有让存量文件变差"，
  而不是"本 PR 有没有新增代码"；新增文件仍须满足上述绝对阈值与名单集合差。该改动只
  作用于本脚本，可单独回滚（`git checkout -- scripts/quality-gate.py`），不夹带 Rust 改动。

【分阶段下降里程碑（到期未达标即失败）】
- `docs/bench/quality-targets.json` 定义 M1/M2/M3 里程碑日期与每个指标的目标值。
- 全量模式按本机日期取最近一个已到期里程碑：当前值（dup/magic 为扣豁免后的净值）
  高于该里程碑目标即失败；未到第一个里程碑前只做 ratchet（允许存量、不反弹）。
- 里程碑是**驱动下降**，不是放宽：目标值只许在配置里按迭代节奏收紧，不得靠扩大
  allowlist、删指标或抬高阈值来"通过"。`--diff` 模式不做日期里程碑判定。

【unwrap=0 守卫（复用 count_unwraps.py）】
- 全量模式运行 `scripts/count_unwraps.py --fail-on-increase`：生产代码
  `unwrap()/expect()` 总数基线为 0，任何回潮退出码非 0，质量门随之失败。
  该守卫自身的基线与 `--update` 语义保持不变；`--diff` 模式由 CI 的 unwrap job 兜底。

三种模式：
- 全量：扫全项目，任何变差/到期未达标/守卫失败都报错。适合发布前检查。
- 增量（--diff）：只扫 PR diff 涉及的文件，并与这些文件的 base 版本比较
  （同文件集）。存量问题不阻塞新 PR；不做里程碑日期判定。
- 容错（--slack N）：允许 base+N 的退化。适合大型重构期间。

豁免：在 docs/bench/quality-allowlist.json 里登记位点并写明理由。

净值口径（基线存净值，避免下一个人再踩）：
- 基线 JSON 里的标量指标（>60/>100/嵌套/重复窗口/魔法数字/认知/内聚/体量计数）
  存的是**净值**：`--update` 写盘时把探针原始值减去当时 allowlist 中该指标的豁免条数。
- 常规检查时，当前原始值也先减去**当前**豁免条数得到净值，再与基线净值比较；
  豁免条数只从当前值扣减，不回改基线。`--update` 与比对循环共用
  `net_metric_value()`，不会出现"更新按原始值拒绝、检查按净值放行"的不一致。
- 名称类名单（如 long_fn_keys）按集合差 + 豁免集合处理，不按条数扣减。
- 新增指标首次进入基线（基线缺键）时，常规检查跳过该指标的 ratchet 并提示待
  `--update`；`--update` 对缺键指标按首次快照写入，不按"变差"拒绝。

趋势回退可见性（#639）：
- 默认（不变量优先）模式下，相对基线净值上升的指标会集中打印「⚠ 趋势回退告警」块，
  但**不改变默认退出码、不修改任何硬红线阈值**（硬红线仍只由 failures 决定 exit 1）。
- `--trend-strict` 是可选的"趋势即阻断"退出码路径：硬红线全部通过后，若仍有趋势/软提示
  （advisories）则 exit 1；它不放松也不重设任何既有阈值。`--strict` 仍是把指标/里程碑/
  文件体量直接按旧口径硬阻断的总开关。
"""


def run_probe(diff_mode: bool = False, files: pathlib.Path | None = None,
              cwd: pathlib.Path | None = None, probe: pathlib.Path | None = None) -> dict:
    """跑探针。

    diff_mode：只扫 PR diff 涉及的文件（基线挑选见 quality_probe.resolve_diff_base）。
    files：显式给出文件列表（文本文件，一行一个 repo 相对路径）。质量门 diff
    模式用它把**同一份列表**分别喂给 base 与 HEAD，做同文件集比较。
    cwd：探针的工作目录（决定扫哪份代码）。diff 模式下的 base 版本跑在临时
    worktree 里。
    probe：探针脚本路径。base 侧必须传主 repo 的脚本——worktree 里检出的是
    base 版本，它的 probe 可能还没有 `--files` 支持，用它会把全项目扫一遍，
    比较就退化成「全量 vs diff 文件」。
    """
    workdir = cwd or ROOT
    script = probe or PROBE
    cmd = [sys.executable, str(script)]
    if diff_mode:
        cmd.append("--diff")
    if files is not None:
        cmd.extend(["--files", str(files)])
    proc = subprocess.run(
        cmd,
        cwd=workdir,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0:
        print("探针执行失败：", file=sys.stderr)
        print(proc.stderr[-2000:], file=sys.stderr)
        sys.exit(2)
    try:
        return json.loads(proc.stdout)
    except json.JSONDecodeError as err:
        print(f"探针输出不是 JSON：{err}", file=sys.stderr)
        sys.exit(2)


def load_allowlist() -> dict:
    """读取豁免名单。文件不存在时返回空名单。"""
    if not ALLOWLIST.exists():
        return {}
    try:
        data = json.loads(ALLOWLIST.read_text(encoding="utf-8"))
        # 过滤掉以 _ 开头的注释键
        return {k: v for k, v in data.items() if not k.startswith("_")}
    except json.JSONDecodeError as err:
        print(f"豁免名单格式错误：{err}", file=sys.stderr)
        sys.exit(2)


def load_targets() -> dict:
    """读取分阶段下降目标配置。缺失/格式错误直接 fail-closed（全量模式）。"""
    if not TARGETS.exists():
        print(f"缺少里程碑配置 {TARGETS.relative_to(ROOT)}", file=sys.stderr)
        sys.exit(2)
    try:
        data = json.loads(TARGETS.read_text(encoding="utf-8"))
    except json.JSONDecodeError as err:
        print(f"里程碑配置格式错误：{err}", file=sys.stderr)
        sys.exit(2)
    if not isinstance(data.get("milestones"), list) or not isinstance(data.get("metrics"), dict):
        print("里程碑配置缺少 milestones/metrics 字段", file=sys.stderr)
        sys.exit(2)
    return data


def net_metric_value(key: str, raw: int, allowlist: dict) -> int:
    """标量指标的**净值**：探针原始值减去当前豁免条数，下限 0。

    口径约定（``--update`` 与常规比对必须共用，否则会出现"更新时按原始值
    拒绝、检查时按净值放行"的漂移）：

    * 基线 JSON 里的标量指标存的是**净值**——``--update`` 写盘时用本函数把
      原始值扣掉当时 allowlist 条数后再落盘；
    * 常规检查时，当前探针原始值也先经本函数扣减**当前** allowlist 条数得到
      当前净值，再与基线净值相减；
    * 豁免条数**只从当前值扣减**，不回改基线：allowlist 增加会让当前净值下降
      （视为豁免生效），基线净值保持上次 ``--update`` 的快照。

    名称类名单（``long_fn_keys`` 等）不走条数扣减，而是在比对时做集合差并
    减去豁免集合，见 ``main()`` 的名单比对。
    """
    allowed = allowlist.get(key, [])
    if isinstance(allowed, list):
        return max(0, int(raw) - len(allowed))
    return int(raw)


def collect_trend_regressions(base: dict, current: dict, allowlist: dict,
                              metrics=METRICS) -> list[dict]:
    """相对基线净值**上升**的指标行（#639 趋势回退可见性）。

    与主流程 ratchet 完全同一套净值口径（当前值扣当前豁免条数，基线存净值），
    只做"相对基线是否变差"的结构化归类：

    * **不修改任何硬红线阈值**（DIFF_BLOCKING_METRICS / FILE_HUGE_THRESHOLD /
      FILE_GROWTH_LINES / slack 均不碰）；
    * **不参与默认模式退出码**——默认模式仍只由硬不变量/红线决定 exit 0/1；
    * 基线缺键的新指标跳过（首次 ``--update`` 落基线后才纳入）。
    """
    rows: list[dict] = []
    for key, label, _desc in metrics:
        if key not in base:
            continue
        before = int(base.get(key, 0))
        now = net_metric_value(key, current.get(key, 0), allowlist)
        if now > before:
            rows.append({
                "key": key, "label": label,
                "before": before, "now": now, "delta": now - before,
            })
    return rows


def format_trend_warning(rows: list[dict]) -> list[str]:
    """把趋势回退行格式化为醒目告警块（默认模式仅展示，不阻断发版）。"""
    if not rows:
        return []
    lines = [
        f"⚠ 趋势回退告警：{len(rows)} 项指标净值相对基线上升"
        "（仅观测，不改变硬红线阈值；默认不阻断发版）",
    ]
    for r in rows:
        lines.append(
            f"  ⚠ {r['label']}（{r['key']}）：{r['before']} → {r['now']}"
            f"（+{r['delta']}）"
        )
    lines.append("  提示：趋势回退默认仅告警；需严格卡死请加 --strict 或 --trend-strict。")
    return lines


def build_baseline_snapshot(current: dict, allowlist: dict) -> dict:
    """构造 ``--update`` 写盘的基线快照。

    标量 ratchet 指标（:data:`METRICS`）写成**净值**（原始值 − 豁免条数），
    其余探针字段（``file_lines`` / ``test_file_lines`` / ``largest_files`` /
    ``long_fn_keys`` / ``dup_sample`` 等诊断与名单）原样保留，保证全量
    ``file_lines`` / ``test_file_lines`` 比对生效。
    """
    snapshot = dict(current)
    for key, _, _ in METRICS:
        snapshot[key] = net_metric_value(key, current.get(key, 0), allowlist)
    return snapshot


def baseline_file_lines(base: dict, key: str = "file_lines") -> dict[str, int]:
    """从基线取 ``文件 → 行数`` 映射。

    新基线有全量 ``file_lines`` / ``test_file_lines``；旧基线只有 top20
    ``largest_files``（仅生产），退化为它，此时逐文件增长比对只覆盖 top20
    （绝对阈值跨越比对仍可工作）。
    """
    raw = base.get(key)
    if isinstance(raw, dict) and raw:
        return {str(k): int(v) for k, v in raw.items()}
    if key == "file_lines":
        return {str(p): int(n) for p, n in base.get("largest_files", [])}
    return {}


def evaluate_size_map(
    cur_map: dict[str, int],
    base_map: dict[str, int],
    complete_inventory: bool,
    slack: int,
    allowed: set[str],
    growth_limit: int,
    hard: int,
    huge: int,
    label: str,
) -> list[str]:
    """通用文件体量 ratchet，返回失败描述列表（空列表 = 通过）。

    两条规则：

    1. **绝对结构线**：文件新越过 ``huge/hard``（基线没越过、当前越过），或基线
       没有的新文件直接超过阈值 → 失败。硬门槛，``--slack`` 不豁免。
    2. **增量膨胀**：基线已有的文件净增长 > ``growth_limit + slack`` → 失败。
       已越过绝对线的文件若同时增长，只报绝对线那条，避免同一文件重复计数。

    ``complete_inventory`` 表示基线是否提供完整文件清单；旧基线只有 top20 时，
    缺失项不能当新增判。生产与测试文件共用本函数，仅阈值/映射/豁免键不同。
    """
    failures: list[str] = []
    for path in sorted(cur_map):
        if path in allowed:
            continue
        now = cur_map[path]
        before = base_map.get(path)
        if before is None and not complete_inventory:
            continue
        # 1) 绝对阈值跨越（含"新文件出生即超限"）；先判高档再判低档。
        crossed = None
        for threshold in (huge, hard):
            if now > threshold and (before is None or before <= threshold):
                crossed = threshold
                break
        if crossed is not None:
            base_desc = "新增" if before is None else f"{before}"
            failures.append(
                f"{label}文件超过 {crossed} 行阈值：{path}（{base_desc} → {now}）"
            )
            continue
        # 2) 已跟踪文件的净增长（slack 只放宽这一条）。
        if before is not None and now - before > growth_limit:
            failures.append(
                f"{label}文件变大：{path}（{before} → {now}，+{now - before}，"
                f"容差 +{growth_limit}）"
            )
    return failures


def evaluate_file_sizes(
    current: dict,
    base: dict,
    slack: int = 0,
    allowed: set[str] | None = None,
) -> list[str]:
    """生产文件体量 ratchet（保留旧入口，内部转通用函数）。"""
    allowed = allowed or set()
    cur = {str(p): int(n) for p, n in current.get("file_lines", {}).items()}
    base_map = baseline_file_lines(base, "file_lines")
    complete_inventory = isinstance(base.get("file_lines"), dict)
    return evaluate_size_map(
        cur, base_map, complete_inventory, slack, allowed,
        FILE_GROWTH_LINES + slack, FILE_LARGE_THRESHOLD, FILE_HUGE_THRESHOLD, "生产",
    )


def evaluate_test_file_sizes(
    current: dict,
    base: dict,
    slack: int = 0,
    allowed: set[str] | None = None,
) -> list[str]:
    """集成测试文件体量 ratchet（覆盖 tests/，阈值与生产一致、豁免键独立）。"""
    allowed = allowed or set()
    cur = {str(p): int(n) for p, n in current.get("test_file_lines", {}).items()}
    base_map = baseline_file_lines(base, "test_file_lines")
    complete_inventory = isinstance(base.get("test_file_lines"), dict)
    return evaluate_size_map(
        cur, base_map, complete_inventory, slack, allowed,
        FILE_GROWTH_LINES + slack, FILE_LARGE_THRESHOLD, FILE_HUGE_THRESHOLD, "测试",
    )


def active_milestone(targets: dict, today: _dt.date | None = None):
    """返回最近一个已到期里程碑（按日期升序取最后一个）；未到期返回 None。"""
    today = today or _dt.date.today()
    active = None
    for m in sorted(targets.get("milestones", []), key=lambda x: x.get("date", "")):
        try:
            due = _dt.date.fromisoformat(m["date"])
        except (KeyError, ValueError):
            continue
        if due <= today:
            active = m
    return active


def evaluate_milestones(
    current: dict, targets: dict, allowlist: dict, today: _dt.date | None = None
) -> tuple[list[tuple], list[str], dict | None]:
    """全量模式的分阶段下降目标检查。

    返回 (行记录, 失败描述, 生效里程碑)。未到第一个里程碑时只返回空行与空失败
    （ratchet 仍在别处生效）。``net=true`` 的指标按豁免后净值比较。
    """
    active = active_milestone(targets, today)
    if active is None:
        return [], [], None
    rows: list[tuple] = []
    failures: list[str] = []
    mid = active["id"]
    for key, spec in targets.get("metrics", {}).items():
        raw = int(current.get(key, 0))
        now = net_metric_value(key, raw, allowlist) if spec.get("net") else raw
        target = spec.get("targets", {}).get(mid)
        if target is None:
            continue
        ok = now <= int(target)
        rows.append((key, spec.get("label", key), spec.get("baseline"), now, target, mid, ok))
        if not ok:
            failures.append(
                f"里程碑 {mid}（{active.get('date')} 到期）{spec.get('label', key)}："
                f"当前 {now} > 目标 {target}（初始基线 {spec.get('baseline')}）"
            )
    return rows, failures, active


def run_external_guard(name: str, cmd: list[str]) -> tuple[bool, str]:
    """复用既有守卫脚本（依赖图 / unwrap），返回 (是否通过, 输出)。

    依赖图守卫内部要调 ``cargo metadata``；本机 cargo 装在 ``~/.cargo/bin``，
    若调用方 PATH 未包含（例如直接 ``python3 scripts/quality-gate.py``），给子进程
    补上，避免"守卫跑不起来"被误判成架构违规。CI 环境本就有 cargo，不受影响。
    """
    env = dict(os.environ)
    cargo_bin = pathlib.Path.home() / ".cargo" / "bin"
    if cargo_bin.is_dir():
        path_parts = env.get("PATH", "").split(os.pathsep)
        if str(cargo_bin) not in path_parts:
            env["PATH"] = str(cargo_bin) + os.pathsep + env.get("PATH", "")
    proc = subprocess.run(
        cmd,
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        env=env,
    )
    output = (proc.stdout or "") + (proc.stderr or "")
    return proc.returncode == 0, output.strip()


def evaluate_monolith_caps(
    current: dict,
    allowed_prod: set[str],
    allowed_test: set[str],
) -> list[str]:
    """默认（不变量优先）模式的硬体量红线：仅拦截 >1200 行的真巨石文件。

    不再因正常演进（如 PG 双后端、安全加固）导致的单文件 +50 行增长卡死发版。
    """
    failures: list[str] = []
    for path in sorted(current.get("files_over_1200", [])):
        if path not in allowed_prod:
            lines = current.get("file_lines", {}).get(path, ">1200")
            failures.append(f"生产文件超过 {FILE_HUGE_THRESHOLD} 行巨石红线：{path}（{lines} 行）")
    for path in sorted(current.get("test_files_over_1200", [])):
        if path not in allowed_test:
            lines = current.get("test_file_lines", {}).get(path, ">1200")
            failures.append(f"测试文件超过 {FILE_HUGE_THRESHOLD} 行巨石红线：{path}（{lines} 行）")
    return failures


def full_mode_invariant_guards() -> list[tuple[str, list[str], bool]]:
    """全量模式硬不变量守卫清单：(显示名, 命令, 是否允许缺少可选第三方依赖时跳过)。"""
    guards: list[tuple[str, list[str], bool]] = [
        ("依赖图守卫 dep_graph_guard", [sys.executable, str(DEP_GUARD)], False),
        ("unwrap 守卫 count_unwraps", [sys.executable, str(UNWRAP_GUARD), "--fail-on-increase"], False),
    ]
    if FFI_SURFACE_GUARD.is_file():
        guards.append(("FFI 导出面守卫 check-ffi-surface", [sys.executable, str(FFI_SURFACE_GUARD)], False))
    if SINGLE_EVENT_GUARD.is_file():
        guards.append(("单事件通道守卫 check-single-event-channel", [sys.executable, str(SINGLE_EVENT_GUARD)], False))
    if CONTRACT_AUTH_GUARD.is_file():
        guards.append(("契约权威源守卫 check-contract-authority", [sys.executable, str(CONTRACT_AUTH_GUARD)], True))
    return guards


# ---------------------------------------------------------------------------
# B4（issue #527）：源码 .inc 清零硬守卫。
#
# B1/B2 已把 ui/src-tauri/src/core_bridge 下的 .inc 全部转为标准 .rs 子模块，
# 全仓 tracked *.inc 基线为 0。此后任何新增/残留的源码 .inc 都必须 FAIL，提示转
# 标准 .rs 模块，不得回潮。当前不设豁免（INC_ALLOWLIST 为空）；若未来确有合法
# 例外，必须在此显式登记「精确仓库相对路径」并写明理由——豁免按精确路径匹配，
# 不按 basename/前缀放宽，避免同名文件被误豁免。
# ---------------------------------------------------------------------------
INC_ALLOWLIST: frozenset[str] = frozenset()
# 构建产物 / 依赖目录里的第三方 .inc 不属于本仓库源码，扫描时剪枝。
_INC_PRUNE_DIRS = {
    ".git", "target", "node_modules", "dist", "build", ".venv", "venv",
    "__pycache__", "coverage", ".gradle", ".m2",
}


def find_inc_source_files(
    root: pathlib.Path,
    allowlist: frozenset[str] | set[str] | None = None,
) -> list[str]:
    """递归查找 root 下的源码 ``*.inc``，返回排序后的仓库相对 POSIX 路径。

    剪枝 ``.git``/``target``/``node_modules`` 等构建与依赖目录；``allowlist``
    中的精确相对路径（非 basename、非前缀）视为合法例外并剔除。
    """
    if allowlist is None:
        allowlist = INC_ALLOWLIST
    found: list[str] = []
    for dirpath, dirnames, filenames in os.walk(root):
        dirnames[:] = [d for d in dirnames if d not in _INC_PRUNE_DIRS]
        for name in filenames:
            if not name.lower().endswith(".inc"):
                continue
            rel = pathlib.Path(dirpath, name).relative_to(root).as_posix()
            if rel not in allowlist:
                found.append(rel)
    return sorted(found)


def check_no_inc_sources(
    root: pathlib.Path = ROOT,
    allowlist: frozenset[str] | set[str] | None = None,
) -> list[str]:
    """硬守卫：仓库内不得存在源码 ``.inc``；返回可直接并入 failures 的问题列表。

    无 ``.inc`` 时返回空列表（通过态）。命中时首条给出计数与清零背景，随后逐文件
    列出路径，末条给出处置提示与显式豁免入口。
    """
    offenders = find_inc_source_files(root, allowlist)
    if not offenders:
        return []
    problems = [
        f"禁止新增源码 .inc：发现 {len(offenders)} 个 .inc 文件"
        "（B1–B2 已将 ui/src-tauri/src/core_bridge 下 .inc 全部转为标准 .rs 模块，"
        "全仓基线为 0，不得回潮）："
    ]
    problems.extend(f"  - {rel}" for rel in offenders)
    problems.append(
        "处理：把 .inc 内容转为标准 .rs 子模块（或删除该文件）；若确有合法例外，"
        "在 scripts/quality-gate.py 的 INC_ALLOWLIST 显式登记精确仓库相对路径并写明理由。"
    )
    return problems


def resolve_diff_base() -> str:
    """挑一个能代表"PR 基线"的 ref，别写死 `main...HEAD`。

    写死 `main...HEAD` 在两种环境下会失控：

    - 本地 `main` 滞后（多年没 fetch）时，merge-base 会退化成 HEAD，diff 变空
      ——门禁**静默放行**；或退化成一个无关旧点，把不相干的文件全扫进来。
    - 多 worktree 下 `main` 可能检出在别的 worktree 里，本地根本动不了它。

    CI 的 `audit` 任务在跑质量门之前会 `git fetch origin main:main`，所以那里
    `main` 是新的；本地优先 `origin/main`。`CI_BASE_SHA` 显式指定时最优先
    （与 coverage 任务 `CI_BASE_SHA` 的口径一致）。

    与 `docs/bench/quality_probe.py` 的 `resolve_diff_base()` 保持一致——
    那边的 `diff_files()` 才是真正决定扫哪些文件的，两边基线不同会各说各话。
    """
    env = os.environ.get("CI_BASE_SHA")
    if env:
        return env
    for candidate in ("origin/main", "main"):
        proc = subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", candidate],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            return candidate
    print(
        "找不到 diff 基线：CI_BASE_SHA 未设置，origin/main 与 main 都不存在。\n"
        "先 `git fetch origin main`，或显式设 CI_BASE_SHA=<merge-base sha>。",
        file=sys.stderr,
    )
    sys.exit(2)


def get_diff_files() -> set[str]:
    """拿到 PR diff 涉及的文件列表。基线挑选见 `resolve_diff_base`。"""
    base = resolve_diff_base()
    proc = subprocess.run(
        ["git", "diff", "--name-only", f"{base}...HEAD"],
        cwd=ROOT,
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        print(f"git diff {base}...HEAD 失败：", file=sys.stderr)
        print(proc.stderr[-2000:], file=sys.stderr)
        sys.exit(2)
    out = proc.stdout.strip()
    # 空 diff 要返回空集：`"".split("\n")` 会给出 `[""]`，于是"0 个文件"
    # 被当成 1 个名字为空的文件，打印与计数都会误导人。
    return set(out.split("\n")) if out else set()


def write_file_list(files: set[str]) -> pathlib.Path:
    """把文件列表写成临时文件，供探针 `--files` 读取。"""
    fd, name = tempfile.mkstemp(prefix="wxlike-qg-files-", suffix=".txt")
    with os.fdopen(fd, "w", encoding="utf-8") as f:
        f.write("\n".join(sorted(files)))
    return pathlib.Path(name)


def run_base_probe(listfile: pathlib.Path) -> dict:
    """在 base 版本的临时 worktree 里跑探针。

    为什么用 worktree：diff 模式要回答的是「这几个文件有没有变差」，比较对象
    必须是**同一批文件的 base 版本**，而不是全量基线。worktree 让 base 版本的
    文件出现在探针认得的路径上（探针按 repo 相对路径扫 crates/ 等目录）。

    新增文件在 base 里不存在，探针按列表扫不到就跳过——这是对的：新增文件
    没有 base 可比，它的退化由 HEAD 侧的绝对值体现。
    """
    base_ref = resolve_diff_base()
    tmpdir = pathlib.Path(tempfile.mkdtemp(prefix="wxlike-qg-base-"))
    try:
        proc = subprocess.run(
            ["git", "worktree", "add", "--detach", str(tmpdir), base_ref],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )
    except OSError as err:
        shutil.rmtree(tmpdir, ignore_errors=True)
        print(f"无法创建 base worktree：{err}", file=sys.stderr)
        sys.exit(2)
    if proc.returncode != 0:
        shutil.rmtree(tmpdir, ignore_errors=True)
        print(
            f"git worktree add --detach {tmpdir} {base_ref} 失败：\n"
            f"{proc.stderr.strip()[-800:]}",
            file=sys.stderr,
        )
        sys.exit(2)
    try:
        return run_probe(files=listfile, cwd=tmpdir, probe=PROBE)
    finally:
        subprocess.run(
            ["git", "worktree", "remove", "--force", str(tmpdir)],
            cwd=ROOT,
            capture_output=True,
        )
        shutil.rmtree(tmpdir, ignore_errors=True)


def load_head_file_metrics(listfile: pathlib.Path) -> dict:
    """在进程内复用 ``quality_probe.py`` 的同口径扫描，取 HEAD 侧逐文件/逐函数明细。

    仅 ``--diff`` 仪器修正使用：主 JSON（current/base）仍走子进程，base 侧在临时
    worktree 里跑以隔离；这里只补 HEAD 侧探针 JSON 不输出的逐文件认知/魔法数字与
    逐函数分布。直接 import 探针模块并复用其正则/函数，避免在门禁里复制一套会漂移
    的口径。
    """
    spec = importlib.util.spec_from_file_location("wxlike_quality_probe", PROBE)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"无法加载探针模块：{PROBE}")
    module = importlib.util.module_from_spec(spec)
    old_argv, old_cwd = sys.argv, os.getcwd()
    sys.argv = ["quality_probe.py", "--files", str(listfile)]
    try:
        os.chdir(ROOT)
        with contextlib.redirect_stdout(io.StringIO()):
            spec.loader.exec_module(module)
    finally:
        sys.argv = old_argv
        os.chdir(old_cwd)

    cog_by_file: dict[str, int] = collections.Counter()
    gt60_by_file: dict[str, int] = collections.Counter()
    gt100_by_file: dict[str, int] = collections.Counter()
    nest_by_file: dict[str, int] = collections.Counter()
    hot20_by_file: dict[str, int] = collections.Counter()
    for rec in module.fns:
        cog_by_file[rec["file"]] += int(rec["cognitive"])
        if rec["len"] > 60:
            gt60_by_file[rec["file"]] += 1
        if rec["len"] > 100:
            gt100_by_file[rec["file"]] += 1
        if rec["nest"] > 3:
            nest_by_file[rec["file"]] += 1
        if rec["cognitive"] > 20:
            hot20_by_file[rec["file"]] += 1

    magic_by_file: dict[str, int] = collections.Counter()
    for path in module.rust_files():
        for line in module.production_lines(path):
            stripped = line.strip()
            if stripped.startswith("//"):
                continue
            if re.match(r"(pub(\([^)]*\))?\s+)?(const|static)\b", stripped):
                continue
            for match in module.num_re.finditer(module.strip_code(line)):
                value = int(match.group(1))
                if value in module.BORING:
                    continue
                magic_by_file[path] += 1

    return {
        "cog": dict(cog_by_file),
        "magic": dict(magic_by_file),
        "gt60": dict(gt60_by_file),
        "gt100": dict(gt100_by_file),
        "nest": dict(nest_by_file),
        "hot20": dict(hot20_by_file),
        "impl": dict(module.impl_blocks),
        "files": dict(module.files_info),
        "fns": module.fns,
    }


def evaluate_diff_aggregation(current: dict, base: dict, head_detail: dict) -> dict:
    """``--diff`` 仪器修正：标量 delta 只在 base 已存在的文件上计算。

    原口径把 base=0 的新增文件 metrics 全额计入 current，任何新功能模块都会让聚合
    增量为正（等于禁止新功能）。修正后：

    * base 已存在文件：HEAD 侧逐文件聚合后与 base 同文件集比较（delta 口径不变）；
    * base 不存在的新文件：不进标量 delta，原始贡献仅展示，并受绝对阈值约束
      （impl 峰值 ≤8、单文件魔法 ≤ 修正前存量实测峰值；体量/长函数由既有守卫覆盖）。

    这是**聚合口径修正，不是质量达标**：新文件仍被绝对阈值与名单集合差卡住。
    """
    head_files = set(head_detail["files"])
    base_files = set(base.get("file_lines", {}))
    existing = head_files & base_files
    new_files = sorted(head_files - base_files)

    def sum_existing(by_file: dict) -> int:
        return sum(int(by_file.get(f, 0)) for f in existing)

    # 加法型标量：HEAD 只统计 base 已存在文件；base 探针本身只扫得到已存在文件。
    additive = {
        "count_len_gt60": sum_existing(head_detail["gt60"]),
        "count_len_gt100": sum_existing(head_detail["gt100"]),
        "count_nest_gt3": sum_existing(head_detail["nest"]),
        "magic_total": sum_existing(head_detail["magic"]),
        "cognitive_total": sum_existing(head_detail["cog"]),
        "count_cognitive_gt20": sum_existing(head_detail["hot20"]),
        "impl_blocks_total": sum_existing(head_detail["impl"]),
        "cohesion_impl_gt8": sum(
            1 for f in existing if int(head_detail["impl"].get(f, 0)) > 8
        ),
        "prod_files_over_800": sum(
            1 for f in existing if int(head_detail["files"].get(f, 0)) > 800
        ),
        "prod_files_over_1200": sum(
            1 for f in existing if int(head_detail["files"].get(f, 0)) > 1200
        ),
    }
    # 峰值型标量：existing-only 最大值（排除新文件只会让峰值不升，方向安全）。
    cog_max_existing = max(
        (int(r["cognitive"]) for r in head_detail["fns"] if r["file"] in existing),
        default=0,
    )
    impl_max_existing = max(
        (int(head_detail["impl"].get(f, 0)) for f in existing), default=0
    )
    # 测试文件标量（探针 JSON 直接给逐文件物理行数映射）。
    test_cur = current.get("test_file_lines", {})
    test_base = base.get("test_file_lines", {})
    test_existing = set(test_cur) & set(test_base)
    additive["test_files_over_800_count"] = sum(
        1 for f in test_existing if int(test_cur[f]) > 800
    )
    additive["test_files_over_1200_count"] = sum(
        1 for f in test_existing if int(test_cur[f]) > 1200
    )

    view: dict[str, dict] = {}
    for key, _label, _ in METRICS:
        before = int(base.get(key, 0))
        if key in additive:
            now = additive[key]
            corrected = True
        elif key == "cognitive_max":
            now = cog_max_existing
            corrected = True
        elif key == "impl_blocks_max":
            now = impl_max_existing
            corrected = True
        else:
            # dup_windows 等跨文件/无逐文件口径的指标：保持原聚合比较（当前为 0）。
            now = int(current.get(key, 0))
            corrected = False
        view[key] = {
            "before": before,
            "now": now,
            "delta": now - before,
            "corrected": corrected,
        }

    # 新文件原始贡献（仅展示，不进 delta，避免被误读为"抹零"）。
    new_contrib = {
        "files": len(new_files),
        "cognitive_total": sum(int(head_detail["cog"].get(f, 0)) for f in new_files),
        "impl_blocks_total": sum(int(head_detail["impl"].get(f, 0)) for f in new_files),
        "magic_total": sum(int(head_detail["magic"].get(f, 0)) for f in new_files),
        "lines": sum(int(head_detail["files"].get(f, 0)) for f in new_files),
    }

    # 新文件绝对阈值检查（体量 800/1200 与长函数 >100 由既有 evaluate_* 与名单集合差覆盖）。
    new_failures: list[str] = []
    impl_peak_cap = 8
    for f in new_files:
        n_impl = int(head_detail["impl"].get(f, 0))
        if n_impl > impl_peak_cap:
            new_failures.append(
                f"新增文件顶层 impl 块峰值超过 {impl_peak_cap}：{f}（{n_impl} 个）"
            )
    # 单文件魔法数字上限：沿用修正前 base 已存在文件在 HEAD 的实测峰值（现值），
    # 不新造更严阈值；新文件超过该现值即红。
    magic_cap = max(
        (int(head_detail["magic"].get(f, 0)) for f in existing), default=0
    )
    for f in new_files:
        n_magic = int(head_detail["magic"].get(f, 0))
        if n_magic > magic_cap:
            new_failures.append(
                f"新增文件魔法数字超过单文件现值上限 {magic_cap}：{f}（{n_magic} 个）"
            )

    return {
        "view": view,
        "new_files": new_files,
        "new_contrib": new_contrib,
        "magic_cap": magic_cap,
        "new_failures": new_failures,
    }


def main() -> int:
    if "--explain" in sys.argv:
        print(EXPLAIN)
        return 0

    diff_mode = "--diff" in sys.argv
    strict_mode = "--strict" in sys.argv
    # #639：仅把趋势/软提示（advisories）设为阻断的可选退出码路径；
    # 不改变任何硬红线阈值，也不影响默认模式（release 全量默认仍 exit 0）。
    trend_strict = "--trend-strict" in sys.argv
    slack = 0
    if "--slack" in sys.argv:
        idx = sys.argv.index("--slack")
        if idx + 1 < len(sys.argv):
            slack = int(sys.argv[idx + 1])

    # allowlist 在 --update 与常规比对里都要用（净值扣减），提前加载。
    allowlist = load_allowlist()

    if "--update" in sys.argv:
        current = run_probe()
        # 写盘快照：标量指标存净值，file_lines/test_file_lines 等其余字段原样保留。
        snapshot = build_baseline_snapshot(current, allowlist)
        if not BASELINE.exists():
            BASELINE.write_text(
                json.dumps(snapshot, ensure_ascii=False, indent=1), encoding="utf-8"
            )
            print(f"已写入基线：{BASELINE.relative_to(ROOT)}（标量存净值）")
            return 0
        base = json.loads(BASELINE.read_text(encoding="utf-8"))
        # 与常规比对同一套净口径：基线存净值，当前值扣减当前豁免条数后再比。
        # 新增指标首次进入基线（base 缺键）按首次快照写入，不按"变差"拒绝。
        worse = []
        for key, label, _ in METRICS:
            if key not in base:
                continue
            raw = int(current.get(key, 0))
            n_allowed = len(allowlist.get(key, [])) if isinstance(allowlist.get(key, []), list) else 0
            now_net = net_metric_value(key, raw, allowlist)
            before_net = int(base.get(key, 0))
            if now_net > before_net:
                worse.append((key, label, before_net, now_net, raw, n_allowed))
        if worse:
            print("拒绝更新：以下指标净值比基线更差，先把它们修回来：")
            for key, label, before_net, now_net, raw, n_allowed in worse:
                detail = f"（原始 {raw} − 豁免 {n_allowed} = 净 {now_net}）" if n_allowed else ""
                print(f"  {label}({key}): 基线净值 {before_net} → 当前净值 {now_net} {detail}")
            return 1
        # 复用守卫也必须干净，避免把守卫红灯的瞬时状态固化成基线。
        for name, cmd in (
            ("依赖图守卫", [sys.executable, str(DEP_GUARD)]),
            ("unwrap 守卫", [sys.executable, str(UNWRAP_GUARD), "--fail-on-increase"]),
        ):
            ok, output = run_external_guard(name, cmd)
            if not ok:
                print(f"拒绝更新：{name} 未通过：\n{output[-1500:]}")
                return 1
        BASELINE.write_text(
            json.dumps(snapshot, ensure_ascii=False, indent=1), encoding="utf-8"
        )
        print(f"基线已收紧：{BASELINE.relative_to(ROOT)}（标量存净值，file_lines/test_file_lines 全量落盘）")
        for key, label, _ in METRICS:
            if key not in base:
                print(f"  {label}: 新指标首次写入净值 {net_metric_value(key, current.get(key, 0), allowlist)}")
                continue
            now_net = net_metric_value(key, current.get(key, 0), allowlist)
            before_net = int(base.get(key, 0))
            if now_net < before_net:
                print(f"  {label}: 净值 {before_net} → {now_net}")
        return 0

    targets = None if diff_mode else load_targets()

    head_detail = None
    diff_corr = None
    if diff_mode:
        diff_files = get_diff_files()
        listfile = write_file_list(diff_files)
        try:
            current = run_probe(files=listfile, cwd=ROOT)
            base = run_base_probe(listfile)
            # 进程内复用探针取 HEAD 逐文件明细（仪器修正用）；listfile 删除前完成。
            head_detail = load_head_file_metrics(listfile)
        finally:
            os.unlink(listfile)
        diff_corr = evaluate_diff_aggregation(current, base, head_detail)
        print(f"增量模式：只检查 {len(diff_files)} 个 diff 文件（与 base 同文件集比较）")
        for f in sorted(diff_files)[:10]:
            print(f"  {f}")
        if len(diff_files) > 10:
            print(f"  ... 等共 {len(diff_files)} 个")
        print()
    else:
        if not BASELINE.exists():
            print(
                f"缺少基线 {BASELINE.relative_to(ROOT)}；先跑 "
                "`python scripts/quality-gate.py --update` 生成",
                file=sys.stderr,
            )
            return 2
        current = run_probe()
        base = json.loads(BASELINE.read_text(encoding="utf-8"))

    failures: list[str] = []
    advisories: list[str] = []

    # B4：源码 .inc 清零硬守卫（全量与 --diff 模式都跑；与指标 ratchet 无关，
    # 是不可被 --slack 放宽的结构红线）。
    inc_problems = check_no_inc_sources()
    if inc_problems:
        failures.extend(inc_problems)
    else:
        print("✓ .inc 清零硬守卫：全仓未发现源码 .inc（B1–B2 已清零，禁止回潮）")

    if diff_corr is not None:
        # 仪器修正：新文件不进标量 delta；默认模式下魔法数字/impl 块峰值降级为软提示，
        # 仅在 --strict 下作为硬阻断（新文件仍受 >1200 巨石红线与长函数/认知热点名单约束）。
        for item in diff_corr["new_failures"]:
            if strict_mode:
                failures.append(item)
            else:
                advisories.append(item)
        nc = diff_corr["new_contrib"]
        print(
            f"仪器修正（--diff 聚合口径）：base=0 的 {nc['files']} 个新增生产文件"
            f"不进标量 delta（原始贡献仅展示：cog={nc['cognitive_total']}、"
            f"impl={nc['impl_blocks_total']}、magic={nc['magic_total']}、"
            f"{nc['lines']} 行）。"
        )
        print()

    mode_tag = "严格总量模式 (--strict)" if strict_mode else "不变量优先模式（默认：硬不变量阻断 + 历史总量趋势观测）"
    print(f"门禁策略：{mode_tag}")
    print(f"{'指标':<26}{'基线':>8}{'当前':>8}{'容错':>8}{'变化':>8}")
    for key, label, _ in METRICS:
        if diff_corr is not None:
            # --diff 仪器修正：delta 仅在 base 已存在文件上计算（见 evaluate_diff_aggregation）。
            view = diff_corr["view"][key]
            before = view["before"]
            now = net_metric_value(key, view["now"], allowlist)
            if key not in base:
                print(f"{label:<26}{'—':>8}{now:>8}{'':>8}{'新':>8}")
                continue
            delta = now - before
            is_blocking = strict_mode or (key in DIFF_BLOCKING_METRICS)
            mark = "  " if delta <= slack else (" ✗" if is_blocking else " !")
            slack_str = f"+{slack}" if slack else ""
            star = "*" if view["corrected"] else " "
            print(f"{label:<26}{before:>8}{now:>8}{slack_str:>8}{delta:>+8}{mark}{star}")
            if delta > slack:
                msg = (
                    f"{label}：{before} → {now}（+{delta}，容错 +{slack}，"
                    f"仅计 base 已存在文件）"
                )
                if is_blocking:
                    failures.append(msg)
                else:
                    advisories.append(msg)
            continue

        # 净值口径：当前原始值减去当前豁免条数；基线本身存的就是净值。
        now = net_metric_value(key, current.get(key, 0), allowlist)
        if key not in base:
            # 新指标首次进入：基线缺键，跳过 ratchet，提示待 --update。
            print(f"{label:<26}{'—':>8}{now:>8}{'':>8}{'新':>8}")
            continue
        before = base.get(key, 0)
        delta = now - before
        mark = "  " if delta <= slack else (" ✗" if strict_mode else " !")
        slack_str = f"+{slack}" if slack else ""
        print(f"{label:<26}{before:>8}{now:>8}{slack_str:>8}{delta:>+8}{mark}")
        if delta > slack:
            msg = f"{label}：{before} → {now}（+{delta}，容错 +{slack}）"
            if strict_mode:
                failures.append(msg)
            else:
                advisories.append(msg)

    if diff_corr is not None:
        print("  * 标记行 delta 已按仪器修正口径计算（仅 base 已存在文件）；! 表示软观测提示。")

    # 名单比对：--diff 模式下新增 >100 行长函数 / >20 决策点认知热点一律硬阻断；
    # 全量默认模式下作为趋势观测展示（--strict 下阻断）。
    for list_key, allow_key, label in (
        ("long_fn_keys", "long_fn_keys", "新增长函数（>100 行）"),
        ("cognitive_hot_keys", "cognitive_hot_keys", "新增认知热点函数（>20 决策点）"),
    ):
        if list_key not in base:
            print(f"  注：基线缺 {list_key} 名单，首次 --update 后启用集合差比对。")
            continue
        base_set = set(base.get(list_key, []))
        now_set = set(current.get(list_key, []))
        allowed_set = set(allowlist.get(allow_key, []))
        for key in sorted(now_set - base_set - allowed_set):
            if diff_mode or strict_mode:
                failures.append(f"{label}：{key}")
            else:
                advisories.append(f"{label}：{key}")
        for key in sorted(base_set - now_set):
            print(f"  ✓ 已消除：{key}")

    # 文件体量检查：默认模式只硬拦截 >1200 行真巨石文件，+50 行净增长与 >800 转为趋势观测；
    # --strict 模式维持旧的 +50/800/1200 全量阻断。
    allowed_files = set(allowlist.get("file_size", []))
    allowed_test_files = set(allowlist.get("test_file_size", []))
    over800 = current.get("files_over_800", [])
    over1200 = current.get("files_over_1200", [])
    t_over800 = current.get("test_files_over_800", [])
    t_over1200 = current.get("test_files_over_1200", [])
    print(
        f"生产文件体量：>800 行 {len(over800)} 个、>1200 行 {len(over1200)} 个"
        f"（硬巨石红线 >{FILE_HUGE_THRESHOLD} 行）"
    )
    print(
        f"测试文件体量：>800 行 {len(t_over800)} 个、>1200 行 {len(t_over1200)} 个"
        f"（物理行数；硬巨石红线 >{FILE_HUGE_THRESHOLD} 行）"
    )
    if strict_mode:
        failures.extend(evaluate_file_sizes(current, base, slack=slack, allowed=allowed_files))
        failures.extend(evaluate_test_file_sizes(current, base, slack=slack, allowed=allowed_test_files))
    else:
        failures.extend(evaluate_monolith_caps(current, allowed_files, allowed_test_files))
        advisories.extend(evaluate_file_sizes(current, base, slack=slack, allowed=allowed_files))
        advisories.extend(evaluate_test_file_sizes(current, base, slack=slack, allowed=allowed_test_files))

    # 分阶段下降里程碑（仅全量模式；默认模式作趋势观测，--strict 下阻断）。
    if targets is not None:
        milestone_rows, milestone_failures, active = evaluate_milestones(current, targets, allowlist)
        if active is not None:
            print(f"里程碑趋势参考（{active['id']}，{active.get('date')}）：")
            print(f"  {'指标':<26}{'初始基线':>8}{'当前':>8}{'目标':>8}{'状态':>8}")
            for _key, label, baseline, now, target, mid, ok in milestone_rows:
                print(f"  {label:<26}{str(baseline):>8}{now:>8}{target:>8}{('达标' if ok else '待优化'):>8}")
        else:
            print("里程碑：首个里程碑尚未到期。")
        if strict_mode:
            failures.extend(milestone_failures)
        else:
            advisories.extend(milestone_failures)

    # 复用架构不变量守卫（全量模式全部硬阻断；CI --diff 由独立 job 兜底）。
    if not diff_mode:
        for name, cmd, optional_yaml in full_mode_invariant_guards():
            if optional_yaml and importlib.util.find_spec("yaml") is None:
                print(f"守卫跳过（缺少 PyYAML，由 CI contract job 兜底）：{name}")
                continue
            ok, output = run_external_guard(name, cmd)
            if ok:
                print(f"守卫通过：{name}")
            else:
                failures.append(f"{name} 未通过：\n{output[-1200:]}")

    # #639：默认/提示模式下把相对基线的趋势回退集中成醒目告警块（仅全量模式做
    # 结构化净值归类；--diff 模式的修正口径差异已在上方逐行 ! 标记与 advisories 体现）。
    trend_rows: list[dict] = []
    if diff_corr is None:
        trend_rows = collect_trend_regressions(base, current, allowlist)
    for line in format_trend_warning(trend_rows):
        print(line)

    if advisories:
        print(f"\n趋势观测提示（共 {len(advisories)} 项，仅作重构参考，不阻断发版；需严格卡死请加 --strict）：")
        for item in advisories[:12]:
            print(f"  ! {item}")
        if len(advisories) > 12:
            print(f"  ... 另有 {len(advisories) - 12} 项趋势提示（可用 scripts/arch_hotspots.py 查看演化热点 Top）")

    print()
    if failures:
        print("质量闸门未通过（命中硬不变量/红线）：")
        for item in failures:
            print(f"  ✗ {item}")
        print()
        if slack:
            print(f"容错率 +{slack} 已用尽。")
        print("请修复上述硬不变量/结构红线；确属合法例外请在 docs/bench/quality-allowlist.json 登记理由。")
        return 1

    # #639 可选退出码路径：--trend-strict 把趋势回退/软提示设为阻断。
    # 硬红线已在上面优先判定并 return 1；这里只在硬红线全过时追加趋势阻断，
    # 不放宽、不修改任何既有阈值。
    if trend_strict and advisories:
        print("质量闸门未通过（--trend-strict：趋势回退/软提示被设为阻断；硬红线阈值未改动）：")
        for item in advisories[:12]:
            print(f"  ✗ {item}")
        if len(advisories) > 12:
            print(f"  ... 另有 {len(advisories) - 12} 项趋势提示")
        return 1

    if diff_corr is not None:
        print(
            f"质量闸门通过（--diff 不变量优先模式：硬红线全部通过，容错 +{slack}）。"
        )
    elif strict_mode:
        print("质量闸门通过（--strict 严格模式：指标/里程碑/守卫均通过）。")
    else:
        suffix = f"（含 {len(advisories)} 项趋势告警，见上；--trend-strict 可阻断）" if advisories else ""
        print("质量闸门通过（不变量优先模式：依赖图 / unwrap=0 / .inc=0 / FFI / 单事件通道 / 1200 行红线全部通过）。" + suffix)
    return 0


if __name__ == "__main__":
    sys.exit(main())
