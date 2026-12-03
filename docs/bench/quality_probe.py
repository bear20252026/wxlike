"""wxlike 代码质量体检：函数长度、嵌套、认知复杂度、魔法数字、重复块、内聚、文件体量。

刻意不依赖任何第三方库：只要 python 3.11+。
字符串/字符字面量用状态机跳过，避免正则转义把大括号数错。

口径分两类：

1. **生产代码指标**（函数长度/嵌套/认知复杂度/魔法数字/重复/内聚/生产文件体量）：
   不含 `tests/` 目录，也不含文件内 `#[cfg(test)]` 之后的模块。测试里的
   `assert_eq!(x, 250)` 不是"魔法数字"，把它算进去会让指标失去意义。
2. **测试代码体量指标**（`test_file_lines` / `test_files_over_*`）：只统计集成
   测试文件（`crates/*/tests/**/*.rs` 与仓库根 `tests/**/*.rs`）的**物理行数**，
   整份文件都是测试代码，不做 `#[cfg(test)]` 截断。测试断言强度不被本探针度量，
   这里只堵"测试巨石"（单文件几千行、无法评审、合并冲突集中）。

认知复杂度是**扁平决策点计数**（`if`/`for`/`while`/`match`/`&&`/`||`/`?`），
不是 SonarSource 那种按嵌套深度加权的认知复杂度；它用于趋势与基线 ratchet，
编译器级口径以 `clippy::cognitive_complexity`（阈值见 `clippy.toml`）为准。

模块内聚用可解释的结构代理：单文件承载的顶层 `impl` 块数（god object 信号）
与函数长度分布桶；不做语义级职责推断。

支持 `--diff` 模式：只扫 PR diff 涉及的文件，用于增量质量门禁；`--files <list>`
显式指定文件列表（质量门 base/HEAD 同文件集比较用）。
"""
import os
import re
import json
import hashlib
import collections
import pathlib
import subprocess
import sys

REPO_ROOT = pathlib.Path(__file__).resolve().parents[2]
ROOTS = ["crates", "server/src", "ui/src-tauri/src"]

# 文件体量阈值（生产代码行数，口径与函数指标一致：截到 #[cfg(test)] 之前、
# 排除独立 tests.rs）。超过即进入超阈值清单，供 quality-gate 做"只许变好"
# 的文件体量 ratchet。阈值是启发式：800 行以上评审/定位成本显著上升，1200 行
# 属于明显的巨石文件，应优先按职责拆分。
FILE_LARGE_LINES = 800
FILE_HUGE_LINES = 1200

# 集成测试文件体量阈值（物理行数，整份 tests/*.rs 都是测试代码）。与生产代码
# 共用 800/1200 两条结构线，但单独输出 test_file_lines，供质量门做测试巨石的
# 分阶段下降里程碑（见 docs/bench/quality-targets.json）。
TEST_FILE_LARGE_LINES = 800
TEST_FILE_HUGE_LINES = 1200

# 认知复杂度热点阈值（扁平决策点计数）。超过即进 cognitive_hot_keys 名单，
# 与 long_fn_keys 一样做"数量不变但换了个函数变复杂"的集合差比对。
COGNITIVE_HOT_THRESHOLD = 20

# 单文件顶层 impl 块数超过该值视为"职责混装"信号（god object 代理指标）。
COHESION_IMPL_HOT = 8

TEST_MODULE_RE = re.compile(r"^\s*#\[cfg\(test\)\]")

# 集成测试文件路径判定：仓库根 tests/**.rs，或 crates/**/tests/**.rs（crate 可在
# 分组目录下，如 crates/features/media/tests/）；但排除 crates/**/src/tests/**.rs
# （那是源码内联测试模块目录，不是集成测试目标）。
def is_integration_test_path(rel: str) -> bool:
    if not rel.endswith(".rs"):
        return False
    parts = rel.split("/")
    if parts[0] == "tests":
        return True
    if parts[0] != "crates":
        return False
    if "tests" not in parts:
        return False
    idx = parts.index("tests")
    # tests 段的上一级是 src → 源码内测试目录，排除；否则视为集成测试目录。
    return idx > 0 and parts[idx - 1] != "src"


def resolve_diff_base() -> str:
    """挑一个能代表"PR 基线"的 ref，别写死 `main...HEAD`。

    写死 `main...HEAD` 在两种环境下会失控：

    - 本地 `main` 滞后（多年没 fetch）时，merge-base 会退化成 HEAD，diff 变空
      ——门禁**静默放行**；或退化成一个无关旧点，把不相干的文件全扫进来。
    - 多 worktree 下 `main` 可能检出在别的 worktree 里，本地根本动不了它。

    CI 的 `audit` 任务在跑质量门之前会 `git fetch origin main:main`，所以那里
    `main` 是新的；本地优先 `origin/main`。`CI_BASE_SHA` 显式指定时最优先
    （与 coverage 任务 `CI_BASE_SHA` 的口径一致）。
    """
    env = os.environ.get("CI_BASE_SHA")
    if env:
        return env
    for candidate in ("origin/main", "main"):
        proc = subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", candidate],
            cwd=REPO_ROOT,
            capture_output=True,
            text=True,
        )
        if proc.returncode == 0 and proc.stdout.strip():
            return candidate
    sys.exit(
        "找不到 diff 基线：CI_BASE_SHA 未设置，origin/main 与 main 都不存在。\n"
        "先 `git fetch origin main`，或显式设 CI_BASE_SHA=<merge-base sha>。"
    )


def diff_files() -> set[str]:
    """拿到 PR diff 涉及的文件列表。基线挑选见 `resolve_diff_base`。"""
    base = resolve_diff_base()
    proc = subprocess.run(
        ["git", "diff", "--name-only", f"{base}...HEAD"],
        cwd=REPO_ROOT,
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        # 返回空集 = 门禁静默放行，比报错危险得多
        sys.exit(f"git diff {base}...HEAD 失败：{proc.stderr.strip()[-500:]}")
    out = proc.stdout.strip()
    # 空 diff 要返回空集：`"".split("\n")` 会给出 `[""]`，扫描面变成"1 个名字
    # 为空的文件"，比 0 个更难排查。
    return set(out.split("\n")) if out else set()


def selected_only():
    """``--diff`` 或 ``--files`` 指定的文件集合；都没有则 ``None``（全量）。

    ``--files <listfile>``：只扫指定文件列表（一行一个 repo 相对路径）。质量门
    diff 模式用它把**同一份列表**分别喂给 base 与 HEAD，做同文件集比较——这是
    增量门禁能真正拦住退化的前提。
    """
    only = diff_files() if "--diff" in sys.argv else None
    if "--files" in sys.argv:
        idx = sys.argv.index("--files")
        if idx + 1 < len(sys.argv):
            txt = pathlib.Path(sys.argv[idx + 1]).read_text(encoding="utf-8")
            only = {p.strip() for p in txt.splitlines() if p.strip()}
    return only


def rust_files():
    """生产 .rs 文件（排除 ``/tests/`` 与独立 ``tests.rs``），支持 ``--diff/--files``。"""
    only = selected_only()
    for root in ROOTS:
        for dp, _dn, fn in os.walk(root):
            if any(s in dp for s in ("target", "node_modules", ".git")):
                continue
            for f in fn:
                if not f.endswith(".rs"):
                    continue
                p = os.path.join(dp, f).replace("\\", "/")
                if "/tests/" in p:
                    continue
                if only is not None and p not in only:
                    continue
                yield p


def test_rust_files():
    """集成测试 .rs 文件：``crates/*/tests/**`` 与仓库根 ``tests/**``。

    与生产扫描分开：生产指标排除 ``/tests/``，测试体量指标只看这里。整份文件都是
    测试代码，按物理行数统计（不做 ``#[cfg(test)]`` 截断）。同样支持
    ``--diff/--files``，质量门 diff 模式据此对同一份测试文件集做 base/HEAD 比较。
    """
    only = selected_only()
    found: list[str] = []
    for base in ("crates", "tests"):
        base_path = pathlib.Path(base)
        if not base_path.exists():
            continue
        for path in base_path.rglob("*.rs"):
            rel = path.as_posix()
            if "target" in path.parts or "node_modules" in path.parts or ".git" in path.parts:
                continue
            if not is_integration_test_path(rel):
                continue
            if only is not None and rel not in only:
                continue
            found.append(rel)
    return sorted(found)


def production_lines(path):
    """生产代码的行：截到第一个 `#[cfg(test)]` 之前。

    独立测试文件（`src/**/tests.rs`）没有内联的 `#[cfg(test)]` 标记，
    但整份文件都是测试代码；按文件名直接排除，避免把断言里的数字和
    重复的测试夹具算进生产指标。
    """
    if path.endswith("/tests.rs"):
        return []
    try:
        lines = open(path, encoding="utf-8").read().splitlines()
    except Exception:
        return []
    for i, line in enumerate(lines):
        if TEST_MODULE_RE.match(line):
            return lines[:i]
    return lines


def strip_code(line):
    """去掉行注释与字符串/字符字面量内容，只留结构性字符。"""
    out = []
    i = 0
    n = len(line)
    in_str = False
    in_char = False
    while i < n:
        c = line[i]
        if in_str:
            if c == "\\":
                i += 2
                continue
            if c == '"':
                in_str = False
            i += 1
            continue
        if in_char:
            if c == "\\":
                i += 2
                continue
            if c == "'":
                in_char = False
            i += 1
            continue
        if c == '"':
            in_str = True
            i += 1
            continue
        if c == "'":
            # 区分生命周期 'a 与字符字面量 'x'
            if i + 2 < n and line[i + 2] == "'":
                in_char = True
                i += 1
                continue
            i += 1
            continue
        if c == "/" and i + 1 < n and line[i + 1] == "/":
            break
        out.append(c)
        i += 1
    return "".join(out)


fn_re = re.compile(
    r"^(\s*)(?:pub(?:\([^)]*\))?\s+)?(?:default\s+)?(?:const\s+)?(?:async\s+)?"
    r"(?:unsafe\s+)?(?:extern\s+\"[^\"]*\"\s+)?fn\s+(\w+)"
)

# 认知复杂度（扁平决策点计数）：if 覆盖 `if` 与 `else if`；for/while/match 各计
# 一次；&& / || 每个布尔连接符计一次；? 错误传播计一次。刻意不做嵌套加权——
# 嵌套深度已由 nest 指标单独度量，两者互补，口径都能在 --explain 里讲清。
COGNITIVE_RE = re.compile(r"\b(?:if|for|while|match)\b|&&|\|\||\?")

# 顶层 impl 块（列 0 起始，避免把函数签名里的 `impl Trait` 误算成实现块）。
IMPL_RE = re.compile(r"^(?:pub(?:\([^)]*\))?\s+)?impl\b")


def cognitive_points(body: str) -> int:
    """统计函数体的扁平决策点数（字符串/注释已由 strip_code 剔除）。"""
    total = 0
    for line in body.splitlines():
        total += len(COGNITIVE_RE.findall(strip_code(line)))
    return total


fns = []
files_info = []
impl_blocks: dict[str, int] = {}
for path in rust_files():
    lines = production_lines(path)
    if not lines:
        continue
    files_info.append((path, len(lines)))
    impl_blocks[path] = sum(1 for ln in lines if IMPL_RE.match(ln))
    i = 0
    while i < len(lines):
        m = fn_re.match(lines[i])
        if not m:
            i += 1
            continue
        name = m.group(2)
        j = i
        decl_only = False
        while j < len(lines):
            code = strip_code(lines[j])
            if "{" in code:
                break
            # trait 里的方法声明没有函数体（行尾 `;`）：它不是函数，别把它和
            # 后面 impl 的方法体拼成一条假的超长函数。
            if ";" in code and j > i:
                decl_only = True
                break
            if ";" in code and j == i and "{" not in code:
                decl_only = True
                break
            j += 1
        if decl_only or j >= len(lines):
            i += 1
            continue
        depth = 0
        started = False
        maxdepth = 0
        end = j
        for k in range(j, min(len(lines), j + 5000)):
            code = strip_code(lines[k])
            for ch in code:
                if ch == "{":
                    depth += 1
                    started = True
                    maxdepth = max(maxdepth, depth)
                elif ch == "}":
                    depth -= 1
            if started and depth <= 0:
                end = k
                break
        body = "\n".join(lines[i:end + 1])
        fns.append({
            "file": path,
            "name": name,
            "line": i + 1,
            "len": end - i + 1,
            "nest": max(0, maxdepth - 1),
            "cognitive": cognitive_points(body),
            "sql": bool(re.search(r"\b(SELECT|INSERT INTO|UPDATE .* SET|DELETE FROM)\b", body)),
            "http": ("StatusCode" in body or "Json(" in body or "HeaderMap" in body),
            "io": ("std::fs::" in body or "File::" in body),
            "pub": bool(re.match(r"\s*pub\b", lines[i])),
        })
        i = end + 1

# 魔法数字：两位以上、非 0/1/10/100/1000、且不在 const/static 行
num_re = re.compile(r"(?<![\w.])(\d{2,})(?![\w.])")
BORING = {0, 1, 2, 10, 16, 100, 1000, 24, 60, 3600, 1024, 255,
          200, 201, 202, 206, 400, 401, 403, 404, 409, 416, 422, 429, 500, 502}
magic = collections.Counter()
magic_sites = collections.defaultdict(list)
for path in rust_files():
    lines = production_lines(path)
    for n, line in enumerate(lines, 1):
        s = line.strip()
        if s.startswith("//"):
            continue
        is_const = bool(re.match(r"(pub(\([^)]*\))?\s+)?(const|static)\b", s))
        if is_const:
            continue
        for mm in num_re.finditer(strip_code(line)):
            v = int(mm.group(1))
            if v in BORING:
                continue
            magic[v] += 1
            if len(magic_sites[v]) < 5:
                magic_sites[v].append(f"{path}:{n}")

# 重复块：8 行窗口，跨文件比对（同文件内重复另算）
win = 8
# 导入/模块前导声明：拆目录模块后，多个子文件会机械复制同一段 use/mod///! 头。
# 这是 Rust 模块组织的常态（改 crate 路径一次全局替换），不是"改一处要改二十处"的
# 逻辑重复。判定"纯样板窗口"时把这些行剔除；若剔除后只剩一个声明开头部（例如导入块
# 末尾的 `impl MediaService {`），也视为前导样板。注意：只要窗口里含可执行语句/表达式
# （let、函数调用、SQL、字段映射、闭包等），就一律保留——不能借"样板"之名掩盖抄录的
# 业务逻辑。函数签名/结构体字段等声明镜像不在此过滤范围内，仍计入并交由人工判断。
_BOILERPLATE_LINE_RE = re.compile(r"^(?:use|pub\s+use|mod|pub\s+mod|extern\s+crate)\b")
_DECL_OPENER_RE = re.compile(
    r"^(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:fn|impl|struct|enum|trait|union|type|const|static)\b.*\{\s*$"
)


def is_boilerplate_window(chunk: list[str]) -> bool:
    """8 行窗口是否仅由导入/模块前导样板构成（不含可执行逻辑）。"""
    code_lines: list[str] = []
    for line in chunk:
        s = line.strip()
        if not s or s.startswith(("//", "/*", "*")):
            continue
        if _BOILERPLATE_LINE_RE.match(s):
            continue
        code_lines.append(s)
    if not code_lines:
        return True
    # 仅剩一个声明开头部（如导入块末尾的 `impl X {`），没有任何语句/字段/表达式。
    if len(code_lines) == 1 and _DECL_OPENER_RE.match(code_lines[0]):
        return True
    return False


seen = {}
dups = []
for path in rust_files():
    raw = production_lines(path)
    norm = [re.sub(r"\s+", " ", l).strip() for l in raw]
    for i in range(0, max(0, len(norm) - win)):
        chunk = [l for l in norm[i:i + win] if l and not l.startswith("//")]
        if len(chunk) < win - 1:
            continue
        # 纯导入/模块前导样板（含紧跟导入块的单个声明开头部）不计跨文件重复。
        if is_boilerplate_window(chunk):
            continue
        h = hashlib.md5("\n".join(chunk).encode()).hexdigest()
        if h in seen and seen[h][0] != path:
            dups.append([seen[h], [path, i + 1]])
        elif h not in seen:
            seen[h] = [path, i + 1]

# 依赖图（区分生产依赖与 dev 依赖：反向边在测试里是正常的，不算架构缺陷）
deps = {}
dev_deps = {}
for crate in sorted(os.listdir("crates")):
    tom = os.path.join("crates", crate, "Cargo.toml")
    if not os.path.exists(tom):
        continue
    txt = open(tom, encoding="utf-8").read()
    dev_part = txt.split("[dev-dependencies]")[1] if "[dev-dependencies]" in txt else ""
    prod_part = txt.split("[dev-dependencies]")[0]
    deps[crate] = sorted(set(re.findall(r"wxlike-(\w+)\s*=\s*\{\s*path", prod_part)))
    dev_deps[crate] = sorted(set(re.findall(r"wxlike-(\w+)\s*=\s*\{\s*path", dev_part)))

# 集成测试文件体量（物理行数，整份 tests/*.rs 都是测试代码）。独立于生产 file_lines，
# 供质量门对"测试巨石"做 ratchet + 分阶段下降里程碑。
test_file_lines: dict[str, int] = {}
for tpath in test_rust_files():
    try:
        with open(tpath, encoding="utf-8") as tf:
            test_file_lines[tpath] = len(tf.read().splitlines())
    except OSError:
        continue
test_files_over_800 = sorted(
    [[p, n] for p, n in test_file_lines.items() if n > TEST_FILE_LARGE_LINES],
    key=lambda x: -x[1],
)
test_files_over_1200 = sorted(
    [[p, n] for p, n in test_file_lines.items() if n > TEST_FILE_HUGE_LINES],
    key=lambda x: -x[1],
)

# 认知复杂度 / 内聚聚合（函数级与文件级）。
cognitive_values = [r["cognitive"] for r in fns]
cognitive_total = sum(cognitive_values)
cognitive_max = max(cognitive_values, default=0)
count_cognitive_gt20 = sum(1 for r in fns if r["cognitive"] > COGNITIVE_HOT_THRESHOLD)
cognitive_hot_keys = sorted(
    f"{r['file']}::{r['name']}" for r in fns if r["cognitive"] > COGNITIVE_HOT_THRESHOLD
)
fn_len_buckets = {
    "le30": sum(1 for r in fns if r["len"] <= 30),
    "31_60": sum(1 for r in fns if 30 < r["len"] <= 60),
    "61_100": sum(1 for r in fns if 60 < r["len"] <= 100),
    "gt100": sum(1 for r in fns if r["len"] > 100),
}
fn_len_max = max((r["len"] for r in fns), default=0)
impl_values = list(impl_blocks.values())
impl_blocks_total = sum(impl_values)
impl_blocks_max = max(impl_values, default=0)
cohesion_impl_gt8 = sum(1 for n in impl_values if n > COHESION_IMPL_HOT)
impl_blocks_per_file = {p: n for p, n in sorted(impl_blocks.items()) if n > 0}

report = {
    "total_files": len(files_info),
    "total_lines": sum(f[1] for f in files_info),
    "fn_total": len(fns),
    "count_len_gt30": sum(1 for r in fns if r["len"] > 30),
    "count_len_gt60": sum(1 for r in fns if r["len"] > 60),
    "count_len_gt100": sum(1 for r in fns if r["len"] > 100),
    "count_nest_gt3": sum(1 for r in fns if r["nest"] > 3),
    "count_mixed_sql_http": sum(1 for r in fns if r["sql"] and r["http"]),
    # 认知复杂度（扁平决策点计数）：总量/峰值/超阈值函数数 + 名称名单。
    "cognitive_total": cognitive_total,
    "cognitive_max": cognitive_max,
    "count_cognitive_gt20": count_cognitive_gt20,
    "cognitive_hot_keys": cognitive_hot_keys,
    # 函数长度分布桶（与 count_len_* 同源，便于看长尾结构）。
    "fn_len_buckets": fn_len_buckets,
    "fn_len_max": fn_len_max,
    # 模块内聚代理：顶层 impl 块总量/单文件峰值/超阈值文件数 + 逐文件映射。
    "impl_blocks_total": impl_blocks_total,
    "impl_blocks_max": impl_blocks_max,
    "cohesion_impl_gt8": cohesion_impl_gt8,
    "impl_blocks_per_file": impl_blocks_per_file,
    # 闸门用总量：top-20 只是展示，判断"有没有变差"要看全部
    "magic_total": sum(magic.values()),
    "magic_unique": len(magic),
    # 超长函数的"身份证"：数量不变但换了个函数变长，也要能看出来
    "long_fn_keys": sorted(
        f"{r['file']}::{r['name']}" for r in fns if r["len"] > 100
    ),
    "deep_fn_keys": sorted(
        f"{r['file']}::{r['name']}" for r in fns if r["nest"] > 3
    ),
    # 文件体量：file_lines 是**全量** 文件→生产行数映射（ratchet 逐文件比较的
    # 唯一真相）；largest_files 保留 top20 仅作终端展示，历史基线也只有它。
    "file_lines": dict(sorted(files_info, key=lambda x: x[0])),
    "files_over_800": sorted(
        [[p, n] for p, n in files_info if n > FILE_LARGE_LINES], key=lambda x: -x[1]
    ),
    "files_over_1200": sorted(
        [[p, n] for p, n in files_info if n > FILE_HUGE_LINES], key=lambda x: -x[1]
    ),
    "prod_files_over_800": len([1 for _p, n in files_info if n > FILE_LARGE_LINES]),
    "prod_files_over_1200": len([1 for _p, n in files_info if n > FILE_HUGE_LINES]),
    "largest_files": sorted(files_info, key=lambda x: -x[1])[:20],
    # 集成测试文件体量（物理行数）：test_file_lines 全量映射，test_files_over_* 清单。
    "test_file_count": len(test_file_lines),
    "test_total_lines": sum(test_file_lines.values()),
    "test_file_lines": dict(sorted(test_file_lines.items())),
    # 列表供终端展示/逐文件 ratchet；_count 标量供 METRICS 净值与里程碑。
    "test_files_over_800": test_files_over_800,
    "test_files_over_1200": test_files_over_1200,
    "test_files_over_800_count": len(test_files_over_800),
    "test_files_over_1200_count": len(test_files_over_1200),
    "long_fns": sorted([r for r in fns if r["len"] > 60], key=lambda r: -r["len"])[:35],
    "deep_fns": sorted([r for r in fns if r["nest"] > 3], key=lambda r: (-r["nest"], -r["len"]))[:25],
    "mixed_fns": sorted([r for r in fns if r["sql"] and r["http"]], key=lambda r: -r["len"])[:20],
    "magic_top": magic.most_common(20),
    "magic_sites": {str(k): magic_sites[k] for k, _ in magic.most_common(20)},
    "dup_windows": len(dups),
    "dup_sample": dups[:12],
    "deps": deps,
    "dev_deps": dev_deps,
}
print(json.dumps(report, ensure_ascii=False, indent=1))
