#!/usr/bin/env python3
"""按 Git blob 校验 full-platform-delivery 的 checksum manifest。

manifest 里的摘要一律对 **committed blob** 计算，不读工作区文件：
否则 Windows/CRLF checkout 会把换行差异误报成内容 drift。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[3]
DEFAULT_MANIFEST = ROOT / "docs/full-platform-delivery/checksums.json"


def blob(repo: pathlib.Path, rev: str, path: str) -> bytes:
    result = subprocess.run(
        ["git", "cat-file", "blob", f"{rev}:{path}"],
        cwd=repo,
        capture_output=True,
    )
    if result.returncode != 0:
        detail = result.stderr.decode(errors="replace").strip()
        raise SystemExit(f"missing blob {rev}:{path}: {detail}")
    return result.stdout


def digest(repo: pathlib.Path, rev: str, path: str) -> str:
    return hashlib.sha256(blob(repo, rev, path)).hexdigest()


def load(manifest: pathlib.Path) -> dict[str, str]:
    data = json.loads(manifest.read_text(encoding="utf-8"))
    if not isinstance(data, dict):
        raise SystemExit(f"{manifest} must be a flat object")
    return {str(k): str(v) for k, v in data.items()}


def check(repo: pathlib.Path, manifest: pathlib.Path, rev: str) -> int:
    entries = load(manifest)
    stale = []
    for name, expected in sorted(entries.items()):
        actual = digest(repo, rev, f"docs/full-platform-delivery/{name}")
        if actual != expected:
            stale.append((name, expected, actual))
    for name, expected, actual in stale:
        print(f"stale {name}: manifest={expected[:12]} git={actual[:12]}")
    if stale:
        print(f"{len(stale)}/{len(entries)} entries do not match {rev}", file=sys.stderr)
        return 1
    print(f"{len(entries)} entries match git blobs at {rev}")
    return 0


def update(repo: pathlib.Path, manifest: pathlib.Path, rev: str) -> int:
    entries = load(manifest)
    updated = {name: digest(repo, rev, f"docs/full-platform-delivery/{name}") for name in entries}
    manifest.write_text(
        json.dumps(updated, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    print(f"updated {len(updated)} entries from {rev}")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--repo", type=pathlib.Path, default=ROOT)
    parser.add_argument("--manifest", type=pathlib.Path, default=DEFAULT_MANIFEST)
    parser.add_argument("--rev", default="HEAD")
    parser.add_argument("--update", action="store_true")
    args = parser.parse_args()
    if args.update:
        return update(args.repo, args.manifest, args.rev)
    return check(args.repo, args.manifest, args.rev)


if __name__ == "__main__":
    raise SystemExit(main())
