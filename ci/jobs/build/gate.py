#!/usr/bin/env python3
"""Aggregate the required jobs into one merge-blocking check.

``gate`` always runs. ``success`` is green. ``skipped`` is green ONLY when the
skip is *explained*: either the job's C0 select output is false (path-selected
skip), or the job is registered in ``policy/disabled-jobs.json`` (a declared
retirement). An *unexplained* skip is red — this closes the hole where a job
set to ``if: false`` silently passed as green forever (2026-11-16 audit).

The result set is a whitelist, not a blacklist, because GitHub keeps inventing
result strings: ``abandoned`` is what ``needs`` reports when one matrix leg is
cancelled, and a blacklist of ``failure``/``cancelled`` let a build that never
finished (``native (macos-latest)``, 2026-10-26) pass as green.

Inputs (env): ``NEEDS_JSON`` = toJSON(needs) (job→result); ``SELECT_JSON`` =
toJSON(needs.select.outputs) (C0 path-selection flags). The retirement ledger
is read from disk. ``check_pins.py`` statically enforces that every ``if: false``
job is ledgered; this runtime check enforces that every *observed* skip is
explained. Together they make "green" mean "verified or explicitly retired".
"""

from __future__ import annotations

import json
import os
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]

GREEN_RESULTS = {"success", "skipped"}


def load_disabled() -> set[str]:
    """Retired job names (fail-closed: a malformed ledger is an error, not a pass)."""
    path = ROOT / "ci/jobs/policy/disabled-jobs.json"
    data = json.loads(path.read_text(encoding="utf-8"))
    return {entry["job"] for entry in data.get("disabled", [])}


# R3（第二轮审计 §3）：选路标志**从工作流自动提取**，不再手工镜像。
# 手工表两次漂移（web-v2/desktop-package 漏映射、unwrap 漏 contract），
# 证明"人记得同步"不可靠。真实事实源是 generated/ci.yml 里每个作业的
# `if:` 表达式——gate 与作业条件同源，漂移在结构上不可能。
# 下面的静态表仅作**兜底**（工作流文件缺失/解析失败时用），并由
# test_ci 的对账测试保证兜底表与真实条件一致（兜底也不许漂移）。
_FALLBACK_SELECT_FLAGS = {
    "fmt": ["rust"],
    "clippy": ["rust"],
    "test": ["rust"],
    "native": ["rust", "full_tier"],
    "doc": ["rust", "full_tier"],
    "wasm": ["rust", "full_tier"],
    "wasm-browser": ["rust", "full_tier"],
    "unwrap": ["rust", "contract"],
    "coverage": ["rust", "contract", "full_tier"],
    # 优化 5：原单 audit job 拆为纯 Python 快守卫（rust||ci）与 cargo 重审计（rust）。
    "audit-python": ["rust", "ci"],
    "audit-rust": ["rust"],
    "contract": ["contract", "rust"],
    "ui": ["ui", "desktop"],
    "web-v2": ["ui"],
    "desktop": ["desktop", "ui", "full_tier"],
    "desktop-package": ["desktop", "ui", "full_tier"],
    "image": ["rust", "ci", "full_tier"],
    "ingest-image": ["rust", "ci", "full_tier"],
    "e2e": ["rust", "ci", "full_tier"],
    "pg-migration": ["rust", "full_tier"],
    "pg-integration": ["rust"],
    "pg-fullstack": ["rust"],
    "redis-integration": ["rust"],
    "performance": ["rust", "ci", "full_tier"],
    # 原生移动端作业（2026-12-19 起带 job 级 if: mobile || full_tier）：
    # docs-only / 纯 CI 元数据 PR 上被路径选路跳过，不再恒跑 Gradle/Kotlin 构建。
    "mobile-android": ["mobile", "full_tier"],
    "mobile-ios": ["mobile", "full_tier"],
    # P2-8：flutter / android / ios 三个 Flutter 出包作业已随 apps/mobile 归档到
    # archive/flutter-mobile 而删除（含 disabled-jobs.json 台账条目），不再走选路判定。
}

_SELECT_FLAG_RE = None  # lazy compile


def job_select_flags() -> dict[str, list[str]]:
    """从 generated/ci.yml 提取每个作业的 select 驱动标志（真实事实源）。

    只认 ``needs.select.outputs.<flag>`` 引用；if:false / 无 if 的作业不在
    表里（前者走退役台账，后者视为恒跑）。解析失败 → 退回静态兜底表并
    打印警告（fail-closed 方向：兜底表若也缺该作业，跳过仍判未解释）。
    """
    global _SELECT_FLAG_RE
    import re

    if _SELECT_FLAG_RE is None:
        _SELECT_FLAG_RE = re.compile(r"needs\.select\.outputs\.(\w+)")
    path = ROOT / "ci/jobs/generated/ci.yml"
    try:
        import yaml

        workflow = yaml.safe_load(path.read_text(encoding="utf-8"))
        flags: dict[str, list[str]] = {}
        for name, job in (workflow.get("jobs") or {}).items():
            expr = job.get("if")
            if not isinstance(expr, str):
                continue
            found = sorted(set(_SELECT_FLAG_RE.findall(expr)))
            if found:
                flags[name] = found
        if flags:
            return flags
        print("WARNING no select flags parsed from ci.yml; using fallback table", file=sys.stderr)
    except Exception as exc:  # noqa: BLE001 — 兜底路径要宽捕获
        print(f"WARNING cannot parse ci.yml select flags ({exc}); using fallback table", file=sys.stderr)
    return dict(_FALLBACK_SELECT_FLAGS)


# ---------------------------------------------------------------------------
# GitHub Actions `if:` 表达式的小型词法 + 递归下降解析器（优化 8②）。
#
# 旧实现用字符串启发式（`"full_tier" in expr and "||" in expr and "&&" not in expr`）
# 判断 full_tier 是否处在顶层 OR 组；它无法区分 `a || (b && full_tier)` 与
# `(a || b) && full_tier`，也会被括号/嵌套骗过。这里真正解析语法树：
#
#   expr     := or_expr
#   or_expr  := and_expr (`||` and_expr)*
#   and_expr := not_expr (`&&` not_expr)*
#   not_expr := `!` not_expr | primary
#   primary  := `(` expr `)` | comparison
#   comparison := atom (`==` | `!=` atom)?
#   atom     := 字符串 | 标识符（含 `needs.select.outputs.<flag>` 点路径）| 函数调用
#
# 无法识别的语法抛 IfExprParseError；调用方对「含 select 标志却解析失败」走
# fail-closed（不把 observed skip 解释为路径选择），而不是误判成合法 OR 跳过。
# ---------------------------------------------------------------------------


class IfExprParseError(ValueError):
    """`if:` 表达式无法被本解析器识别（fail-closed 方向）。"""


_TOKEN_SPEC = [
    ("WS", r"\s+"),
    ("OP", r"&&|\|\||==|!=|[!(),]"),
    ("STRING", r"'(?:[^'\\]|\\.)*'|\"(?:[^\"\\]|\\.)*\""),
    ("IDENT", r"[A-Za-z_][A-Za-z0-9_.]*"),
    ("NUMBER", r"\d+"),
]
_TOKEN_RE = re.compile("|".join(f"(?P<{name}>{pattern})" for name, pattern in _TOKEN_SPEC))


def _tokenize_if_expr(expr: str) -> list[tuple[str, str]]:
    text = expr.strip()
    # 容忍 `${{ ... }}` 包裹（generated 产物通常已去掉，这里仅作健壮性）。
    if text.startswith("${{") and text.endswith("}}"):
        text = text[3:-2].strip()
    tokens: list[tuple[str, str]] = []
    pos = 0
    while pos < len(text):
        match = _TOKEN_RE.match(text, pos)
        if not match:
            raise IfExprParseError(f"unexpected character at {pos}: {text[pos:pos + 20]!r}")
        if match.lastgroup != "WS":
            tokens.append((match.lastgroup, match.group()))
        pos = match.end()
    return tokens


class _IfExprParser:
    def __init__(self, tokens: list[tuple[str, str]]):
        self.tokens = tokens
        self.pos = 0

    def peek(self) -> tuple[str, str] | None:
        return self.tokens[self.pos] if self.pos < len(self.tokens) else None

    def next(self) -> tuple[str, str]:
        tok = self.peek()
        if tok is None:
            raise IfExprParseError("unexpected end of expression")
        self.pos += 1
        return tok

    def expect_op(self, value: str) -> None:
        tok = self.next()
        if tok[0] != "OP" or tok[1] != value:
            raise IfExprParseError(f"expected {value!r}, got {tok!r}")

    def parse(self):
        node = self.parse_or()
        if self.peek() is not None:
            raise IfExprParseError(f"trailing tokens after expression: {self.peek()!r}")
        return node

    def parse_or(self):
        node = self.parse_and()
        while self.peek() == ("OP", "||"):
            self.next()
            node = ("or", [node, self.parse_and()])
        return node

    def parse_and(self):
        node = self.parse_not()
        while self.peek() == ("OP", "&&"):
            self.next()
            node = ("and", [node, self.parse_not()])
        return node

    def parse_not(self):
        if self.peek() == ("OP", "!"):
            self.next()
            return ("not", self.parse_not())
        return self.parse_primary()

    def parse_primary(self):
        if self.peek() == ("OP", "("):
            self.next()
            node = self.parse_or()
            self.expect_op(")")
            return node
        return self.parse_comparison()

    def parse_comparison(self):
        left = self.parse_atom()
        tok = self.peek()
        if tok is not None and tok[0] == "OP" and tok[1] in ("==", "!="):
            self.next()
            right = self.parse_atom()
            return ("cmp", tok[1], left, right)
        return left

    def parse_atom(self):
        kind, value = self.next()
        if kind == "STRING":
            return ("lit", value[1:-1])
        if kind == "NUMBER":
            return ("lit", value)
        if kind == "IDENT":
            # 函数调用：ident(...)（GitHub 内置 contains/startsWith/always 等）。
            if self.peek() == ("OP", "("):
                self.next()
                args = []
                if self.peek() != ("OP", ")"):
                    args.append(self.parse_or())
                    while self.peek() == ("OP", ","):
                        self.next()
                        args.append(self.parse_or())
                self.expect_op(")")
                return ("call", value, args)
            return ("ident", value)
        raise IfExprParseError(f"unexpected token {(kind, value)!r}")


def parse_if_expr(expr: str):
    """Parse a GitHub Actions ``if:`` string into an AST tuple tree.

    Node shapes: ``("or", [l, r])`` / ``("and", [l, r])`` / ``("not", n)`` /
    ``("cmp", op, l, r)`` / ``("ident", name)`` / ``("lit", value)`` /
    ``("call", name, args)``. Raises :class:`IfExprParseError` on unsupported syntax.
    """
    return _IfExprParser(_tokenize_if_expr(expr)).parse()


def ast_contains_ident(node, name: str) -> bool:
    """Whether an AST subtree references ``name`` (bare or dotted suffix)."""
    if not isinstance(node, tuple):
        return False
    tag = node[0]
    if tag == "ident":
        return node[1] == name or node[1].endswith("." + name)
    if tag in ("or", "and"):
        return any(ast_contains_ident(child, name) for child in node[1])
    if tag == "not":
        return ast_contains_ident(node[1], name)
    if tag == "cmp":
        return ast_contains_ident(node[2], name) or ast_contains_ident(node[3], name)
    if tag == "call":
        return any(ast_contains_ident(arg, name) for arg in node[2])
    return False


def _or_arm_has_top_level_full_tier(node) -> bool:
    """单个 OR 直接分支的顶层是否出现 ``full_tier``。

    OR 满足结合律：嵌套 ``or`` 臂等价展平，继续向内找；但 ``and`` 会把该臂
    整体门控住（``a || (b && full_tier)`` 里的 full_tier 受 AND 约束，不是顶层
    OR 析取项），因此遇到 ``and`` 直接判 False，不穿过它递归。
    """
    if not isinstance(node, tuple):
        return False
    tag = node[0]
    if tag == "or":
        return any(_or_arm_has_top_level_full_tier(child) for child in node[1])
    if tag == "and":
        return False
    return ast_contains_ident(node, "full_tier")


def full_tier_is_top_level_or(ast) -> bool:
    """``full_tier`` 是否处在表达式顶层 OR 组（根为 OR，且在某个直接 OR 分支顶层）。

    ``full_tier == 'true' || (a == 'true' && b == 'true')`` → True（full_tier 是
    左侧直接 OR 分支）；``a == 'true' || (b == 'true' && full_tier == 'true')`` →
    False（full_tier 被包在 AND 分支里，不是顶层 OR 析取项）；
    ``(a == 'true' || b == 'true') && full_tier == 'true'`` → False（根为 AND 门）。
    """
    if not (isinstance(ast, tuple) and ast[0] == "or"):
        return False
    return any(_or_arm_has_top_level_full_tier(arm) for arm in ast[1])


def job_if_exprs() -> dict[str, str]:
    """每个作业的原始 ``if:`` 字符串（真实事实源）；文件缺失/解析失败返回 ``{}``。"""
    path = ROOT / "ci/jobs/generated/ci.yml"
    try:
        import yaml

        workflow = yaml.safe_load(path.read_text(encoding="utf-8"))
        return {
            name: job["if"]
            for name, job in (workflow.get("jobs") or {}).items()
            if isinstance(job.get("if"), str)
        }
    except Exception:  # noqa: BLE001 — 与 job_select_flags 相同的兜底方向
        return {}


# 兜底：generated/ci.yml 缺失/解析失败时，full_tier 顶层 OR 形式的作业集合。
# 与 _FALLBACK_SELECT_FLAGS 中 mobile-android/mobile-ios 的 `mobile || full_tier` 一致。
_FALLBACK_FULL_TIER_OR = {"mobile-android", "mobile-ios"}


def job_full_tier_or_flags() -> set[str]:
    """从 generated/ci.yml 用 AST 判断把 ``full_tier`` 放进顶层 OR 组的作业。

    mobile-android / mobile-ios 的 ``mobile == 'true' || full_tier == 'true'`` 属此形式；
    文件级解析失败时退回 :data:`_FALLBACK_FULL_TIER_OR`。单个作业表达式解析失败按
    「非 OR」保守处理（不进入本集合）；``select_skips_job`` 对含 select 标志却解析失败
    的表达式另有 fail-closed 处理（不把 skip 解释为路径选择）。
    """
    exprs = job_if_exprs()
    if not exprs:
        return set(_FALLBACK_FULL_TIER_OR)
    found: set[str] = set()
    for name, expr in exprs.items():
        try:
            ast = parse_if_expr(expr)
        except IfExprParseError:
            continue
        if full_tier_is_top_level_or(ast):
            found.add(name)
    return found


# 兼容旧名（测试与外部引用）：动态提取，不再是死表。
JOB_SELECT_FLAGS = job_select_flags()
JOB_IF_EXPRS = job_if_exprs()
JOB_FULL_TIER_OR = job_full_tier_or_flags()


def select_skips_job(name: str, select: dict) -> bool:
    """Whether C0 path-selection deselects this job.

    A job is path-skipped only if **all** its driving select flags are explicitly
    false (mirrors the `if: a == 'true' || b == 'true'` condition). Unknown jobs
    are NOT assumed path-skipped, so an unexplained skip stays red.
    """
    domain = name.split(" ")[0].split("(")[0].strip()
    flags = JOB_SELECT_FLAGS.get(domain)
    if not flags:
        return False
    # 优先用 AST 对该作业真实 if 表达式做结构判定（优化 8②）；无表达式（兜底表
    # 模式，generated/ci.yml 缺失）时退回模块级 JOB_FULL_TIER_OR 集合。
    expr = JOB_IF_EXPRS.get(domain)
    if expr is not None:
        try:
            ast = parse_if_expr(expr)
        except IfExprParseError:
            # fail-closed：作业条件无法解析时，不把 observed skip 解释为路径选择
            # （gate 判红），避免未知语法被误判成合法 OR 跳过。
            return False
        full_tier_or = full_tier_is_top_level_or(ast)
    else:
        full_tier_or = domain in JOB_FULL_TIER_OR
    if "full_tier" in flags and not full_tier_or:
        # `full_tier` 是既有深作业的全局 AND 门：显式 "false" 单独即可解释跳过
        # （快车道 / docs-only）。
        if select.get("full_tier") == "false":
            return True
        # When full_tier is open ("true") or absent it does NOT by itself satisfy the
        # job's domain OR group: the remaining flags are ORed, mirroring
        # `(rust || ci) && full_tier`. This matters for the coarse PR gate, where
        # full_tier=true but e.g. desktop/ui may still be false for a rust-only PR.
        domain_flags = [flag for flag in flags if flag != "full_tier"]
        if not domain_flags:
            # Pure tier gate (no domain OR group): an open full_tier means run.
            return select.get("full_tier") != "true"
    else:
        # OR 组：纯域标志作业，以及把 full_tier 放进顶层 OR 的 mobile-android /
        # mobile-ios（`if: mobile == 'true' || full_tier == 'true'`）。任一标志
        # 为 true 即本应运行（不是路径跳过）；全部非 true 才是合法跳过。
        domain_flags = flags
    for flag in domain_flags:
        value = select.get(flag)
        if isinstance(value, str) and value.lower() == "true":
            return False  # 任一域标志为 true → 作业本应运行，不是路径跳过
    return True


def main() -> int:
    required = json.loads((ROOT / "ci/jobs/policy/required-checks.json").read_text(encoding="utf-8"))["required"]
    needs = json.loads(os.environ.get("NEEDS_JSON", "{}"))
    select = json.loads(os.environ.get("SELECT_JSON", "{}"))
    disabled = load_disabled()

    missing = [name for name in required if name != "gate" and name not in needs]
    not_green = {name: data.get("result") for name, data in needs.items() if data.get("result") not in GREEN_RESULTS}

    path_skipped, retired, unexplained = [], [], []
    for name, data in needs.items():
        if data.get("result") != "skipped":
            continue
        if name in disabled:
            retired.append(name)
        elif select_skips_job(name, select):
            path_skipped.append(name)
        else:
            unexplained.append(name)

    print("C0-C11 gate")
    for name in sorted(needs):
        print(f"  {name}: {needs[name].get('result')}")
    if path_skipped:
        print(f"  path-selected skips: {', '.join(sorted(path_skipped))}")
    if retired:
        print(f"  declared retirements (disabled-jobs.json): {', '.join(sorted(retired))}")
    if missing:
        print(f"ERROR required jobs absent from gate.needs: {sorted(missing)}", file=sys.stderr)
    if not_green:
        print(f"ERROR required jobs are not green (only success/skipped pass): {sorted(not_green.items())}", file=sys.stderr)
    if unexplained:
        print(
            f"ERROR unexplained skips (neither path-selected nor ledgered): {sorted(unexplained)}. "
            "Register a permanent retirement in ci/jobs/policy/disabled-jobs.json or fix the job.",
            file=sys.stderr,
        )
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as fh:
            fh.write("### C0-C11 gate\n\n| job | result |\n|---|---|\n")
            for name in sorted(needs):
                fh.write(f"| `{name}` | {needs[name].get('result')} |\n")
            if missing:
                fh.write(f"\n**Missing required jobs:** {', '.join(missing)}\n")
            if unexplained:
                fh.write(f"\n**Unexplained skips:** {', '.join(unexplained)}\n")
    if missing or not_green or unexplained:
        return 1
    print("gate: passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
