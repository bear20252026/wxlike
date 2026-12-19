#!/usr/bin/env python3
"""Git helpers for path selection, added-line scans and coverage deltas."""

from __future__ import annotations

import re
import subprocess
from pathlib import Path


class GitError(RuntimeError):
    pass


def _git(root: Path, *args: str) -> str:
    proc = subprocess.run(
        ["git", *args],
        cwd=root,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    if proc.returncode != 0:
        raise GitError(proc.stderr.strip() or f"git {' '.join(args)} failed")
    return proc.stdout


def changed_files(root: Path, base: str, head: str) -> list[str]:
    # 不设 --diff-filter：旧值 ACMR 会漏掉 D（删除）文件，被删路径既不进
    # changed_files 也不参与分类/闭包。去掉 filter 后 A/C/M/R/D/T 等所有
    # 变更状态都进入列表；未知路径在 classify 中 fail-safe 升级全矩阵。
    out = _git(root, "diff", "--name-only", f"{base}...{head}")
    return [line.strip() for line in out.splitlines() if line.strip()]


def file_at(root: Path, rev: str, path: str) -> str:
    """Read one file exactly as it exists at a revision."""
    return _git(root, "show", f"{rev}:{path}")


def added_lines(root: Path, base: str, head: str, path: str) -> set[int]:
    """New-file line numbers that were added by the diff."""
    out = _git(root, "diff", "-U0", "--no-color", f"{base}...{head}", "--", path)
    added: set[int] = set()
    new_line = None
    for line in out.splitlines():
        if line.startswith("@@"):
            m = re.search(r"\+(\d+)(?:,(\d+))?", line)
            new_line = int(m.group(1)) if m else None
            continue
        if new_line is None:
            continue
        if line.startswith("+") and not line.startswith("+++"):
            added.add(new_line)
            new_line += 1
        elif line.startswith("-") and not line.startswith("---"):
            continue
        elif line.startswith(" "):
            new_line += 1
    return added


def added_line_text(root: Path, base: str, head: str, path: str) -> dict[int, str]:
    out = _git(root, "diff", "-U0", "--no-color", f"{base}...{head}", "--", path)
    rows: dict[int, str] = {}
    new_line = None
    for line in out.splitlines():
        if line.startswith("@@"):
            m = re.search(r"\+(\d+)(?:,(\d+))?", line)
            new_line = int(m.group(1)) if m else None
            continue
        if new_line is None:
            continue
        if line.startswith("+") and not line.startswith("+++"):
            rows[new_line] = line[1:]
            new_line += 1
        elif line.startswith(" ") :
            new_line += 1
    return rows


def pure_reflow_lines(root: Path, base: str, head: str, path: str) -> set[int]:
    """Added line numbers that belong to *formatting-only* hunks.

    `cargo fmt` re-wraps code: a call that spanned seven lines becomes one, a
    one-line match arm grows braces, trailing commas appear. Every such hunk is
    a rewrite of code that already existed, so demanding fresh test coverage for
    its "new" lines is a false positive — the executable behaviour is identical
    to the base.

    A hunk counts as formatting-only when the added and the removed text become
    identical after dropping whitespace and the punctuation rustfmt is allowed to
    add or remove (braces, commas, semicolons). Any real edit — a renamed
    identifier, a new argument, a changed literal — keeps the two sides
    different and stays in scope.
    """
    out = _git(root, "diff", "-U0", "--no-color", f"{base}...{head}", "--", path)
    result: set[int] = set()
    new_line = None
    added: list[int] = []
    removed_text: list[str] = []
    added_text: list[str] = []

    def flush() -> None:
        if added and _normalise("".join(added_text)) == _normalise("".join(removed_text)):
            result.update(added)
        added.clear()
        added_text.clear()
        removed_text.clear()

    for line in out.splitlines():
        if line.startswith("@@"):
            flush()
            m = re.search(r"\+(\d+)(?:,(\d+))?", line)
            new_line = int(m.group(1)) if m else None
            continue
        if new_line is None:
            continue
        if line.startswith("+") and not line.startswith("+++"):
            added.append(new_line)
            added_text.append(line[1:])
            new_line += 1
        elif line.startswith("-") and not line.startswith("---"):
            removed_text.append(line[1:])
        elif line.startswith(" "):
            new_line += 1
    flush()
    return result


def _normalise(text: str) -> str:
    drop = set(" \t\r\n{},;")
    return "".join(ch for ch in text if ch not in drop)


def merge_base(root: Path, base: str, head: str) -> str:
    return _git(root, "merge-base", base, head).strip()


def diff_numstat(root: Path, base: str, head: str) -> int | None:
    """Total changed lines (added + deleted) across ``base...head``.

    Returns ``None`` when the diff cannot be computed, contains a binary or
    otherwise unstatable entry (git reports ``-``), or has an unexpected
    format. Callers treat ``None`` as "unknown" and keep the full matrix.
    """
    try:
        out = _git(root, "diff", "--numstat", f"{base}...{head}")
    except (GitError, OSError):
        return None
    total = 0
    for line in out.splitlines():
        if not line.strip():
            continue
        parts = line.split("\t")
        if len(parts) < 3:
            return None
        added, deleted = parts[0], parts[1]
        if added == "-" or deleted == "-":
            # Binary file (or unmergeable numstat row): not safely countable.
            return None
        try:
            total += int(added) + int(deleted)
        except ValueError:
            return None
    return total
