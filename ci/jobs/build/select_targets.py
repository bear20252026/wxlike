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

from lib.gitdiff import GitError, changed_files, diff_numstat  # noqa: E402
from lib.paths import GlobSet, normalize  # noqa: E402
from workspace_impact import (  # noqa: E402
    build_reverse_dependency_graph,
    full_trigger_overrides,
    reverse_dependency_closure,
)

ROOT = HERE.parents[2]
POLICY = HERE.parent / "policy" / "paths.json"
TARGETS = ("rust", "contract", "ui", "mobile", "desktop", "ci")
QUICK_PLATFORMS = ["ubuntu-latest"]
# 小改动快车道阈值（仅 pull_request）：变更行数 added+deleted 严格小于该值时
# 走 quick 层（full_tier=false、ubuntu 单平台、仅 changed packages）；>= 该值
# 或行数未知/二进制则回落 full。不限制文件数（以行数为准）。
SMALL_CHANGE_MAX_LINES = 5000
# 粗粒度 PR 门禁（r42/ci）：未命中快车道的小改动时，PR 也输出 full_tier=true，
# 但 platforms 只收窄 test/native 这两个 fromJSON(platforms) 动态矩阵；
# desktop-package 是静态三腿 include，不受此输出控制（见 docs/ci-triggers.md）。
PR_PLATFORMS = ["ubuntu-latest", "windows-latest"]
FULL_PLATFORMS = ["ubuntu-latest", "windows-latest", "macos-latest"]
PACKAGE_ROOTS = ("crates/", "server/")
WORKSPACE_FILES = ("Cargo.toml", "Cargo.lock", "rust-toolchain", "rust-toolchain.toml")
WORKSPACE_DIRS = (".cargo/",)


def tier_for(event_name: str | None) -> tuple[str, list[str]]:
    """默认层：PR 默认 coarse full（未知行数时 fail-safe）；push quick；其余 full。

    粗粒度 PR 门禁（r42/ci）：本机 token 无 ``workflow`` scope，不能改
    ``.github/workflows/**``（任何该路径改动都会被远端整体拒绝）。

    - ``pull_request`` → 默认 ``full`` + :data:`PR_PLATFORMS`（ubuntu+windows），
      即行数未知/不满足小改动条件时的 fail-safe 结果；命中
      :func:`is_small_change` 的 PR 会在 :func:`apply_tier` 被收窄为
      ``quick`` + ubuntu 单平台。``platforms`` 只收窄 ``test``/``native`` 两个
      ``fromJSON(platforms)`` 动态矩阵；``desktop-package`` 是静态三腿 include
      （含 macos），不受此控制。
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


def _direct_package_manifests(files: list[str], root: Path) -> list[str]:
    """Nearest owning ``Cargo.toml`` for changed files under ``crates/``/``server/``."""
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


def package_manifests_with_status(
    files: list[str], root: Path = ROOT
) -> tuple[list[str], bool]:
    """Changed-package manifests plus their transitive reverse-dependency closure.

    The quick tier (``full_tier=false``: routine pushes and the PR small-change
    fast lane) runs ``clippy``/``test`` against these manifests. Starting from
    the directly changed package manifests, :func:`reverse_dependency_closure`
    adds every workspace package that transitively depends on them, so a leaf
    crate change still lints/tests its reverse dependents (A3).

    Returns ``(manifests, graph_degraded)``. ``graph_degraded=True`` means the
    workspace graph could not be parsed (missing/invalid root manifest, bad
    member TOML, unreadable path dep); callers must fail safe by upgrading to
    the full matrix rather than silently testing only the changed leaf. On
    degradation we still return a best-effort broad list (all discoverable
    manifests) for output completeness; the workflow consumes ``full_tier``
    for the real full-workspace branch (``workspace_full`` is emitted but not
    consumed by any job ``if``).
    """
    direct = _direct_package_manifests(files, root)
    if not direct:
        return [], False
    try:
        reverse = build_reverse_dependency_graph(root)
        closure = reverse_dependency_closure(direct, reverse)
        return closure, False
    except Exception:
        # Fail-safe: never silently under-test. Best-effort enumerate every
        # in-root package manifest; the degraded flag makes classify() set
        # full=True so apply_tier upgrades to full/FULL_PLATFORMS.
        fallback: set[str] = set(direct)
        try:
            for manifest in root.glob("crates/**/Cargo.toml"):
                fallback.add(manifest.relative_to(root).as_posix())
            server_manifest = root / "server" / "Cargo.toml"
            if server_manifest.is_file():
                fallback.add("server/Cargo.toml")
        except OSError:
            pass
        return sorted(fallback), True


def package_manifests(files: list[str], root: Path = ROOT) -> list[str]:
    """Backward-compatible wrapper around :func:`package_manifests_with_status`."""
    return package_manifests_with_status(files, root)[0]


def touches_workspace_manifest(files: list[str]) -> bool:
    return any(path in WORKSPACE_FILES or path.startswith(WORKSPACE_DIRS) for path in files)


def classify(
    files: list[str],
    policy: dict,
    trigger_overrides: dict[str, bool] | None = None,
    root: Path = ROOT,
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

    packages, graph_degraded = (
        package_manifests_with_status(files, root) if targets["rust"] else ([], False)
    )
    if graph_degraded:
        # 依赖图解析失败必须 fail-safe：升级全矩阵，不能只测改动叶包。
        full_reason = full_reason or "workspace dependency graph unreadable; fail-safe full matrix"

    if full_reason:
        targets = {name: True for name in TARGETS}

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


def is_small_change(result: dict, changed_lines: int | None) -> bool:
    """PR 小改动快车道判定（纯函数，仅看分类结果与行数统计）。

    - ``changed_lines`` 必须已知且**严格小于** :data:`SMALL_CHANGE_MAX_LINES`
      （4999 走快车道，5000 及以上走 full）；``None``（未知/二进制/统计失败）
      一律不满足。
    - 命中 full-matrix trigger 或未分类路径时 ``classify`` 已把 ``full`` 置为
      ``True``；真实 workspace 依赖图变化使 ``workspace_full=True``。两者任一
      成立都不满足。local workspace-only 改动（如仅增补本地成员/path 包）保持
      ``full=False`` 且 ``workspace_full=False``，可按行数走快车道。
    - 不限制文件数（2026-12 用户口径：以 added+deleted 行数为准）。
    """
    if changed_lines is None or changed_lines < 0:
        return False
    if changed_lines >= SMALL_CHANGE_MAX_LINES:
        return False
    if result.get("full") or result.get("workspace_full"):
        return False
    return True


def apply_tier(result: dict, event_name: str | None, changed_lines: int | None = None) -> dict:
    """Attach the runner tier; fail-safe by default when stats are unknown.

    - ``changed_lines`` 默认 ``None``：无法判断小改动 → 保持 PR coarse full
      （``full_tier=true`` + PR_PLATFORMS）。旧调用方/测试不传统计时不会被
      放宽，只有显式传入行数统计且满足 :func:`is_small_change` 才走快车道。
    - 满足快车道的 ``pull_request``：``tier="quick"``、``full_tier=false``、
      ``platforms=["ubuntu-latest"]``；deep 作业（native/doc/wasm/wasm-browser/
      pg-migration/coverage/image/ingest-image/e2e/performance/desktop/
      desktop-package）被既有 ``full_tier AND`` 门跳过，``clippy``/``test``
      走 changed packages 分支（仅 ubuntu 单平台）。
    - 命中 full-trigger / 未分类（``result["full"]``）一律升级为完整三平台
      ``FULL_PLATFORMS``，与行数无关。
    - 附加元数据 ``small_change`` / ``changed_lines`` 仅写入结果 JSON，
      **不**新增 workflow 消费的 select output（``--github-output`` 键集合不变）。
    """
    result["tier"], result["platforms"] = tier_for(event_name)
    small = False
    if result["full"]:
        # Contract/type/import changes and real dependency-graph changes cannot
        # be covered by a changed-package pass; keep the full matrix.
        result["tier"], result["platforms"] = "full", FULL_PLATFORMS
    elif event_name == "pull_request" and is_small_change(result, changed_lines):
        result["tier"], result["platforms"] = "quick", list(QUICK_PLATFORMS)
        small = True
    result["small_change"] = small
    result["changed_lines"] = changed_lines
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
        help="GitHub event name; pull_request defaults to coarse full and narrows to quick for small changes (<5000 changed lines)",
    )
    args = parser.parse_args(argv)

    policy = json.loads(args.policy.read_text(encoding="utf-8"))
    files, git_error = read_changed(args, args.root)
    overrides = full_trigger_overrides(
        args.root, args.base or "", args.head or "", files
    )
    result = classify(files, policy, overrides, root=args.root)
    changed_lines = None
    if git_error:
        result["full"] = True
        result["reason"] = f"cannot compute diff: {git_error}"
        result["targets"] = {name: True for name in TARGETS}
        result["packages"] = []
        result["workspace_full"] = True
    elif (
        args.base
        and args.head
        and not args.changed_file
        and not args.changed_files_file
    ):
        # 只有真实 base...head diff 才统计行数；--changed-file 夹具或统计失败
        # （None / 二进制）保持未知 → apply_tier fail-safe 回 full。
        changed_lines = diff_numstat(args.root, args.base, args.head)
    result = apply_tier(result, args.event_name, changed_lines=changed_lines)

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
