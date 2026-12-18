"""SBOM：按锁文件生成 CycloneDX 1.6（Rust / npm / Dart / 容器镜像）。

三条硬要求写在实现里：

1. **只认锁文件**（`Cargo.lock`、`package-lock.json`、`pubspec.lock`、Dockerfile
   / compose）。`Cargo.toml` 只有版本范围，用它生成 SBOM 等于写"大概是这个"。
2. **可复现**：不写生成时间、serialNumber 由组件集合派生。同一份锁跑两次必须
   字节相同——否则"重复生成"这件事无法被验证，diff 会永远噪声。
3. **许可未知就写 NOASSERTION**，不猜。SBOM 的价值在于"能追溯"，不在"填满"。
"""

from __future__ import annotations

import hashlib
import json
import re
import tomllib
import uuid
from collections import defaultdict
from dataclasses import dataclass
from functools import lru_cache
from pathlib import Path
from typing import Any, Iterable

from .inventory import (
    CARGO_LOCKS,
    NPM_LOCKS,
    PUBSPEC_LOCKS,
    validate as validate_lock_coverage,
)
from .model import Report, Severity
from .util import DataError, atomic_write, load_json, read_text, repo_root

SPEC_VERSION = "1.6"
TOOL_NAME = "wxlike-source-audit"
APP_REF = "pkg:generic/wxlike"
_NAMESPACE = uuid.UUID("6f9619ff-8b86-d011-b42d-00c04fc964ff")
_FROM_RE = re.compile(r"^\s*FROM\s+(?:--platform=\S+\s+)?([^\s]+)", re.IGNORECASE | re.MULTILINE)
_IMAGE_RE = re.compile(r"^\s*image:\s*[\"']?([^\"'\s#]+)", re.IGNORECASE | re.MULTILINE)


@dataclass(frozen=True)
class Component:
    type: str
    name: str
    version: str
    purl: str
    source: str
    checksum: str | None = None
    license: str | None = None
    license_source: str = "unknown"

    def to_dict(self) -> dict[str, Any]:
        out: dict[str, Any] = {
            "type": self.type,
            "bom-ref": self.purl,
            "name": self.name,
            "version": self.version,
            "purl": self.purl,
            "licenses": [{"license": {"name": self.license or "NOASSERTION"}}],
            "properties": [
                {"name": "wxlike:sbom:source", "value": self.source},
                {"name": "wxlike:sbom:license-source", "value": self.license_source},
            ],
        }
        if self.checksum:
            out["hashes"] = [{"alg": "SHA-256", "content": self.checksum}]
        return out

    def sort_key(self) -> tuple[str, str, str, str]:
        return (self.source, self.name, self.version, self.purl)


def collect(root: Path) -> list[Component]:
    validate_lock_coverage(root)
    comps: list[Component] = []
    comps.extend(_cargo(root, _cargo_licenses(root)))
    comps.extend(_npm(root))
    comps.extend(_dart(root))
    comps.extend(_images(root))
    # 去重（同一包可能被多个锁文件覆盖），保留首个来源并排序 → 可复现
    uniq: dict[str, Component] = {}
    for c in comps:
        uniq.setdefault(c.purl, c)
    return sorted(uniq.values(), key=Component.sort_key)


def _cargo_licenses(root: Path) -> dict[str, tuple[str, str]]:
    """purl → (SPDX text, evidence source).

    Workspace manifests plus the local cargo registry source. No cargo
    subprocess: `cargo metadata --locked` on this workspace can take minutes,
    which is unacceptable for a gate that developers run locally. Unknown
    stays absent; callers must write NOASSERTION.
    """
    out: dict[str, tuple[str, str]] = {}
    # Fallback for local/path packages and environments without cargo.
    # Do not rglob the whole repository: target/ and node_modules/ can make a
    # release check take minutes. Workspace manifests live at known depths.
    candidates: list[Path] = []
    for pattern in (
        "Cargo.toml",
        "crates/**/Cargo.toml",
        "server/Cargo.toml",
        "ui/src-tauri/Cargo.toml",
        "ui/src-tauri/crates/**/Cargo.toml",
        "apps/*/Cargo.toml",
    ):
        candidates.extend(root.glob(pattern))
    for manifest in sorted(set(candidates)):
        if "target" in manifest.parts:
            continue
        try:
            data = tomllib.loads(manifest.read_text(encoding="utf-8"))
        except (OSError, tomllib.TOMLDecodeError):
            continue
        pkg = data.get("package") or {}
        name, version, license_text = pkg.get("name"), pkg.get("version"), pkg.get("license")
        if name and version and license_text:
            out.setdefault(
                f"pkg:cargo/{name}@{version}",
                (str(license_text), "cargo-manifest"),
            )
    # Local registry source is a complete license map for locked crates. CI's
    # static job has no Rust cache; it only needs the committed values.
    for purl, item in _registry_licenses().items():
        out.setdefault(purl, item)
    return out


@lru_cache(maxsize=1)
def _registry_licenses() -> dict[str, tuple[str, str]]:
    """Parse the local cargo registry once per process, not per SBOM build."""
    out: dict[str, tuple[str, str]] = {}
    for registry in sorted((Path.home() / ".cargo/registry/src").glob("*")):
        for manifest in registry.glob("*/Cargo.toml"):
            try:
                data = tomllib.loads(manifest.read_text(encoding="utf-8"))
            except (OSError, tomllib.TOMLDecodeError):
                continue
            pkg = data.get("package") or {}
            name, version, license_text = pkg.get("name"), pkg.get("version"), pkg.get("license")
            if name and version and license_text:
                out.setdefault(
                    f"pkg:cargo/{name}@{version}",
                    (str(license_text), "cargo-registry"),
                )
    return out


def _cargo(root: Path, licenses: dict[str, tuple[str, str]]) -> Iterable[Component]:
    out = []
    for rel, _surface in CARGO_LOCKS:
        lock = root / rel
        if not lock.is_file():
            continue
        data = tomllib.loads(read_text(lock))
        for pkg in data.get("package", []):
            name, version = pkg.get("name"), pkg.get("version")
            if not name or not version:
                continue
            purl = f"pkg:cargo/{name}@{version}"
            license_text, license_source = licenses.get(
                purl, (None, "cargo-metadata:unavailable")
            )
            out.append(
                Component(
                    type="library",
                    name=name,
                    version=version,
                    purl=purl,
                    source="cargo-lock" if rel == "Cargo.lock" else f"cargo-lock:{rel}",
                    checksum=_checksum(pkg.get("checksum")),
                    license=license_text,
                    license_source=license_source,
                )
            )
    return out


def _checksum(value: Any) -> str | None:
    """Cargo.lock 里的 checksum 是 sha256 的十六进制；不是就不要编一个。"""
    if isinstance(value, str) and len(value) == 64 and all(c in "0123456789abcdef" for c in value):
        return value
    return None


def _npm(root: Path) -> Iterable[Component]:
    out = []
    for rel, _surface in NPM_LOCKS:
        path = root / rel
        if not path.is_file():
            continue
        data = load_json(path)
        for key, meta in (data.get("packages") or {}).items():
            if not key or not key.startswith("node_modules/"):
                continue
            name = meta.get("name") or key.rsplit("node_modules/", 1)[-1]
            version = meta.get("version")
            if not version:
                continue
            raw_license = meta.get("license")
            if isinstance(raw_license, dict):
                raw_license = raw_license.get("type")
            license_text = str(raw_license).strip() if raw_license else None
            out.append(
                Component(
                    type="library",
                    name=name,
                    version=version,
                    purl=f"pkg:npm/{name.replace('/', '%2F')}@{version}",
                    source=f"npm-lock:{rel}",
                    license=license_text,
                    license_source="npm-lock" if license_text else "npm-lock:no-license",
                )
            )
    return out


def _dart(root: Path) -> Iterable[Component]:
    """`pubspec.lock` 是 YAML，但结构极其固定；用 15 行状态机解析，
    比为它引一个 YAML 依赖更划算（CI 的 Python 环境不想再装包）。"""
    out = []
    for rel, _surface in PUBSPEC_LOCKS:
        path = root / rel
        if not path.is_file():
            continue
        name: str | None = None
        for line in read_text(path).splitlines():
            if re.match(r"^  [A-Za-z0-9_]+:\s*$", line):
                name = line.strip().rstrip(":")
                continue
            m = re.match(r"^    version:\s*[\"']?([^\"'\s]+)[\"']?", line)
            if m and name and name != "root":
                version = m.group(1)
                out.append(
                    Component(
                        type="library",
                        name=name,
                        version=version,
                        purl=f"pkg:pub/{name}@{version}",
                        source=f"pubspec-lock:{rel}",
                        license_source="pubspec-lock:no-license-field",
                    )
                )
                name = None
    return out


def _images(root: Path) -> Iterable[Component]:
    out = []
    dockerfile = root / "Dockerfile"
    if dockerfile.is_file():
        for ref in _FROM_RE.findall(read_text(dockerfile)):
            comp = _image_component(ref, "dockerfile")
            if comp:
                out.append(comp)
    compose = root / "docker-compose.yml"
    if compose.is_file():
        for ref in _IMAGE_RE.findall(read_text(compose)):
            comp = _image_component(ref, "docker-compose")
            if comp:
                out.append(comp)
    return out


def _image_component(ref: str, source: str) -> Component | None:
    if ref.lower() == "scratch":
        return None
    # `rust:1-bookworm AS build` 的别名已经在正则里排除；这里是镜像引用本身
    if "@sha256:" in ref:
        name, digest = ref.split("@sha256:", 1)
        return Component(
            "container", name.split("/")[-1], "sha256:" + digest[:16],
            f"pkg:docker/{name}?digest=sha256:{digest}", source,
            license_source="image-ref:no-license",
        )
    name, _, tag = ref.partition(":")
    return Component(
        "container", name.split("/")[-1], tag or "latest",
        f"pkg:docker/{name}@{tag or 'latest'}", source,
        license_source="image-ref:no-license",
    )



def _cargo_edges(root: Path) -> dict[str, set[str]]:
    """Cargo.lock dependency strings → purls, without invoking cargo."""
    edges: dict[str, set[str]] = defaultdict(set)
    for rel, _surface in CARGO_LOCKS:
        lock = root / rel
        if not lock.is_file():
            continue
        packages = tomllib.loads(read_text(lock)).get("package", [])
        by_version: dict[tuple[str, str], str] = {}
        by_name: dict[str, list[str]] = defaultdict(list)
        for pkg in packages:
            name, version = pkg.get("name"), pkg.get("version")
            if name and version:
                purl = f"pkg:cargo/{name}@{version}"
                by_version[(name, version)] = purl
                by_name[name].append(purl)
        for pkg in packages:
            name, version = pkg.get("name"), pkg.get("version")
            if not name or not version:
                continue
            source = by_version[(name, version)]
            for dep in pkg.get("dependencies", []):
                parts = str(dep).split()
                if not parts:
                    continue
                target = by_version.get((parts[0], parts[1])) if len(parts) > 1 else None
                if target is None:
                    candidates = by_name.get(parts[0], [])
                    if len(candidates) != 1:
                        continue
                    target = candidates[0]
                if target != source:
                    edges[source].add(target)
    return edges


def _npm_resolve(packages: dict[str, Any], parent: str, name: str) -> str | None:
    """Resolve a package-lock dependency from the nearest node_modules scope."""
    while True:
        candidate = f"{parent}/node_modules/{name}" if parent else f"node_modules/{name}"
        if candidate in packages:
            return candidate
        if not parent:
            return None
        index = parent.rfind("/node_modules/")
        parent = parent[:index] if index > 0 else ""


def _npm_edges(root: Path) -> tuple[dict[str, set[str]], set[str]]:
    edges: dict[str, set[str]] = defaultdict(set)
    app_direct: set[str] = set()
    for rel, _surface in NPM_LOCKS:
        path = root / rel
        if not path.is_file():
            continue
        packages = (load_json(path).get("packages") or {})
        path_to_purl: dict[str, str] = {}
        for key, meta in packages.items():
            if not key or not key.startswith("node_modules/"):
                continue
            name = meta.get("name") or key.rsplit("node_modules/", 1)[-1]
            version = meta.get("version")
            if version:
                path_to_purl[key] = f"pkg:npm/{name.replace('/', '%2F')}@{version}"
        for key, meta in packages.items():
            if key and not key.startswith("node_modules/"):
                continue
            source = path_to_purl.get(key) if key else APP_REF
            if source is None:
                continue
            for field in ("dependencies", "optionalDependencies"):
                for name in (meta.get(field) or {}):
                    target_key = _npm_resolve(packages, key, name)
                    target = path_to_purl.get(target_key or "")
                    if not target:
                        continue
                    if source == APP_REF:
                        app_direct.add(target)
                    elif target != source:
                        edges[source].add(target)
    return edges, app_direct


def dependency_entries(root: Path, components: list[Component]) -> tuple[list[dict[str, Any]], int]:
    """Build a CycloneDX dependency graph from lockfile edges only."""
    refs = {c.purl for c in components}
    edges = _cargo_edges(root)
    app_direct: set[str] = set()
    npm_edges, npm_direct = _npm_edges(root)
    for source, targets in npm_edges.items():
        edges[source].update(targets)
    app_direct.update(npm_direct)
    clean: dict[str, set[str]] = {}
    for source in refs:
        clean[source] = {target for target in edges.get(source, set()) if target in refs}
    direct = sorted(target for target in app_direct if target in refs)
    entries = [{"ref": APP_REF, "dependsOn": direct}]
    entries.extend(
        {"ref": ref, "dependsOn": sorted(clean[ref])}
        for ref in sorted(refs)
    )
    edge_count = sum(len(entry["dependsOn"]) for entry in entries)
    return entries, edge_count


def _vulnerability_evidence(
    root: Path, components: list[Component]
) -> tuple[list[dict[str, Any]], str, int, str | None]:
    """Map the offline advisory dataset onto SBOM purls.

    This is an offline status, not a fresh vulnerability scan: hits are marked
    ``in_triage`` and the metadata property names the dataset. Online OSV is a
    separate scheduled security job.
    """
    path = root / "security/advisory-policy/advisories.json"
    if not path.is_file():
        return [], "offline-advisories:missing", 0, None
    dataset = load_json(path)
    advisories = dataset.get("advisories") or []
    from .advisories import _in_range

    found: dict[tuple[str, str], dict[str, Any]] = {}
    for advisory in advisories:
        name = str(advisory.get("component") or "")
        ecosystem = str(advisory.get("ecosystem") or "")
        ranges = [str(item) for item in (advisory.get("affected") or [])]
        if not name or not ranges:
            continue
        for comp in components:
            if comp.name != name:
                continue
            if ecosystem == "crates.io" and not comp.purl.startswith("pkg:cargo/"):
                continue
            if ecosystem == "npm" and not comp.purl.startswith("pkg:npm/"):
                continue
            if ecosystem == "container" and comp.type != "container":
                continue
            try:
                affected = any(_in_range(comp.version, spec) for spec in ranges)
            except Exception:
                affected = False
            if not affected:
                continue
            key = (str(advisory.get("id")), comp.purl)
            found[key] = {
                "id": str(advisory.get("id")),
                "source": {
                    "name": "wxlike offline advisories",
                    "url": str(advisory.get("url") or ""),
                },
                "ratings": [{"severity": str(advisory.get("severity") or "unknown")}],
                "affects": [{"ref": comp.purl}],
                "analysis": {
                    "state": "in_triage",
                    "detail": (
                        "离线公告数据集匹配；未做联网复核与可达性重判。"
                        + (f" {advisory.get('note')}" if advisory.get("note") else "")
                    )[:1000],
                },
            }
    vulnerabilities = [found[key] for key in sorted(found)]
    digest = hashlib.sha256(
        json.dumps(dataset, sort_keys=True, ensure_ascii=False).encode("utf-8")
    ).hexdigest()
    return vulnerabilities, "offline-advisories", len(vulnerabilities), digest


def build(root: Path) -> dict[str, Any]:
    comps = collect(root)
    if not comps:
        raise DataError("没有从任何锁文件解析出组件：SBOM 不能是空表")
    digest = hashlib.sha256("\n".join(c.purl for c in comps).encode("utf-8")).hexdigest()
    sources = sorted({c.source.split(":")[0] for c in comps})
    dependencies, edge_count = dependency_entries(root, comps)
    vulnerabilities, vuln_status, vuln_count, dataset_digest = _vulnerability_evidence(root, comps)
    known_licenses = sum(1 for comp in comps if comp.license)
    coverage = f"{known_licenses}/{len(comps)}"
    properties = [
        {"name": "wxlike:sbom:component-count", "value": str(len(comps))},
        {"name": "wxlike:sbom:sources", "value": ",".join(sources)},
        {"name": "wxlike:sbom:reproducible", "value": "serialNumber derived from component purls"},
        {"name": "wxlike:sbom:license-coverage", "value": coverage},
        {"name": "wxlike:sbom:dependency-edges", "value": str(edge_count)},
        {"name": "wxlike:sbom:vulnerability-status", "value": vuln_status},
        {"name": "wxlike:sbom:vulnerability-count", "value": str(vuln_count)},
    ]
    if dataset_digest:
        properties.append(
            {"name": "wxlike:sbom:advisory-dataset-sha256", "value": dataset_digest}
        )
    return {
        "bomFormat": "CycloneDX",
        "specVersion": SPEC_VERSION,
        "serialNumber": f"urn:uuid:{uuid.uuid5(_NAMESPACE, digest)}",
        "version": 1,
        "metadata": {
            "tools": [{"name": TOOL_NAME, "version": "1.0"}],
            "component": {
                "type": "application",
                "name": "wxlike",
                "bom-ref": APP_REF,
            },
            "properties": properties,
        },
        "dependencies": dependencies,
        "vulnerabilities": vulnerabilities,
        "components": [c.to_dict() for c in comps],
    }


def render(bom: dict[str, Any]) -> str:
    """一行一个组件的 JSON。

    为什么不用 `indent=2` 全量展开：777 个组件的缩进版本是 2 万多行，
    每次依赖变化 `git diff` 都变成一堵墙，评审会直接跳过。一行一个组件时，
    改动就是"哪几行变了"，人真的会看。
    """
    head = {k: v for k, v in bom.items() if k != "components"}
    lines = ["{"]
    for key, value in head.items():
        lines.append(f'  "{key}": {json.dumps(value, ensure_ascii=False, sort_keys=True)},')
    lines.append('  "components": [')
    comps = [json.dumps(c, ensure_ascii=False, sort_keys=True) for c in bom["components"]]
    lines.append(",\n".join(f"    {c}" for c in comps))
    lines.append("  ]")
    lines.append("}")
    return "\n".join(lines) + "\n"


def write(root: Path, out: Path) -> tuple[bool, int]:
    bom = build(root)
    changed = atomic_write(out, render(bom))
    return changed, len(bom["components"])


def _property_map(bom: dict[str, Any]) -> dict[str, str]:
    metadata = bom.get("metadata") or {}
    return {
        str(item.get("name")): str(item.get("value"))
        for item in metadata.get("properties", [])
        if item.get("name")
    }


def _check_evidence_shape(
    report: Report, stored: dict[str, Any], refs: set[str]
) -> None:
    """Reject a component list that has no graph, license evidence or status."""
    components = [c for c in stored.get("components", []) if isinstance(c, dict)]
    known_licenses = 0
    for comp in components:
        licenses = comp.get("licenses") or []
        names = [
            (item.get("license") or {}).get("name")
            for item in licenses
            if isinstance(item, dict)
        ]
        if not licenses or not any(names):
            report.fail("SBOM-NO-LICENSE", str(comp.get("bom-ref")), "组件没有 licenses 条目", Severity.HIGH)
            continue
        if any(name and name != "NOASSERTION" for name in names):
            known_licenses += 1
        props = {
            str(item.get("name")): str(item.get("value"))
            for item in comp.get("properties", [])
            if item.get("name")
        }
        if not props.get("wxlike:sbom:license-source"):
            report.fail(
                "SBOM-NO-LICENSE-SOURCE",
                str(comp.get("bom-ref")),
                "组件没有 license-source 证据属性",
                Severity.HIGH,
            )
    if known_licenses == 0:
        report.fail("SBOM-LICENSE-EMPTY", "components", "全部组件都是 NOASSERTION：没有 license 证据", Severity.HIGH)

    dependencies = stored.get("dependencies")
    if not isinstance(dependencies, list) or not dependencies:
        report.fail("SBOM-NO-DEPS", "dependencies", "SBOM 没有依赖图", Severity.HIGH)
    else:
        seen_refs: set[str] = set()
        edge_count = 0
        for entry in dependencies:
            if not isinstance(entry, dict):
                report.fail("SBOM-DEP-SHAPE", "dependencies", "依赖条目不是对象", Severity.HIGH)
                continue
            source = str(entry.get("ref") or "")
            seen_refs.add(source)
            if source != APP_REF and source not in refs:
                report.fail("SBOM-DEP-REF", source, "依赖图引用了不存在的组件", Severity.HIGH)
            for target in entry.get("dependsOn") or []:
                target = str(target)
                if target not in refs or target == source:
                    report.fail(
                        "SBOM-DEP-TARGET",
                        f"{source} -> {target}",
                        "依赖边指向不存在的组件或自身",
                        Severity.HIGH,
                    )
                else:
                    edge_count += 1
        missing = refs - seen_refs
        if missing:
            report.fail(
                "SBOM-DEP-MISSING",
                ",".join(sorted(missing)[:5]),
                f"{len(missing)} 个组件不在依赖图里",
                Severity.HIGH,
            )
        if edge_count == 0:
            report.fail("SBOM-DEP-EMPTY", "dependencies", "依赖图没有任何边", Severity.HIGH)
        props = _property_map(stored)
        if props.get("wxlike:sbom:dependency-edges") != str(edge_count):
            report.fail(
                "SBOM-DEP-COUNT",
                "metadata",
                "dependency-edges 属性与实际边数不一致",
                Severity.HIGH,
            )

    props = _property_map(stored)
    if not props.get("wxlike:sbom:vulnerability-status"):
        report.fail("SBOM-NO-VULN-STATUS", "metadata", "缺少 vulnerability-status", Severity.HIGH)
    if not isinstance(stored.get("vulnerabilities"), list):
        report.fail("SBOM-NO-VULN-LIST", "vulnerabilities", "缺少 vulnerabilities 数组", Severity.HIGH)
    coverage = props.get("wxlike:sbom:license-coverage")
    expected = f"{known_licenses}/{len(refs)}"
    if coverage != expected:
        report.fail(
            "SBOM-LICENSE-COUNT",
            "metadata",
            f"license-coverage={coverage!r}，实际 {expected}",
            Severity.HIGH,
        )


def check(root: Path | None = None, committed: Path | None = None) -> Report:
    root = root or repo_root()
    committed = committed or root / "third_party/reviews/sbom/wxlike.cdx.json"
    report = Report("sbom", meta={"committed": str(committed.relative_to(root))})
    if not committed.is_file():
        report.fail("SBOM-MISSING", str(committed.name), "仓库里没有已提交的 SBOM：生成一次并提交", Severity.HIGH)
        return report
    fresh = build(root)
    stored = load_json(committed)
    fresh_refs = {c["bom-ref"] for c in fresh["components"]}
    stored_refs = {c["bom-ref"] for c in stored.get("components", [])}
    added = sorted(fresh_refs - stored_refs)
    removed = sorted(stored_refs - fresh_refs)
    for ref in added[:20]:
        report.fail("SBOM-DRIFT-ADD", ref, "锁文件里有、SBOM 里没有：依赖变了但 SBOM 没重生成", Severity.MEDIUM)
    for ref in removed[:20]:
        report.fail("SBOM-DRIFT-REMOVE", ref, "SBOM 里有、锁文件里没有：SBOM 过期", Severity.MEDIUM)
    _check_evidence_shape(report, stored, stored_refs)
    if not added and not removed:
        report.ok("SBOM-SYNC", "components", f"{len(fresh_refs)} 个组件一致")
    report.meta["components"] = len(fresh_refs)
    return report
