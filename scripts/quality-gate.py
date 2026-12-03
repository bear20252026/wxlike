#!/usr/bin/env python3
"""质量闸门：**只允许变好**，但允许渐进式改进。

背景见 `docs/code-quality-audit.md`。审计给了四个基线数字，但"当时达标"
不等于"以后不退化"——没有闸门，下一轮并行开发会把数字原样还回去。

## 三种运行模式

1. **全量模式**（默认）：扫全项目，与基线逐项比对。任何一项变差就退出码 1。
2. **增量模式** `--diff`：只扫 PR diff 涉及的文件，检查这些文件有没有引入
   新的退化。这是 CI 日常运行的模式——存量问题不该阻塞每个 PR。
3. **容错模式** `--slack N`：允许 `base + N` 的退化，用于大型重构期间。

## 豁免机制

确实无法避免退化时，在 `docs/bench/quality-allowlist.json` 里登记位点并写明
理由。豁免是**显式的**、**有理由的**，不是"改不动就绕过"。

用法：
    python scripts/quality-gate.py               # 全量检查（CI 用这个）
    python scripts/quality-gate.py --diff        # 增量检查（只扫 PR diff）
    python scripts/quality-gate.py --slack 5     # 允许 base+5 的退化
    python scripts/quality-gate.py --update      # 把当前值写成新基线（标量存净值）
    python scripts/quality-gate.py --explain     # 打印每个指标的口径
"""

from __future__ import annotations

import json
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
PROBE = ROOT / "docs" / "bench" / "quality_probe.py"
BASELINE = ROOT / "docs" / "bench" / "quality-baseline.json"
ALLOWLIST = ROOT / "docs" / "bench" / "quality-allowlist.json"

# (键, 中文名, 口径说明)。数值型指标：**越小越好**。
METRICS = [
    ("count_len_gt60", "函数 >60 行", "单函数行数（含签名行，不含注释剥离后的空行）"),
    ("count_len_gt100", "函数 >100 行", "同上；超过 100 行的函数另有名单比对"),
    ("count_nest_gt3", "嵌套 >3 层", "函数体内大括号最大深度减一（跳过字符串字面量）"),
    ("dup_windows", "跨文件重复窗口", "8 行窗口归一化后跨文件命中次数"),
    ("magic_total", "魔法数字总数", "两位以上、非 const/static 行、非常见值（0/1/10/100…）"),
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

- 只统计生产代码：不含 `tests/` 目录，不含 `#[cfg(test)]` 之后的模块。
- 嵌套按大括号算，跳过字符串与字符字面量；`match` 的多行模式会略微高估。
- 重复窗口是 8 行归一化后做哈希，跨文件比对；同文件内重复不计。
- 魔法数字排除了 const/static 行与 0/1/2/10/16/24/60/100/1000 等常见值，
  以及 HTTP 状态码（它们是协议常量，不是"魔法"）。
- `long_fn_keys` 比对的是 `文件::函数名`：数量不变但换了个函数变长，同样算退化。

文件体量（堵"函数变小、文件变巨石"的畸形结构）：
- 探针额外输出全量 `file_lines`（路径 → 生产行数）与 `files_over_800` /
  `files_over_1200` 超阈值清单，口径与函数指标一致（只算生产代码，排除
  `tests/`、`#[cfg(test)]` 之后与独立 `tests.rs`）。
- 全量模式：基线里已有的文件净增长超过 `FILE_GROWTH_LINES`(50) 行，或文件
  新越过 800/1200 行绝对阈值，即失败；基线没有的新文件只要超过 800/1200
  也失败（新增超限文件）。
- `--diff` 模式：只对本批改动文件，与 base worktree 的同文件集比较；新增文件
  在 base 不存在，只受 800/1200 绝对阈值约束。
- `--slack N` 只放宽单文件净增长容差（50+N）；800/1200 是硬结构线，不被豁免。
- 确需豁免某个文件的体量退化时，在 quality-allowlist.json 的 `"file_size"`
  数组里登记仓库相对路径并写明理由。

为什么要单独卡文件体量：只奖励"小函数"会被"把大函数拆成小函数、逻辑却堆进
同一个巨石文件"绕过——函数数达标了，单文件几千行依然无法评审、diff 噪音大、
合并冲突集中。文件体量门禁与函数门禁互补，一起约束"拆得散、也拆得开"。

三种模式：
- 全量：扫全项目，任何变差都报错。适合发布前检查。
- 增量（--diff）：只扫 PR diff 涉及的文件，并与这些文件的 base 版本比较
  （同文件集）。存量问题不阻塞新 PR。
- 容错（--slack N）：允许 base+N 的退化。适合大型重构期间。

豁免：在 docs/bench/quality-allowlist.json 里登记位点并写明理由。

净值口径（基线存净值，避免下一个人再踩）：
- 基线 JSON 里的标量指标（>60/>100/嵌套/重复窗口/魔法数字）存的是**净值**：
  `--update` 写盘时把探针原始值减去当时 allowlist 中该指标的豁免条数。
- 常规检查时，当前原始值也先减去**当前**豁免条数得到净值，再与基线净值比较；
  豁免条数只从当前值扣减，不回改基线。`--update` 与比对循环共用
  `net_metric_value()`，不会出现"更新按原始值拒绝、检查按净值放行"的不一致。
- 名称类名单（如 long_fn_keys）按集合差 + 豁免集合处理，不按条数扣减。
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


def build_baseline_snapshot(current: dict, allowlist: dict) -> dict:
    """构造 ``--update`` 写盘的基线快照。

    标量 ratchet 指标（:data:`METRICS`）写成**净值**（原始值 − 豁免条数），
    其余探针字段（``file_lines`` / ``largest_files`` / ``long_fn_keys`` /
    ``dup_sample`` 等诊断与名单）原样保留，保证全量 ``file_lines`` 比对生效。
    """
    snapshot = dict(current)
    for key, _, _ in METRICS:
        snapshot[key] = net_metric_value(key, current.get(key, 0), allowlist)
    return snapshot


def baseline_file_lines(base: dict) -> dict[str, int]:
    """从基线取 ``文件 → 生产行数`` 映射。

    新基线有全量 ``file_lines``；旧基线只有 top20 ``largest_files``，退化为它，
    此时逐文件增长比对只覆盖 top20（绝对阈值跨越比对仍可工作）。
    """
    raw = base.get("file_lines")
    if isinstance(raw, dict) and raw:
        return {str(k): int(v) for k, v in raw.items()}
    return {str(p): int(n) for p, n in base.get("largest_files", [])}


def evaluate_file_sizes(
    current: dict,
    base: dict,
    slack: int = 0,
    allowed: set[str] | None = None,
) -> list[str]:
    """文件体量 ratchet，返回失败描述列表（空列表 = 通过）。

    两条规则：

    1. **绝对结构线**：文件新越过 800/1200（基线没越过、当前越过），或基线没有
       的新文件直接超过阈值 → 失败。硬门槛，``--slack`` 不豁免。
    2. **增量膨胀**：基线已有的文件净增长 > ``FILE_GROWTH_LINES + slack`` → 失败。
       已越过绝对线的文件若同时增长，只报绝对线那条，避免同一文件重复计数。

    全量模式的 ``base`` 是 ``quality-baseline.json``；``--diff`` 模式的 ``base``
    是 base worktree 里同文件集的探针输出，两边都是"同一份文件集"，可直接相减。
    """
    allowed = allowed or set()
    cur = {str(p): int(n) for p, n in current.get("file_lines", {}).items()}
    base_map = baseline_file_lines(base)
    # 基线是否提供完整文件清单：新基线的 file_lines，或 --diff 同文件集 base 探针
    # 输出（只含本批文件，但"缺席"在该集合内就等于 base 侧没有）。旧基线只有 top20
    # largest_files，无法区分"新文件"与"原本就在 top20 之外"，缺失项不能当新增判。
    complete_inventory = isinstance(base.get("file_lines"), dict)
    growth_limit = FILE_GROWTH_LINES + slack
    failures: list[str] = []

    for path in sorted(cur):
        if path in allowed:
            continue
        now = cur[path]
        before = base_map.get(path)
        if before is None and not complete_inventory:
            continue
        # 1) 绝对阈值跨越（含"新文件出生即超限"）；先判高档再判低档。
        crossed = None
        for threshold in (FILE_HUGE_THRESHOLD, FILE_LARGE_THRESHOLD):
            if now > threshold and (before is None or before <= threshold):
                crossed = threshold
                break
        if crossed is not None:
            base_desc = "新增" if before is None else f"{before}"
            failures.append(
                f"文件超过 {crossed} 行阈值：{path}（{base_desc} → {now}）"
            )
            continue
        # 2) 已跟踪文件的净增长（slack 只放宽这一条）。
        if before is not None and now - before > growth_limit:
            failures.append(
                f"文件变大：{path}（{before} → {now}，+{now - before}，"
                f"容差 +{growth_limit}）"
            )
    return failures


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


def main() -> int:
    if "--explain" in sys.argv:
        print(EXPLAIN)
        return 0

    diff_mode = "--diff" in sys.argv
    slack = 0
    if "--slack" in sys.argv:
        idx = sys.argv.index("--slack")
        if idx + 1 < len(sys.argv):
            slack = int(sys.argv[idx + 1])

    # allowlist 在 --update 与常规比对里都要用（净值扣减），提前加载。
    allowlist = load_allowlist()

    if "--update" in sys.argv:
        current = run_probe()
        # 写盘快照：标量指标存净值，file_lines 等其余字段原样保留。
        snapshot = build_baseline_snapshot(current, allowlist)
        if not BASELINE.exists():
            BASELINE.write_text(
                json.dumps(snapshot, ensure_ascii=False, indent=1), encoding="utf-8"
            )
            print(f"已写入基线：{BASELINE.relative_to(ROOT)}（标量存净值）")
            return 0
        base = json.loads(BASELINE.read_text(encoding="utf-8"))
        # 与常规比对同一套净口径：基线存净值，当前值扣减当前豁免条数后再比。
        worse = []
        for key, label, _ in METRICS:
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
        BASELINE.write_text(
            json.dumps(snapshot, ensure_ascii=False, indent=1), encoding="utf-8"
        )
        print(f"基线已收紧：{BASELINE.relative_to(ROOT)}（标量存净值，file_lines 全量落盘）")
        for key, label, _ in METRICS:
            now_net = net_metric_value(key, current.get(key, 0), allowlist)
            before_net = int(base.get(key, 0))
            if now_net < before_net:
                print(f"  {label}: 净值 {before_net} → {now_net}")
        return 0

    if diff_mode:
        diff_files = get_diff_files()
        listfile = write_file_list(diff_files)
        try:
            current = run_probe(files=listfile, cwd=ROOT)
            base = run_base_probe(listfile)
        finally:
            os.unlink(listfile)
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

    print(f"{'指标':<22}{'基线':>8}{'当前':>8}{'容错':>8}{'变化':>8}")
    for key, label, _ in METRICS:
        before = base.get(key, 0)
        # 净值口径：当前原始值减去当前豁免条数；基线本身存的就是净值。
        now = net_metric_value(key, current.get(key, 0), allowlist)
        # 两种模式的 before/now 都是「同一份文件集」：
        #   全量模式 = 全仓库的基线 vs 当前；
        #   增量模式 = diff 文件的 base 版本 vs HEAD。
        # 所以直接相减即可，负值表示改善。
        delta = now - before
        mark = "  " if delta <= slack else " ✗"
        slack_str = f"+{slack}" if slack else ""
        print(f"{label:<22}{before:>8}{now:>8}{slack_str:>8}{delta:>+8}{mark}")
        if delta > slack:
            failures.append(
                f"{label}：{before} → {now}（+{delta}，容错 +{slack}）"
            )

    # 名单比对：数量没变，但"哪个函数长"变了，也要能看出来。
    # 增量模式下 base 是「同文件集的 base 版本」，比较同样成立。
    base_long = set(base.get("long_fn_keys", []))
    now_long = set(current.get("long_fn_keys", []))
    allowed_long = set(allowlist.get("long_fn_keys", []))
    for key in sorted(now_long - base_long - allowed_long):
        failures.append(f"新增长函数（>100 行）：{key}")
    for key in sorted(base_long - now_long):
        print(f"  ✓ 已拆掉：{key}")

    # 文件体量 ratchet：全量与 --diff 共用 evaluate_file_sizes；diff 的 base 是
    # base worktree 同文件集探针输出，全量的 base 是 quality-baseline.json。
    allowed_files = set(allowlist.get("file_size", []))
    file_failures = evaluate_file_sizes(
        current, base, slack=slack, allowed=allowed_files
    )
    over800 = current.get("files_over_800", [])
    over1200 = current.get("files_over_1200", [])
    print(
        f"文件体量：>800 行 {len(over800)} 个、>1200 行 {len(over1200)} 个"
        f"（单文件净增长容差 +{FILE_GROWTH_LINES + slack} 行；800/1200 为硬线）"
    )
    if "file_lines" not in base:
        print(
            "  注：基线为旧格式（仅 largest_files top20），逐文件增长比对只覆盖 "
            "top20；待巨石拆分落地后运行 --update 刷新，即启用全量 file_lines 比对。"
        )
    for item in file_failures:
        failures.append(item)

    print()
    if failures:
        print("质量闸门未通过：")
        for item in failures:
            print(f"  ✗ {item}")
        print()
        if slack:
            print(f"容错率 +{slack} 已用尽。")
        print("要么把改动改小，要么按 docs/code-quality-audit.md 的修法拆开。")
        print("确实无法避免时，在 docs/bench/quality-allowlist.json 登记豁免并写明理由。")
        return 1

    if slack and any(current.get(k, 0) > base.get(k, 0) for k, _, _ in METRICS):
        print(f"质量闸门通过（容错 +{slack} 内）。")
    else:
        print("质量闸门通过（没有指标变差）。")
    return 0


if __name__ == "__main__":
    sys.exit(main())
