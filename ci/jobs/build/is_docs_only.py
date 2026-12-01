#!/usr/bin/env python3
"""Strict docs-only classifier for workflows whose gate must always run.

`select_targets.py` is intentionally fail-safe: unknown paths force the full
matrix. This helper answers a narrower question for workflows such as
`security.yml`: *every* changed file is documentation, so the expensive jobs
can be skipped while the always-on gate still reports a required check.
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from lib.gitdiff import GitError, changed_files  # noqa: E402
from lib.paths import GlobSet  # noqa: E402

ROOT = HERE.parents[2]
DOC_GLOBS = ("docs/**", "design/**", "**/*.md", "*.md")


def docs_only(files: list[str]) -> bool:
    """True only for a non-empty change set made entirely of documentation."""
    if not files:
        return False
    matcher = GlobSet(list(DOC_GLOBS))
    return all(matcher.any(path) for path in files)


def changed(args) -> tuple[list[str], str | None]:
    if args.changed_file:
        return list(args.changed_file), None
    if args.base is None or args.head is None:
        return [], "base/head not supplied"
    try:
        return changed_files(ROOT, args.base, args.head), None
    except GitError as err:
        return [], str(err)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--base")
    parser.add_argument("--head")
    parser.add_argument("--changed-file", action="append", default=[])
    parser.add_argument("--github-output")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    files, error = changed(args)
    value = docs_only(files) if not error else False
    result = {"docs_only": value, "files": files, "reason": error or "classified"}
    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        print(f"docs_only={str(value).lower()}")
    if args.github_output:
        with open(args.github_output, "a", encoding="utf-8") as fh:
            fh.write(f"docs_only={str(value).lower()}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
