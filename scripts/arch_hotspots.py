#!/usr/bin/env python3
"""WxLike 演化架构体检脚本（只读观测，不阻断 CI）。

用 Git 演化历史替代“古板静态总量门禁”，快速定位全仓投入产出比最高的重构点：
  1. 变更热点（Hotspots）：高频改动 × 文件体量 × 分支密度，只抓“既常改又复杂”的真痛点；
  2. 跨模块时间耦合（Temporal Coupling）：反复在同一次提交里一起变动的跨模块文件对，
     用于发现隐藏的抽象泄漏或契约分裂；
  3. 热点语义雷达（Advisory Smells）：仅针对近期热点文件扫描空 catch、无停机后台循环等高危信号。

用法：
  python scripts/arch_hotspots.py
  python scripts/arch_hotspots.py --days 14 --top 10
  python scripts/arch_hotspots.py --days 30 --json
"""

from __future__ import annotations

import argparse
import itertools
import json
import math
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path

SOURCE_EXTS = {".rs", ".ts", ".tsx", ".kt", ".swift", ".py"}
IGNORE_PATH_PARTS = (
    "target/",
    "node_modules/",
    "archive/",
    "dist/",
    "build/",
    ".gradle/",
    "third_party/",
    "design/",
    "docs/",
    "evidence-",
)
TEST_MARKERS = (
    "/tests/",
    "/test/",
    "test_",
    "_test.",
    ".test.",
    "Test.kt",
    "Tests.kt",
    "fixture",
    "mock",
)

BRANCH_RE = re.compile(r"\b(if|else|match|when|for|while|catch)\b|&&|\|\|")
EMPTY_CATCH_RE = re.compile(r"catch\s*(?:\([^)]*\))?\s*\{\s*\}")
SPAWN_LOOP_RE = re.compile(r"tokio::spawn\s*\([\s\S]{0,400}?\bloop\s*\{")
CANCEL_HINT_RE = re.compile(r"select!|CancellationToken|shutdown|rx\.changed|cancelled")


def is_prod_source(rel: str) -> bool:
    norm = rel.replace("\\", "/")
    p = Path(norm)
    if p.suffix not in SOURCE_EXTS:
        return False
    if any(part in norm for part in IGNORE_PATH_PARTS):
        return False
    lower = norm.lower()
    if any(m.lower() in lower for m in TEST_MARKERS):
        return False
    return True


def module_of(rel: str) -> str:
    parts = rel.replace("\\", "/").split("/")
    if len(parts) >= 3 and parts[0] == "crates" and parts[1] == "features":
        return f"crates/features/{parts[2]}"
    if len(parts) >= 2 and parts[0] in {"crates", "apps", "ui", "tools"}:
        return f"{parts[0]}/{parts[1]}"
    return parts[0]


def run_git_numstat(root: Path, days: int) -> list[tuple[str, list[tuple[str, int]]]]:
    cmd = [
        "git",
        "-C",
        str(root),
        "log",
        f"--since={days} days ago",
        "--no-merges",
        "--numstat",
        "--format=__COMMIT__%H",
    ]
    proc = subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        check=False,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"git log failed: {(proc.stderr or '').strip()}")

    commits: list[tuple[str, list[tuple[str, int]]]] = []
    cur_sha: str | None = None
    cur_files: list[tuple[str, int]] = []

    for line in (proc.stdout or "").splitlines():
        if line.startswith("__COMMIT__"):
            if cur_sha is not None and cur_files:
                commits.append((cur_sha, cur_files))
            cur_sha = line[len("__COMMIT__") :].strip()
            cur_files = []
            continue
        if not line.strip() or cur_sha is None:
            continue
        parts = line.split("\t")
        if len(parts) < 3:
            continue
        added_s, deleted_s, path = parts[0], parts[1], parts[2]
        if " => " in path:
            # 跳过重命名语法展开的歧义路径，只取目标路径名
            path = re.sub(r"\{[^{}]*=>\s*([^{}]*)\}", r"\1", path)
            if " => " in path:
                path = path.split(" => ")[-1]
        if added_s == "-" or deleted_s == "-":
            continue
        if not is_prod_source(path):
            continue
        cur_files.append((path.replace("\\", "/"), int(added_s) + int(deleted_s)))

    if cur_sha is not None and cur_files:
        commits.append((cur_sha, cur_files))
    return commits


def file_metrics(root: Path, rel: str) -> tuple[int, int, list[str]]:
    full = root / rel
    if not full.is_file():
        return 0, 0, []
    text = full.read_text(encoding="utf-8", errors="replace")
    lines = len(text.splitlines())
    branches = len(BRANCH_RE.findall(text))

    smells: list[str] = []
    empty_catches = len(EMPTY_CATCH_RE.findall(text))
    if empty_catches:
        smells.append(f"empty_catch×{empty_catches}")
    if full.suffix == ".rs":
        if "Arc<Mutex<HashMap" in text and ".retain(" not in text and ".remove(" not in text:
            smells.append("unbounded_mutex_hashmap")
        if SPAWN_LOOP_RE.search(text) and not CANCEL_HINT_RE.search(text):
            smells.append("unbounded_spawn_loop")
    return lines, branches, smells


def analyze(root: Path, days: int, top: int, min_cochange: int, max_commit_files: int) -> dict:
    commits = run_git_numstat(root, days)
    commit_counts: Counter[str] = Counter()
    churn_totals: Counter[str] = Counter()
    co_file_pairs: Counter[tuple[str, str]] = Counter()
    co_mod_pairs: Counter[tuple[str, str]] = Counter()

    for _sha, files in commits:
        unique_files = sorted({p for p, _ in files})
        for path, churn in files:
            commit_counts[path] += 1
            churn_totals[path] += churn

        # 过滤超大机械重构/合入提交，避免污染时间耦合信号
        if len(unique_files) > max_commit_files:
            continue

        mods = sorted({module_of(p) for p in unique_files})
        for a, b in itertools.combinations(mods, 2):
            co_mod_pairs[(a, b)] += 1

        for a, b in itertools.combinations(unique_files, 2):
            if module_of(a) != module_of(b):
                co_file_pairs[(a, b)] += 1

    hotspots = []
    smell_hits = []
    for path, count in commit_counts.items():
        lines, branches, smells = file_metrics(root, path)
        if lines == 0:
            continue
        density = branches / max(lines, 1)
        score = round(count * math.sqrt(lines) * (1.0 + density * 5.0), 1)
        entry = {
            "path": path,
            "module": module_of(path),
            "commits": count,
            "churn": churn_totals[path],
            "lines": lines,
            "branches": branches,
            "score": score,
            "smells": smells,
        }
        hotspots.append(entry)
        if smells:
            smell_hits.append(entry)

    hotspots.sort(key=lambda x: (-x["score"], -x["commits"], -x["lines"]))
    smell_hits.sort(key=lambda x: (-x["commits"], -x["lines"]))

    file_couplings = []
    for (a, b), co in co_file_pairs.most_common():
        if co < min_cochange:
            break
        if not (root / a).is_file() or not (root / b).is_file():
            continue
        denom = min(commit_counts[a], commit_counts[b])
        ratio = round(co / max(denom, 1), 2)
        file_couplings.append(
            {
                "file_a": a,
                "file_b": b,
                "co_changes": co,
                "ratio": ratio,
            }
        )
        if len(file_couplings) >= top:
            break

    mod_couplings = [
        {"mod_a": a, "mod_b": b, "co_changes": co}
        for (a, b), co in co_mod_pairs.most_common(top)
        if co >= min_cochange
    ]

    return {
        "window_days": days,
        "commits_scanned": len(commits),
        "hotspots": hotspots[:top],
        "cross_module_file_couplings": file_couplings,
        "cross_module_couplings": mod_couplings,
        "smell_radar": smell_hits[:top],
    }


def print_report(data: dict) -> None:
    print(
        f"=== WxLike 演化架构体检（近 {data['window_days']} 天，扫描 {data['commits_scanned']} 个非合并提交）===\n"
    )
    print("1. 变更热点 Top（高频改动 × 体量 × 分支密度 — 优先重构对象）")
    print(f"{'Score':>7} {'Commits':>7} {'Churn':>7} {'Lines':>6} {'Br':>5}  Path")
    for h in data["hotspots"]:
        tag = f"  [{', '.join(h['smells'])}]" if h["smells"] else ""
        print(
            f"{h['score']:7.1f} {h['commits']:7d} {h['churn']:7d} "
            f"{h['lines']:6d} {h['branches']:5d}  {h['path']}{tag}"
        )

    print("\n2. 跨模块时间耦合 Top（不同模块反复在同提交一起改 — 抽象泄漏/契约摩擦信号）")
    if not data["cross_module_couplings"]:
        print("  （窗口内无显著跨模块耦合）")
    else:
        for m in data["cross_module_couplings"]:
            print(f"  {m['co_changes']:3d}x  {m['mod_a']}  <->  {m['mod_b']}")

    if data["cross_module_file_couplings"]:
        print("\n   高频跨模块文件对：")
        for c in data["cross_module_file_couplings"]:
            print(
                f"  {c['co_changes']:3d}x ({int(c['ratio'] * 100):3d}%)  "
                f"{c['file_a']}  <->  {c['file_b']}"
            )

    print("\n3. 热点语义雷达（仅提示，不阻断）")
    if not data["smell_radar"]:
        print("  （近期变更的活跃生产文件中未命中高危模式）")
    else:
        for s in data["smell_radar"]:
            print(
                f"  commits={s['commits']:2d} lines={s['lines']:4d}  "
                f"{s['path']}  -> {', '.join(s['smells'])}"
            )


def main() -> int:
    parser = argparse.ArgumentParser(description="WxLike 演化架构体检（只读）")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--days", type=int, default=30)
    parser.add_argument("--top", type=int, default=12)
    parser.add_argument("--min-cochange", type=int, default=3)
    parser.add_argument("--max-commit-files", type=int, default=30)
    parser.add_argument("--json", action="store_true", dest="as_json")
    args = parser.parse_args()

    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(encoding="utf-8", errors="replace")

    data = analyze(
        root=args.root,
        days=args.days,
        top=args.top,
        min_cochange=args.min_cochange,
        max_commit_files=args.max_commit_files,
    )
    if args.as_json:
        print(json.dumps(data, ensure_ascii=False, indent=2))
    else:
        print_report(data)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
