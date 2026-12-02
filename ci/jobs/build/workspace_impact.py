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
