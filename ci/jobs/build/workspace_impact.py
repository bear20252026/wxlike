#!/usr/bin/env python3
"""Decide whether root workspace manifest changes are local-only.

``Cargo.toml`` and ``Cargo.lock`` are full-matrix triggers because a registry
dependency change can affect every platform and every crate. Adding a local
workspace member or a path-only package is different: the changed-package pass
can compile it, and the lockfile only gains local entries. Keep the full matrix
for real dependency-graph changes, but do not charge it for a local extraction.
"""

from __future__ import annotations

import sys
import tomllib
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent))

from lib.gitdiff import GitError, file_at, merge_base  # noqa: E402


class WorkspaceImpactError(ValueError):
    """The manifest could not be compared safely."""


def _load_toml(text: str, label: str) -> dict:
    try:
        return tomllib.loads(text)
    except tomllib.TOMLDecodeError as err:
        raise WorkspaceImpactError(f"{label}: {err}") from err


def _without_workspace_members(doc: dict) -> tuple[dict, object]:
    workspace = dict(doc.get("workspace", {}))
    members = workspace.pop("members", None)
    rest = {key: value for key, value in doc.items() if key != "workspace"}
    return {**rest, "workspace": workspace}, members


def only_workspace_members_changed(old_text: str, new_text: str) -> bool:
    """True only when the sole root Cargo.toml change is adding members."""
    old = _load_toml(old_text, "old Cargo.toml")
    new = _load_toml(new_text, "new Cargo.toml")
    if old == new:
        return True
    old_rest, old_members = _without_workspace_members(old)
    new_rest, new_members = _without_workspace_members(new)
    old_set = set(old_members or [])
    new_set = set(new_members or [])
    # Removing a member can break dependents that still reference it; only an
    # additive change is safe for the changed-package pass.
    return old_rest == new_rest and old_set < new_set


def _lock_signatures(doc: dict) -> set[tuple]:
    signatures: set[tuple] = set()
    for pkg in doc.get("package", []):
        if not isinstance(pkg, dict) or "name" not in pkg or "version" not in pkg:
            raise WorkspaceImpactError("Cargo.lock package entry is malformed")
        signatures.add(
            (
                pkg["name"],
                pkg["version"],
                pkg.get("source"),
                pkg.get("checksum"),
                tuple(pkg.get("dependencies", [])),
            )
        )
    return signatures


def _local_identities(doc: dict) -> set[tuple[str, str]]:
    return {
        (pkg["name"], pkg["version"])
        for pkg in doc.get("package", [])
        if isinstance(pkg, dict)
        and "name" in pkg
        and "version" in pkg
        and pkg.get("source") is None
    }


def only_local_lock_packages_changed(old_text: str, new_text: str) -> bool:
    """True when every changed lock package is a path package.

    Registry/git packages carry a ``source`` in Cargo.lock. A change to one of
    those, including a checksum or dependency-edge change, still needs the full
    matrix. A new path package (no ``source``) is local to this workspace and
    is covered by the changed-package pass.
    """
    old = _load_toml(old_text, "old Cargo.lock")
    new = _load_toml(new_text, "new Cargo.lock")
    if old.get("version") != new.get("version"):
        return False
    old_rest = {key: value for key, value in old.items() if key not in ("package", "version")}
    new_rest = {key: value for key, value in new.items() if key not in ("package", "version")}
    if old_rest != new_rest:
        return False
    # A removed local package can still be referenced by a dependent. Only
    # additive local-package changes are safe for the changed-package pass.
    if _local_identities(old) - _local_identities(new):
        return False
    changed = _lock_signatures(old) ^ _lock_signatures(new)
    return all(source is None for _, _, source, _, _ in changed)


class WorkspaceGraphError(ValueError):
    """The workspace dependency graph could not be parsed safely."""


def _workspace_member_dirs(root: Path, doc: dict) -> list[Path]:
    """Resolve ``workspace.members`` entries (literal dirs or glob patterns)."""
    ws = doc.get("workspace", {}) or {}
    raw_members = ws.get("members", []) or []
    excludes = [str(entry).rstrip("/") for entry in (ws.get("exclude", []) or [])]
    dirs: list[Path] = []
    for entry in raw_members:
        if any(ch in entry for ch in "*?["):
            candidates = sorted(p for p in root.glob(entry) if p.is_dir())
        else:
            candidates = [root / entry]
        for directory in candidates:
            if not (directory / "Cargo.toml").is_file():
                continue
            try:
                rel = directory.resolve().relative_to(root.resolve()).as_posix()
            except ValueError:
                continue
            if any(rel == ex or rel.startswith(ex + "/") for ex in excludes):
                continue
            dirs.append(directory)
    return dirs


def _iter_package_deps(pkg_doc: dict):
    """Yield ``(dep_name, spec)`` across normal/build/dev and target-specific sections."""
    sections = ("dependencies", "build-dependencies", "dev-dependencies")
    for section in sections:
        for name, spec in (pkg_doc.get(section) or {}).items():
            yield name, spec
    for target_doc in (pkg_doc.get("target") or {}).values():
        if not isinstance(target_doc, dict):
            continue
        for section in sections:
            for name, spec in (target_doc.get(section) or {}).items():
                yield name, spec


def _resolve_internal_dep(
    root: Path,
    manifest_dir: Path,
    dep_name: str,
    spec: object,
    workspace_deps: dict,
) -> str | None:
    """Resolve a ``path`` / ``workspace=true`` dependency to an in-root manifest rel path.

    Registry dependencies (string version or dict without a path) are not
    workspace packages and return ``None``. A ``workspace = true`` reference is
    resolved through ``[workspace.dependencies]``; only a path entry there can
    point at an internal package.
    """
    if isinstance(spec, str) or not isinstance(spec, dict):
        return None
    path = spec.get("path")
    base = manifest_dir
    if path is None and spec.get("workspace") is True:
        workspace_spec = workspace_deps.get(dep_name)
        if isinstance(workspace_spec, dict):
            path = workspace_spec.get("path")
            # ``[workspace.dependencies]`` 里的 path 相对 workspace 根解析，
            # 不是相对引用它的成员包目录。
            base = root
    if not path:
        return None
    candidate = base / str(path)
    if candidate.is_dir():
        candidate = candidate / "Cargo.toml"
    if not candidate.is_file():
        return None
    try:
        return candidate.resolve().relative_to(root.resolve()).as_posix()
    except ValueError:
        return None


def build_reverse_dependency_graph(root: Path) -> dict[str, set[str]]:
    """Parse the workspace and return ``dependency_manifest -> dependent_manifests``.

    Only internal path edges are recorded: explicit ``path =`` dependencies and
    ``workspace = true`` references resolved via ``[workspace.dependencies]``
    path entries, across ``[dependencies]``/``[build-dependencies]``/
    ``[dev-dependencies]`` and ``[target.*.dependencies]`` sections. Registry
    dependencies are ignored. Every member manifest is parsed; a malformed
    manifest raises :class:`WorkspaceImpactError` (a ``ValueError`` subclass) so
    callers fail safe instead of silently testing only the changed leaf crate.
    """
    root = root.resolve()
    root_doc = _load_toml((root / "Cargo.toml").read_text(encoding="utf-8"), "root Cargo.toml")
    workspace_deps = (root_doc.get("workspace", {}) or {}).get("dependencies", {}) or {}
    member_dirs = _workspace_member_dirs(root, root_doc)

    manifests: dict[str, dict] = {}
    for directory in member_dirs:
        manifest_path = directory / "Cargo.toml"
        rel = manifest_path.resolve().relative_to(root).as_posix()
        manifests[rel] = _load_toml(
            manifest_path.read_text(encoding="utf-8"), f"{rel}"
        )

    reverse: dict[str, set[str]] = {}
    for rel, pkg_doc in manifests.items():
        manifest_dir = (root / rel).parent
        for dep_name, spec in _iter_package_deps(pkg_doc):
            dep_rel = _resolve_internal_dep(
                root, manifest_dir, dep_name, spec, workspace_deps
            )
            if dep_rel is not None:
                reverse.setdefault(dep_rel, set()).add(rel)
    return reverse


def reverse_dependency_closure(
    seed_manifests: list[str], reverse: dict[str, set[str]]
) -> list[str]:
    """Transitive reverse-dependency closure: seeds plus every package depending on them."""
    seen: set[str] = set()
    stack = list(seed_manifests)
    while stack:
        current = stack.pop()
        if current in seen:
            continue
        seen.add(current)
        for dependent in reverse.get(current, ()):
            if dependent not in seen:
                stack.append(dependent)
    return sorted(seen)


def full_trigger_overrides(
    root: Path, base: str, head: str, files: list[str]
) -> dict[str, bool]:
    """Return ``path -> still_full`` for root manifests that can be refined.

    Missing/unreadable files return no override, so the caller keeps the policy
    default (full matrix). This is intentionally fail-safe.
    """
    wanted = [path for path in ("Cargo.toml", "Cargo.lock") if path in files]
    if not wanted or not base or not head:
        return {}
    try:
        base_rev = merge_base(root, base, head)
        overrides: dict[str, bool] = {}
        for path in wanted:
            old = file_at(root, base_rev, path)
            new = file_at(root, head, path)
            if path == "Cargo.toml":
                local = only_workspace_members_changed(old, new)
            else:
                local = only_local_lock_packages_changed(old, new)
            overrides[path] = not local
        return overrides
    except (GitError, WorkspaceImpactError, OSError):
        return {}
