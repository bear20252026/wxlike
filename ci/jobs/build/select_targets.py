#!/usr/bin/env python3
"""Changed-path classification for CI (fail-safe: unknown => full matrix)."""

from __future__ import annotations

import argparse
import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))
sys.path.insert(0, str(HERE))

from lib.gitdiff import GitError, changed_files  # noqa: E402
from lib.paths import GlobSet, normalize  # noqa: E402
from workspace_impact import full_trigger_overrides  # noqa: E402

ROOT = HERE.parents[2]
POLICY = HERE.parent / "policy" / "paths.json"
TARGETS = ("rust", "contract", "ui", "mobile", "desktop", "ci")
QUICK_PLATFORMS = ["ubuntu-latest"]
# 粗粒度 PR 门禁（r42/ci）：PR 也输出 full_tier=true，但 platforms 只收窄
# test/native 这两个 fromJSON(platforms) 动态矩阵；desktop-package 是静态
# 三腿 include，不受此输出控制（见 docs/ci-triggers.md）。
PR_PLATFORMS = ["ubuntu-latest", "windows-latest"]
FULL_PLATFORMS = ["ubuntu-latest", "windows-latest", "macos-latest"]
PACKAGE_ROOTS = ("crates/", "server/")
WORKSPACE_FILES = ("Cargo.toml", "Cargo.lock", "rust-toolchain", "rust-toolchain.toml")
WORKSPACE_DIRS = (".cargo/",)


def tier_for(event_name: str | None) -> tuple[str, list[str]]:
    """PRs use the coarse full tier; routine pushes stay quick; releases use full.

    粗粒度 PR 门禁（r42/ci）：本机 token 无 ``workflow`` scope，不能改
    ``.github/workflows/**``（任何该路径改动都会被远端整体拒绝），因此 PR 直接
    输出 ``tier=full`` / ``full_tier=true``，复用基线 workflow 既有的
    ``full_tier`` AND 门，让 desktop / desktop-package / e2e 等作业在 PR 上运行。

    - ``pull_request`` → ``full`` + :data:`PR_PLATFORMS`（ubuntu+windows）。
      ``platforms`` 只收窄 ``test``/``native`` 两个 ``fromJSON(platforms)`` 动态
      矩阵；``desktop-package`` 是静态三腿 include（含 macos），不受此控制。
    - ``push`` → ``quick``（PR 已验证同一棵树，合并后不重复全量；full-trigger
      路径仍由 :func:`apply_tier` 升级）。
    - ``workflow_dispatch``/``workflow_call``/``schedule``/``None`` → ``full``
      三平台。

    更精细的 ``pr_tier`` + 动态 ``desktop_matrix`` + workflow ``if`` 改法
    （PR 只跑 linux+windows 打包、不跑 macos）保留在
    ``docs/patches/ci-pr-tier-proper.patch``，待 workflow scope 到位后应用。
    """
    if event_name == "pull_request":
        return "full", list(PR_PLATFORMS)
    if event_name == "push":
        return "quick", list(QUICK_PLATFORMS)
    return "full", list(FULL_PLATFORMS)


def package_manifests(files: list[str], root: Path = ROOT) -> list[str]:
    """Return workspace manifests owning the changed Rust files.

    This is deliberately a path-to-manifest mapping, not a reverse-dependency
    graph: it keeps the quick tier cheap and predictable. ``clippy`` still
    compiles the whole workspace, so a changed API cannot silently break a
    dependent crate; behaviour of dependents is covered by the release tier.
    """
    manifests: set[str] = set()
    for raw in files:
        if not raw.startswith(PACKAGE_ROOTS):
            continue
        candidate = root / raw
        for parent in (candidate.parent, *candidate.parent.parents):
            if parent == root.parent:
                break
            manifest = parent / "Cargo.toml"
            if manifest.is_file():
                rel = manifest.relative_to(root).as_posix()
                if rel.startswith(PACKAGE_ROOTS):
                    manifests.add(rel)
                break
    return sorted(manifests)


def touches_workspace_manifest(files: list[str]) -> bool:
    return any(path in WORKSPACE_FILES or path.startswith(WORKSPACE_DIRS) for path in files)


def classify(
    files: list[str],
    policy: dict,
    trigger_overrides: dict[str, bool] | None = None,
) -> dict:
    files = [normalize(f) for f in files]
    ignore = GlobSet(policy.get("ignore", []))
    full_triggers = GlobSet(policy.get("full_matrix_triggers", []))
    target_sets = {name: GlobSet(policy["targets"].get(name, [])) for name in TARGETS}

    targets = {name: False for name in TARGETS}
    full_reason = None
    unmatched: list[str] = []

    for path in files:
        trigger = full_triggers.match(path)
        # A root manifest can be a policy-level trigger but still be local-only
        # (workspace member/path-package changes). Only a ``False`` override
        # suppresses the trigger; everything else stays fail-safe.
        if trigger and (trigger_overrides or {}).get(path) is not False:
            full_reason = full_reason or f"{path} matches full-matrix trigger {trigger}"
        for name, gs in target_sets.items():
            if gs.any(path):
                targets[name] = True
        known = any(gs.any(path) for gs in target_sets.values()) or ignore.any(path)
        if not known:
            unmatched.append(path)

    if unmatched:
        full_reason = full_reason or f"unclassified paths: {', '.join(sorted(unmatched)[:5])}"

    if full_reason:
        targets = {name: True for name in TARGETS}

    packages = package_manifests(files) if targets["rust"] else []
    workspace_touched = touches_workspace_manifest(files)
    local_workspace = bool(trigger_overrides) and workspace_touched and all(
        trigger_overrides.get(path) is False
        for path in files
        if path in WORKSPACE_FILES or path.startswith(WORKSPACE_DIRS)
    )
    workspace_full = full_reason is not None or (workspace_touched and not local_workspace)

    if full_reason:
        reason = full_reason
    elif local_workspace:
        reason = "local workspace-only change"
    elif not any(targets.values()):
        reason = "no code targets"
    else:
        reason = "path-selected"

    return {
        "files": files,
        "targets": targets,
        "packages": packages,
        "workspace_full": workspace_full,
        "full": full_reason is not None,
        "reason": reason,
    }


def apply_tier(result: dict, event_name: str | None) -> dict:
    """Attach the runner tier; full-trigger paths override the event default.

    PR 事件默认已是 coarse full（PR_PLATFORMS）；若命中 full-trigger 路径
    （依赖清单/契约/未分类），再升级到完整三平台 FULL_PLATFORMS。push 的
    quick 默认同样会被 full-trigger 升级。
    """
    result["tier"], result["platforms"] = tier_for(event_name)
    if result["full"]:
        # Contract/type/import changes and real dependency-graph changes cannot
        # be covered by a changed-package pass; keep the full matrix.
        result["tier"], result["platforms"] = "full", FULL_PLATFORMS
    return result


def read_changed(args, root: Path) -> tuple[list[str], str | None]:
    if args.changed_file:
        return list(args.changed_file), None
    if args.changed_files_file:
        path = Path(args.changed_files_file)
        return [line.strip() for line in path.read_text(encoding="utf-8").splitlines() if line.strip()], None
    try:
        base = args.base
        head = args.head
        if base is None or head is None:
            return [], "base/head not supplied"
        return changed_files(root, base, head), None
    except GitError as err:
        return [], str(err)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--base")
    parser.add_argument("--head")
    parser.add_argument("--changed-file", action="append", default=[])
    parser.add_argument("--changed-files-file")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--github-output", help="append key=value outputs to this file")
    parser.add_argument("--policy", type=Path, default=POLICY)
    parser.add_argument(
        "--event-name",
        default=os.environ.get("GITHUB_EVENT_NAME", "workflow_dispatch"),
        help="GitHub event name; pull_request selects the coarse full tier (full_tier=true)",
    )
    args = parser.parse_args(argv)

    policy = json.loads(args.policy.read_text(encoding="utf-8"))
    files, git_error = read_changed(args, args.root)
    overrides = full_trigger_overrides(
        args.root, args.base or "", args.head or "", files
    )
    result = classify(files, policy, overrides)
    if git_error:
        result["full"] = True
        result["reason"] = f"cannot compute diff: {git_error}"
        result["targets"] = {name: True for name in TARGETS}
        result["packages"] = []
        result["workspace_full"] = True
    result = apply_tier(result, args.event_name)

    if args.json:
        print(json.dumps(result, ensure_ascii=False, indent=2))
    else:
        print(f"select: {result['reason']}")
        for name in TARGETS:
            print(f"  {name}: {'true' if result['targets'][name] else 'false'}")

    if args.github_output:
        lines = [f"{name}={str(result['targets'][name]).lower()}" for name in TARGETS]
        lines.append(f"full={str(result['full']).lower()}")
        lines.append(f"full_tier={str(result['tier'] == 'full').lower()}")
        lines.append(f"platforms={json.dumps(result['platforms'])}")
        lines.append(f"packages={json.dumps(result['packages'])}")
        lines.append(f"workspace_full={str(result['workspace_full']).lower()}")
        lines.append(f"reason={result['reason']}")
        with open(args.github_output, "a", encoding="utf-8") as fh:
            fh.write("\n".join(lines) + "\n")
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as fh:
            fh.write(f"### C0 path selection\n\n{result['reason']}\n\n")
            for name in TARGETS:
                fh.write(f"- `{name}`: {result['targets'][name]}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
