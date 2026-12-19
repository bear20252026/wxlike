#!/usr/bin/env python3
"""#53 防回潮：统计非测试生产代码里的 unwrap()/expect()，并与基线做 diff。

背景见 `docs/archive/audit-progress.md` 与 issue #53。逐处清理完不等于以后不会长回来：
下一轮并行开发只要在请求路径上顺手写一个 `unwrap()`，计数就会原样反弹。
这个脚本负责把反弹**看见**——默认非阻断，计数回潮时退出码仍是 0：

- 只统计生产代码：`crates/*/src`、`server/src`、`ui/src-tauri/src`；
  跳过 `tests/`、`examples/`、`benches/`、独立 `tests.rs` 与 `#[cfg(test)]` 修饰的整项。
- cfg 谓词要**求值**，不能见到 test 就当测试：`#[cfg(not(test))]` 是生产代码，
  `#[cfg(any(test, feature = "x"))]` 也可能在生产构建里编进来。
- 基线在 `scripts/unwrap-baseline.json`，**只许单向下降**：`--update` 拒绝写回更大的总数。
- CI 里跑 `--details` 并把输出贴到 PR 评论；要接硬闸门时加 `--fail-on-increase`。

用法：
    python scripts/count_unwraps.py                     # 计数 + 与基线 diff
    python scripts/count_unwraps.py --details           # 附带各 crate 明细与回潮行号
    python scripts/count_unwraps.py --json              # 机器可读
    python scripts/count_unwraps.py --update            # 计数下降后收紧基线
    python scripts/count_unwraps.py --fail-on-increase  # 有回潮时退出 1
"""

from __future__ import annotations

import argparse
import collections
import json
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
BASELINE = ROOT / "scripts" / "unwrap-baseline.json"
ROOTS = ["crates", "server/src", "ui/src-tauri/src"]
SKIP_DIRS = {"target", "node_modules", ".git", "tests", "examples", "benches"}

# 文件内的 #[cfg(test)] 能就地屏蔽；这里补的是**跨文件**的情况：模块在父文件里
# 被 `#[cfg(test)] mod ...;` 引入，而本脚本按文件独立扫描，看不到父文件的属性。
# 新增条目前先确认父文件里的声明确实带 #[cfg(test)]，否则会把生产代码漏出统计。
TEST_ONLY_FILES = {
    # crates/admin/src/lib.rs:73 `#[cfg(test)] pub(crate) mod tmp;`
    "crates/admin/src/tmp.rs",
    # crates/net/src/mq_hub/mod.rs: `#[cfg(test)] mod fix653_tests;`
    "crates/net/src/mq_hub/fix653_tests.rs",
}

CFG_ATTR_RE = re.compile(r"#\[cfg\(")
RAW_STRING_RE = re.compile(r'(?:b|c)?r(?P<hashes>#{0,255})"')
UNWRAP_RE = re.compile(r"\.unwrap\s*\(\s*\)")
EXPECT_RE = re.compile(r"\.expect\s*\(")


def rust_files(repo_root: pathlib.Path | None = None) -> list[str]:
    """列出受扫描的生产 ``.rs`` 文件（repo 相对路径，排序）。

    ``repo_root`` 仅用于自测注入临时仓库根；生产调用用默认 :data:`ROOT`。
    用 ``rglob`` 递归遍历，因此目录化拆分（``foo.rs`` → ``foo/mod.rs`` +
    ``foo/*.rs``）后新增的子模块文件不会因路径变化而漏扫。
    """
    root = repo_root or ROOT
    found: list[str] = []
    for sub in ROOTS:
        base = root / sub
        if not base.exists():
            continue
        for path in base.rglob("*.rs"):
            rel = path.relative_to(root).as_posix()
            parts = set(rel.split("/"))
            if parts & SKIP_DIRS or rel in TEST_ONLY_FILES or path.name == "tests.rs":
                continue
            found.append(rel)
    return sorted(found)


def mask_source(text: str) -> list[str]:
    """把注释与字符串字面量替换成空格，保留换行与结构字符。

    状态跨行保持：Rust 的普通字符串、raw string（r#"…"#）、块注释都可以跨行，
    逐行重置状态会把字符串里的 `.unwrap()` 或花括号误算成代码。
    """
    out: list[str] = []
    i = 0
    n = len(text)
    block_depth = 0
    in_str = False
    in_char = False
    raw_hashes: int | None = None

    def blank(ch: str) -> None:
        out.append("\n" if ch == "\n" else " ")

    while i < n:
        c = text[i]
        if block_depth:
            if text.startswith("/*", i):
                block_depth += 1
                blank("/")
                blank("*")
                i += 2
            elif text.startswith("*/", i):
                block_depth -= 1
                blank("*")
                blank("/")
                i += 2
            else:
                blank(c)
                i += 1
            continue
        if raw_hashes is not None:
            closing = '"' + "#" * raw_hashes
            if text.startswith(closing, i):
                for ch in closing:
                    blank(ch)
                i += len(closing)
                raw_hashes = None
            else:
                blank(c)
                i += 1
            continue
        if in_str:
            if c == "\\":
                blank(c)
                i += 1
                if i < n:
                    blank(text[i])
                    i += 1
                continue
            if c == '"':
                blank(c)
                i += 1
                in_str = False
            else:
                blank(c)
                i += 1
            continue
        if in_char:
            if c == "\\":
                blank(c)
                i += 1
                if i < n:
                    blank(text[i])
                    i += 1
                continue
            if c == "'":
                blank(c)
                i += 1
                in_char = False
            else:
                blank(c)
                i += 1
            continue

        if text.startswith("//", i):
            while i < n and text[i] != "\n":
                blank(" ")
                i += 1
            continue
        if text.startswith("/*", i):
            block_depth = 1
            blank("/")
            blank("*")
            i += 2
            continue
        match = RAW_STRING_RE.match(text, i)
        if match:
            raw_hashes = len(match.group("hashes") or "")
            for ch in match.group(0):
                blank(ch)
            i = match.end()
            continue
        if c == '"':
            in_str = True
            blank(c)
            i += 1
            continue
        if c == "'":
            # 字符字面量 'x' / '\n' / '\u{..}' 要跳过；'a 这种生命周期保留
            if i + 1 < n and text[i + 1] == "\\":
                in_char = True
                blank(c)
                i += 1
                continue
            if i + 2 < n and text[i + 2] == "'":
                in_char = True
                blank(c)
                i += 1
                continue
            out.append(c)
            i += 1
            continue
        out.append(c)
        i += 1

    return "".join(out).splitlines()


def read_cfg_predicate(line: str, start: int) -> tuple[str | None, int]:
    """读取 `#[cfg(` 之后的谓词；属性跨行时返回失败（保守地按生产代码处理）。"""
    depth = 1
    for i in range(start, len(line)):
        if line[i] == "(":
            depth += 1
        elif line[i] == ")":
            depth -= 1
            if depth == 0:
                return line[start:i], i + 1
    return None, start


def split_args(predicate: str) -> list[str]:
    args: list[str] = []
    current: list[str] = []
    depth = 0
    in_string = False
    for ch in predicate:
        if in_string:
            current.append(ch)
            if ch == '"':
                in_string = False
        elif ch == '"':
            in_string = True
            current.append(ch)
        elif ch == "(":
            depth += 1
            current.append(ch)
        elif ch == ")":
            depth -= 1
            current.append(ch)
        elif ch == "," and depth == 0:
            args.append("".join(current).strip())
            current = []
        else:
            current.append(ch)
    if current:
        args.append("".join(current).strip())
    return [arg for arg in args if arg]


def implies_test(predicate: str) -> bool:
    """这个 cfg 谓词为真时，是否**必然**处于 test 构建。"""
    predicate = predicate.strip()
    if predicate == "test":
        return True
    match = re.fullmatch(r"(all|any|not)\s*\((.*)\)", predicate, re.S)
    if not match:
        return False
    kind, inner = match.group(1), match.group(2)
    if kind == "not":
        return False
    values = [implies_test(arg) for arg in split_args(inner)]
    if kind == "all":
        return any(values)
    return bool(values) and all(values)


def skip_cfg_test_item(lines: list[str], start: int, first_code: int) -> int:
    """返回 `#[cfg(...)]` 修饰的整项最后一行下标。"""
    depth = 0
    started = False
    j = start
    while j < len(lines):
        code = lines[j][first_code:] if j == start else lines[j]
        for ch in code:
            if ch == "{":
                depth += 1
                started = True
            elif ch == "}":
                depth -= 1
                if started and depth <= 0:
                    return j
            elif ch == ";" and not started and depth == 0:
                return j
        j += 1
    return len(lines) - 1


def production_lines(path: pathlib.Path) -> list[str]:
    lines = mask_source(path.read_text(encoding="utf-8"))
    out = list(lines)
    i = 0
    while i < len(lines):
        skipped = False
        for match in CFG_ATTR_RE.finditer(lines[i]):
            predicate, first_code = read_cfg_predicate(lines[i], match.end())
            if predicate is None or not implies_test(predicate):
                continue
            end = skip_cfg_test_item(lines, i, first_code)
            for k in range(i, end + 1):
                out[k] = ""
            i = end
            skipped = True
            break
        i += 1
        if skipped:
            continue
    return out


def scan() -> tuple[collections.Counter, dict[str, list[tuple[int, str]]]]:
    counts: collections.Counter = collections.Counter()
    sites: dict[str, list[tuple[int, str]]] = collections.defaultdict(list)
    for rel in rust_files():
        lines = production_lines(ROOT / rel)
        for lineno, line in enumerate(lines, 1):
            for _ in UNWRAP_RE.finditer(line):
                counts[rel] += 1
                sites[rel].append((lineno, "unwrap"))
            for _ in EXPECT_RE.finditer(line):
                counts[rel] += 1
                sites[rel].append((lineno, "expect"))
    return counts, sites


def load_baseline() -> dict:
    if not BASELINE.exists():
        print(
            f"缺少基线 {BASELINE.relative_to(ROOT)}；先跑 "
            "`python scripts/count_unwraps.py --update` 生成",
            file=sys.stderr,
        )
        sys.exit(2)
    data = json.loads(BASELINE.read_text(encoding="utf-8"))
    if data.get("roots") != ROOTS:
        print(
            "基线统计范围与脚本不一致：\n"
            f"  基线 roots（{BASELINE.relative_to(ROOT)}）：{data.get('roots')}\n"
            f"  脚本 roots：{ROOTS}\n"
            "先确认是否故意扩大/缩小范围，再用 --update 重写基线。",
            file=sys.stderr,
        )
        sys.exit(2)
    data.setdefault("by_file", {})
    return data


def summarize_crates(by_file: dict[str, int]) -> dict[str, int]:
    totals: collections.Counter = collections.Counter()
    for path, count in by_file.items():
        parts = path.split("/")
        crate = "/".join(parts[:2]) if parts[0] == "crates" else parts[0]
        totals[crate] += count
    return dict(sorted(totals.items()))


def print_report(
    current: collections.Counter,
    sites: dict[str, list[tuple[int, str]]],
    baseline: dict,
    details: bool,
) -> None:
    base_by_file = {k: int(v) for k, v in baseline.get("by_file", {}).items()}
    now_by_file = {k: int(v) for k, v in current.items() if v}
    base_total = int(baseline.get("total", 0))
    now_total = sum(now_by_file.values())
    delta = now_total - base_total

    print("unwrap()/expect() 计数（非测试生产代码）")
    print(f"总计：基线 {base_total} → 当前 {now_total}（{delta:+d}）")
    if delta > 0:
        print("状态：回潮 ✗")
    elif delta < 0:
        print("状态：已清理 ✓")
    else:
        print("状态：持平")

    base_crates = summarize_crates(base_by_file)
    now_crates = summarize_crates(now_by_file)
    print("\n按 crate：")
    for crate in sorted(set(base_crates) | set(now_crates)):
        before = base_crates.get(crate, 0)
        after = now_crates.get(crate, 0)
        change = after - before
        suffix = "" if change == 0 else f"  {change:+d}"
        print(f"  {crate:<24}{before:>5} → {after:<5}{suffix}")

    increased = sorted(
        (path, base_by_file.get(path, 0), now_by_file.get(path, 0))
        for path in set(base_by_file) | set(now_by_file)
        if now_by_file.get(path, 0) > base_by_file.get(path, 0)
    )
    decreased = sorted(
        (path, base_by_file.get(path, 0), now_by_file.get(path, 0))
        for path in set(base_by_file) | set(now_by_file)
        if now_by_file.get(path, 0) < base_by_file.get(path, 0)
    )

    if increased:
        print("\n回潮（+）：")
        for path, before, after in increased:
            tag = "新增文件" if before == 0 else "增加"
            print(f"  {path}  {before} → {after}  +{after - before}（{tag}）")
            if details:
                if before == 0:
                    for lineno, kind in sites.get(path, []):
                        print(f"    {path}:{lineno}  .{kind}()")
                else:
                    print("    （基线已有调用点未逐行比对；新增处请对照 git diff）")
    if decreased:
        print("\n已清理（-）：")
        for path, before, after in decreased:
            print(f"  {path}  {before} → {after}  {after - before}")

    if details:
        print("\n各文件明细：")
        for path in sorted(now_by_file):
            print(f"  {path:<60}{now_by_file[path]:>4}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--details", action="store_true", help="附带各文件与回潮行号")
    parser.add_argument("--json", action="store_true", help="输出 JSON")
    parser.add_argument("--update", action="store_true", help="把当前计数写成新基线（只许下降）")
    parser.add_argument("--force", action="store_true", help="配合 --update 允许基线上升")
    parser.add_argument(
        "--fail-on-increase",
        action="store_true",
        help="计数比基线大时退出 1（默认非阻断）",
    )
    args = parser.parse_args()

    current, sites = scan()
    now_by_file = {k: int(v) for k, v in current.items() if v}
    now_total = sum(now_by_file.values())
    had_baseline = BASELINE.exists()
    if not had_baseline and not args.update:
        load_baseline()  # 退出 2，避免缺基线时静默放行
    baseline = load_baseline() if had_baseline else {"total": 0, "by_file": {}}
    base_total = int(baseline.get("total", 0))

    if args.update:
        if had_baseline and now_total > base_total and not args.force:
            print(
                f"拒绝更新：当前 {now_total} 比基线 {base_total} 多 "
                f"{now_total - base_total} 处。先清理回潮，或明确加 --force。",
                file=sys.stderr,
            )
            return 1
        data = {
            "roots": ROOTS,
            "total": now_total,
            "by_file": dict(sorted(now_by_file.items())),
        }
        BASELINE.write_text(
            json.dumps(data, ensure_ascii=False, indent=1) + "\n", encoding="utf-8"
        )
        print(f"基线已写入：{BASELINE.relative_to(ROOT)}（{base_total} → {now_total}）")
        return 0

    if args.json:
        print(
            json.dumps(
                {
                    "roots": ROOTS,
                    "baseline_total": base_total,
                    "total": now_total,
                    "delta": now_total - base_total,
                    "by_file": dict(sorted(now_by_file.items())),
                },
                ensure_ascii=False,
                indent=1,
            )
        )
    else:
        print_report(current, sites, baseline, args.details)

    if args.fail_on_increase and now_total > base_total:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
