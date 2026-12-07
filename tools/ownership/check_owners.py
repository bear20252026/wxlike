#!/usr/bin/env python3
"""G00-02 纯移动拆分与文件所有权：无二义路径校验器（E 段）。

对账 ``composition/owners.json``（所有权登记 v1）与
``composition/CODEOWNERS.proposal``（CODEOWNERS 提案）：

* **ERROR**：同一规范化路径模式被分配给两个不同 owner（二义路径，G00 必须裁决）；
  owners.json 结构损坏 / 条目缺字段；
* **WARN**：某 owner 在 CODEOWNERS 提案里没有 ``@group-Gxx`` 规则；
  某条登记路径在提案中找不到同前缀规则；登记路径的字面根在当前工作树不存在
  （拆分计划早于 crate 重排时允许，``--strict-roots`` 可升级为 ERROR）。

默认只对硬冲突 exit 1；``--strict`` 把 WARN 也升级为失败。
只依赖标准库。

用法：
    python3 tools/ownership/check_owners.py [--root REPO] [--strict] [--strict-roots] [--json]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OWNERS_JSON = ROOT / "composition" / "owners.json"
CODEOWNERS = ROOT / "composition" / "CODEOWNERS.proposal"

BRACE_RE = re.compile(r"\{([^{}]+)\}")
GLOB_CHARS = "*?["


def expand_patterns(raw: str) -> list[str]:
    """把 ``a + b`` 拼接、``{x,y}`` 花括号展开成规范化路径模式列表。"""
    patterns: list[str] = []
    for part in raw.split("+"):
        p = part.strip().strip("/")
        if not p:
            continue
        expansions = [p]
        for match in BRACE_RE.finditer(p):
            options = [opt.strip() for opt in match.group(1).split(",") if opt.strip()]
            if not options:
                continue
            new_expansions: list[str] = []
            for base in expansions:
                for opt in options:
                    new_expansions.append(base[: match.start()] + opt + base[match.end():])
            expansions = new_expansions
        patterns.extend(expansions)
    return patterns


def literal_prefix(pattern: str) -> str:
    """取模式中第一个 glob/花括号之前的字面目录前缀。"""
    cut = len(pattern)
    for ch in GLOB_CHARS + "{":
        idx = pattern.find(ch)
        if idx != -1:
            cut = min(cut, idx)
    prefix = pattern[:cut].rstrip("/")
    return prefix


def first_segments(path: str, n: int = 2) -> tuple[str, ...]:
    return tuple(seg for seg in path.strip("/").split("/") if seg)[:n]


def parse_codeowners(text: str) -> dict[str, list[str]]:
    owners: dict[str, list[str]] = {}
    for line in text.splitlines():
        line = line.strip()
        if not line or line.startswith("#"):
            continue
        m = re.match(r"^(\S+)\s+(@\S+)", line)
        if not m:
            continue
        path, tag = m.group(1), m.group(2)
        owners.setdefault(tag.lstrip("@"), []).append(path.strip("/"))
    return owners


def check(root: Path, strict_roots: bool) -> tuple[list[str], list[str], dict]:
    errors: list[str] = []
    warnings: list[str] = []
    summary = {"entries": 0, "expanded_patterns": 0, "owners": []}

    if not OWNERS_JSON.is_file():
        return [f"missing {OWNERS_JSON.relative_to(root)}"], warnings, summary
    try:
        data = json.loads(OWNERS_JSON.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        return [f"owners.json unreadable: {exc}"], warnings, summary

    entries = data.get("ownership")
    if not isinstance(entries, list) or not entries:
        return ["owners.json: ownership must be a non-empty list"], warnings, summary
    summary["entries"] = len(entries)

    # pattern -> owner（跨 owner 重复 = 二义）
    pattern_owner: dict[str, str] = {}
    owner_patterns: dict[str, list[str]] = {}
    for idx, entry in enumerate(entries):
        if not isinstance(entry, dict) or not entry.get("path") or not entry.get("owner"):
            errors.append(f"ownership[{idx}]: missing path/owner")
            continue
        owner = str(entry["owner"])
        summary["owners"].append(owner)
        for pattern in expand_patterns(str(entry["path"])):
            summary["expanded_patterns"] += 1
            if pattern in pattern_owner and pattern_owner[pattern] != owner:
                errors.append(
                    f"ambiguous path {pattern!r}: owned by both "
                    f"{pattern_owner[pattern]} and {owner}"
                )
            else:
                pattern_owner[pattern] = owner
            owner_patterns.setdefault(owner, []).append(pattern)

    codeowners = parse_codeowners(CODEOWNERS.read_text(encoding="utf-8") if CODEOWNERS.is_file() else "")
    if not CODEOWNERS.is_file():
        warnings.append(f"missing {CODEOWNERS.relative_to(root)}")

    for owner, patterns in sorted(owner_patterns.items()):
        tag = f"group-{owner}"
        co_paths = codeowners.get(tag, [])
        if not co_paths:
            warnings.append(f"owner {owner}: CODEOWNERS.proposal 缺少 @{tag} 规则")
            continue
        co_segments = {first_segments(p) for p in co_paths}
        for pattern in patterns:
            p_seg = first_segments(pattern)
            if not p_seg:
                continue
            matched = any(
                co_seg[: len(p_seg)] == p_seg[: len(co_seg)] or p_seg[: len(co_seg)] == co_seg[: len(p_seg)]
                for co_seg in co_segments
            )
            if not matched:
                warnings.append(
                    f"owner {owner}: 登记路径 {pattern!r} 在 CODEOWNERS 提案中无同前缀规则"
                )

    # 字面根存在性（拆分计划可能早于目录重排，默认 WARN）。
    for pattern, owner in sorted(pattern_owner.items()):
        prefix = literal_prefix(pattern)
        if not prefix:
            continue
        if not (root / prefix).exists():
            msg = f"owner {owner}: 登记路径字面根不存在于当前工作树: {prefix}"
            (errors if strict_roots else warnings).append(msg)

    summary["owners"] = sorted(set(summary["owners"]))
    return errors, warnings, summary


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--strict", action="store_true", help="WARN 也升级为 exit 1")
    parser.add_argument("--strict-roots", action="store_true", help="字面根缺失升级为 ERROR")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    errors, warnings, summary = check(args.root, args.strict_roots)
    if args.json:
        print(json.dumps({"ok": not errors and not (args.strict and warnings),
                          "errors": errors, "warnings": warnings, "summary": summary},
                         ensure_ascii=False, indent=2))
    else:
        for w in warnings:
            print(f"WARN {w}")
        for e in errors:
            print(f"ERROR {e}", file=sys.stderr)
        print(f"ownership: {summary['entries']} entries, {summary['expanded_patterns']} expanded patterns, "
              f"{len(errors)} error(s), {len(warnings)} warning(s)")
    if errors or (args.strict and warnings):
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
