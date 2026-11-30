#!/usr/bin/env python3
"""M-40：tracked shell 脚本必须是可执行文件（100755）。

CI 的 checkout 会保留 Git mode；100644 的 `.sh` 在容器里直接执行会
`Permission denied`，只能靠调用方记得写 `bash script`，迟早漏。
"""

from __future__ import annotations

import argparse
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[3]


def shell_modes(repo: pathlib.Path) -> list[tuple[str, str]]:
    result = subprocess.run(
        ["git", "ls-files", "-s", "--", "*.sh"],
        cwd=repo,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        raise SystemExit(f"git ls-files failed: {result.stderr.strip()}")
    rows = []
    for line in result.stdout.splitlines():
        meta, path = line.split("\t", 1)
        mode = meta.split()[0]
        rows.append((path, mode))
    return rows


def check(repo: pathlib.Path = ROOT) -> int:
    bad = [(path, mode) for path, mode in shell_modes(repo) if mode != "100755"]
    for path, mode in bad:
        print(f"{path}: {mode} (want 100755)")
    if bad:
        print(f"{len(bad)} shell script(s) are not executable", file=sys.stderr)
        return 1
    total = len(shell_modes(repo))
    print(f"{total} shell scripts are executable")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo", type=pathlib.Path, default=ROOT)
    return check(parser.parse_args().repo)


if __name__ == "__main__":
    raise SystemExit(main())
