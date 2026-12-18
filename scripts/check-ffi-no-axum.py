#!/usr/bin/env python3
"""issue #571 方向 1：wxlike-ffi 零 axum / 服务端依赖静态离线守卫。

验收标志（issue #571 方向 1）：``cargo tree -p wxlike-ffi`` 中零 axum 依赖。
本脚本是该标志的**静态离线等价校验**：纯 Python 标准库（Python 3.12 ``tomllib``）
解析仓库根 ``Cargo.toml`` 的 workspace members 与每个成员的 ``Cargo.toml``，
从入口包 ``wxlike-ffi``（``crates/ffi``）出发，只沿**普通生产依赖**计算传递闭包：

* ``[dependencies]`` 与 ``[target.'...'.dependencies]`` 中的依赖；
* 不含 ``[dev-dependencies]`` / ``[build-dependencies]``，也不含 target 下的
  dev/build 依赖表；
* workspace path 依赖继续展开（沿 ``path`` 读到成员包名并递归），外部 crate
  只记录名字（不下载、不编译）。

硬规则：传递闭包内不得出现 ``axum``、``axum-core``、``tower``、``tower-http``、
``hyper``（HTTP 服务端/框架），也不得出现 workspace 服务端 crate ``wxlike-net``。
命中即退出 1 并打印完整依赖路径（例如 ``wxlike-ffi -> wxlike-client -> axum``）。

退出码：

* ``0`` 闭包干净；
* ``1`` 发现禁入依赖（打印完整依赖链）；
* ``2`` 仓库 / 入口解析失败（fail-closed：根 Cargo.toml 缺失、workspace 无成员、
  入口包缺失或 TOML 损坏、依赖图为空等；空扫描绝不能算通过）。

用法：
    python3 scripts/check-ffi-no-axum.py                 # 校验默认仓库根（脚本上两级）
    python3 scripts/check-ffi-no-axum.py --root REPO     # 指定仓库根（单测 / 临时根）
    python3 scripts/check-ffi-no-axum.py --json          # 额外输出闭包 JSON（违规时仍 exit 1）

注意：本脚本不调用 cargo/rustc、零编译，**不替代 CI 编译与 ``cargo tree`` 权威结果**；
它只在离线静态层面拦截“FFI 生产依赖闭包引入 HTTP 服务端框架 / 服务端 crate”的回退。
"""

from __future__ import annotations

import argparse
import json
import sys
import tomllib
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ENTRY_PACKAGE = "wxlike-ffi"
# HTTP 服务端/框架与 workspace 服务端 crate：FFI 闭包内一律禁止。
FORBIDDEN_CRATES = (
    "axum",
    "axum-core",
    "tower",
    "tower-http",
    "hyper",
    "wxlike-net",
)
FORBIDDEN_SET = frozenset(FORBIDDEN_CRATES)


class GuardError(Exception):
    """fail-closed 的仓库 / 入口解析错误（退出码 2）。"""


@dataclass
class DepEdge:
    """一条普通生产依赖边。

    name: 依赖在 Cargo.toml 中解析出的规范 crate 名（path 依赖取目标包名，
          外部依赖取 ``package`` 覆盖名或依赖键）；
    local_dir: path 依赖指向的本地 crate 目录（外部依赖为 None）；
    declared_key: Cargo.toml 里的依赖键（重命名场景下与 name 不同）。
    """

    name: str
    local_dir: Path | None
    declared_key: str


@dataclass
class CrateNode:
    name: str
    dir: Path
    deps: list[DepEdge] = field(default_factory=list)


@dataclass
class Violation:
    forbidden: str
    chain: list[str]

    @property
    def chain_text(self) -> str:
        return " -> ".join(self.chain)


@dataclass
class ClosureResult:
    entry: str
    root: Path
    workspace_crates: list[str]
    external_crates: list[str]
    violations: list[Violation]

    def to_dict(self) -> dict:
        return {
            "entry": self.entry,
            "root": str(self.root),
            "forbidden": list(FORBIDDEN_CRATES),
            "workspace_crates": self.workspace_crates,
            "external_crates": self.external_crates,
            "violations": [
                {"forbidden": v.forbidden, "chain": v.chain} for v in self.violations
            ],
        }


def _load_toml(path: Path) -> dict:
    try:
        with path.open("rb") as fh:
            data = tomllib.load(fh)
    except FileNotFoundError as exc:
        raise GuardError(f"缺少 Cargo.toml：{path}") from exc
    except tomllib.TOMLDecodeError as exc:
        raise GuardError(f"Cargo.toml 解析失败 {path}：{exc}") from exc
    if not isinstance(data, dict):
        raise GuardError(f"Cargo.toml 顶层不是表：{path}")
    return data


def _cargo_toml_path(crate_dir: Path) -> Path:
    """path 依赖可能指向目录（常规）或直接指向 Cargo.toml 文件。"""
    if crate_dir.is_file() and crate_dir.name == "Cargo.toml":
        return crate_dir
    return crate_dir / "Cargo.toml"


def _resolve_path_dep(spec: dict, crate_dir: Path, declared_key: str) -> DepEdge:
    raw_path = spec.get("path")
    if not isinstance(raw_path, str) or not raw_path:
        raise GuardError(f"{crate_dir / 'Cargo.toml'}: 依赖 {declared_key} 的 path 为空")
    target_dir = (crate_dir / raw_path).resolve()
    manifest = _cargo_toml_path(target_dir)
    data = _load_toml(manifest)
    package = data.get("package")
    if not isinstance(package, dict) or not isinstance(package.get("name"), str):
        raise GuardError(f"{manifest}: 缺少 [package] name，无法沿 path 依赖展开")
    return DepEdge(
        name=package["name"],
        local_dir=manifest.parent.resolve(),
        declared_key=declared_key,
    )


def _resolve_workspace_dep(
    spec: dict,
    declared_key: str,
    root: Path,
    workspace_deps: dict,
) -> DepEdge:
    """``{ workspace = true }``：回到根 [workspace.dependencies] 解析。"""
    ws_spec = workspace_deps.get(declared_key)
    if ws_spec is None:
        raise GuardError(
            f"{declared_key}: workspace = true 但根 [workspace.dependencies] 未定义该依赖"
        )
    if isinstance(ws_spec, str):
        return DepEdge(name=spec.get("package", declared_key), local_dir=None, declared_key=declared_key)
    if not isinstance(ws_spec, dict):
        raise GuardError(f"根 workspace.dependencies.{declared_key} 格式无法识别")
    if "path" in ws_spec:
        raw_path = ws_spec["path"]
        if not isinstance(raw_path, str):
            raise GuardError(f"workspace.dependencies.{declared_key}.path 不是字符串")
        target_dir = (root / raw_path).resolve()
        manifest = _cargo_toml_path(target_dir)
        data = _load_toml(manifest)
        package = data.get("package")
        if not isinstance(package, dict) or not isinstance(package.get("name"), str):
            raise GuardError(f"{manifest}: 缺少 [package] name")
        return DepEdge(name=package["name"], local_dir=manifest.parent.resolve(), declared_key=declared_key)
    return DepEdge(
        name=ws_spec.get("package", declared_key),
        local_dir=None,
        declared_key=declared_key,
    )


def _resolve_dep(
    declared_key: str,
    spec: object,
    crate_dir: Path,
    root: Path,
    workspace_deps: dict,
) -> DepEdge:
    if isinstance(spec, str):
        # 纯版本号依赖：外部 crate。
        return DepEdge(name=declared_key, local_dir=None, declared_key=declared_key)
    if not isinstance(spec, dict):
        raise GuardError(f"{crate_dir / 'Cargo.toml'}: 依赖 {declared_key} 规格无法识别")
    if "path" in spec:
        return _resolve_path_dep(spec, crate_dir, declared_key)
    if spec.get("workspace") is True:
        return _resolve_workspace_dep(spec, declared_key, root, workspace_deps)
    # 外部依赖（可能带 package 重命名）。
    return DepEdge(
        name=spec.get("package", declared_key),
        local_dir=None,
        declared_key=declared_key,
    )


def _collect_normal_dep_specs(data: dict) -> list[tuple[str, object]]:
    """只取普通生产依赖：[dependencies] 与 target.'...'.dependencies。

    显式跳过 dev-dependencies / build-dependencies（含 target 下的同名表）。
    """
    specs: list[tuple[str, object]] = []
    deps = data.get("dependencies")
    if isinstance(deps, dict):
        specs.extend(deps.items())
    targets = data.get("target")
    if isinstance(targets, dict):
        for _target_key, target_body in targets.items():
            if not isinstance(target_body, dict):
                continue
            target_deps = target_body.get("dependencies")
            if isinstance(target_deps, dict):
                specs.extend(target_deps.items())
    return specs


def _expand_members(root: Path, root_data: dict) -> list[Path]:
    workspace = root_data.get("workspace")
    if not isinstance(workspace, dict):
        raise GuardError("根 Cargo.toml 缺少 [workspace] 表")
    members = workspace.get("members")
    if not isinstance(members, list) or not members:
        raise GuardError("根 Cargo.toml 的 workspace.members 为空，依赖图无法建立（fail-closed）")
    member_dirs: list[Path] = []
    for member in members:
        if not isinstance(member, str) or not member.strip():
            raise GuardError(f"workspace.members 含非法条目：{member!r}")
        if any(ch in member for ch in "*?["):
            matches = sorted(p for p in root.glob(member) if (p / "Cargo.toml").is_file())
            if not matches:
                raise GuardError(f"workspace.members 通配符 {member!r} 未匹配到任何成员")
            member_dirs.extend(p.resolve() for p in matches)
        else:
            member_dir = (root / member).resolve()
            if not (member_dir / "Cargo.toml").is_file():
                raise GuardError(f"workspace member 目录缺少 Cargo.toml：{member_dir}")
            member_dirs.append(member_dir)
    return member_dirs


def build_workspace_index(root: Path) -> dict[str, CrateNode]:
    """解析全部 workspace 成员，返回 包名 -> CrateNode（含普通生产依赖边）。"""
    root_manifest = root / "Cargo.toml"
    root_data = _load_toml(root_manifest)
    workspace_deps = root_data.get("workspace", {}).get("dependencies", {})
    if not isinstance(workspace_deps, dict):
        workspace_deps = {}

    nodes: dict[str, CrateNode] = {}
    for member_dir in _expand_members(root, root_data):
        data = _load_toml(member_dir / "Cargo.toml")
        package = data.get("package")
        if not isinstance(package, dict) or not isinstance(package.get("name"), str):
            raise GuardError(f"{member_dir / 'Cargo.toml'}: 缺少 [package] name")
        name = package["name"]
        if name in nodes:
            raise GuardError(f"workspace 成员包名重复：{name}（{nodes[name].dir} 与 {member_dir}）")
        deps: list[DepEdge] = []
        for declared_key, spec in _collect_normal_dep_specs(data):
            deps.append(_resolve_dep(declared_key, spec, member_dir, root, workspace_deps))
        nodes[name] = CrateNode(name=name, dir=member_dir, deps=deps)
    return nodes


def analyze(root: Path) -> ClosureResult:
    root = root.resolve()
    if not (root / "Cargo.toml").is_file():
        raise GuardError(f"仓库根缺少 Cargo.toml：{root}")

    nodes = build_workspace_index(root)
    if ENTRY_PACKAGE not in nodes:
        raise GuardError(
            f"入口包 {ENTRY_PACKAGE} 不在 workspace members 中（fail-closed）；"
            f"已解析成员：{', '.join(sorted(nodes)) or '<空>'}"
        )

    # BFS 沿 workspace path 依赖展开；外部 crate 只记录名字。
    visited: set[str] = set()
    external: set[str] = set()
    violations: list[Violation] = []
    queue: list[tuple[str, list[str]]] = [(ENTRY_PACKAGE, [ENTRY_PACKAGE])]
    graph_nonempty = False

    while queue:
        current, chain = queue.pop(0)
        if current in visited:
            continue
        visited.add(current)
        node = nodes.get(current)
        if node is None:
            # 理论上 path 依赖已在解析期读包名；若指向 workspace 外的本地包，
            # 这里 fail-closed，避免漏展开。
            raise GuardError(f"闭包中的 workspace 包 {current} 未在成员索引中")
        if node.deps:
            graph_nonempty = True
        for edge in node.deps:
            if edge.name in FORBIDDEN_SET:
                violations.append(Violation(forbidden=edge.name, chain=chain + [edge.name]))
            if edge.local_dir is not None:
                target_name = edge.name
                if target_name in nodes:
                    if target_name not in visited:
                        queue.append((target_name, chain + [target_name]))
                else:
                    # workspace 外的 path 依赖：解析其清单并继续展开（不要求在 members 中）。
                    manifest = _cargo_toml_path(edge.local_dir)
                    data = _load_toml(manifest)
                    package = data.get("package")
                    if not isinstance(package, dict) or not isinstance(package.get("name"), str):
                        raise GuardError(f"{manifest}: 缺少 [package] name，无法展开 path 依赖")
                    target_name = package["name"]
                    if target_name not in nodes:
                        extra_deps = []
                        for declared_key, spec in _collect_normal_dep_specs(data):
                            extra_deps.append(
                                _resolve_dep(declared_key, spec, manifest.parent, root,
                                             root_data_workspace_deps(root))
                            )
                        nodes[target_name] = CrateNode(name=target_name, dir=manifest.parent, deps=extra_deps)
                    if target_name not in visited:
                        queue.append((target_name, chain + [target_name]))
            else:
                external.add(edge.name)

    if not graph_nonempty:
        raise GuardError(
            f"入口包 {ENTRY_PACKAGE} 没有任何普通生产依赖，依赖图为空；"
            "空扫描不能判定通过（fail-closed）"
        )

    return ClosureResult(
        entry=ENTRY_PACKAGE,
        root=root,
        workspace_crates=sorted(visited),
        external_crates=sorted(external),
        violations=violations,
    )


def root_data_workspace_deps(root: Path) -> dict:
    """供 workspace 外 path 依赖递归解析 workspace = true 时使用。"""
    data = _load_toml(root / "Cargo.toml")
    ws = data.get("workspace")
    if isinstance(ws, dict) and isinstance(ws.get("dependencies"), dict):
        return ws["dependencies"]
    return {}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    )
    parser.add_argument("--root", type=Path, default=ROOT, help="仓库根（默认脚本上两级）")
    parser.add_argument("--json", action="store_true", help="输出闭包 JSON")
    args = parser.parse_args(argv)

    try:
        result = analyze(args.root)
    except GuardError as exc:
        print(f"ERROR {exc}", file=sys.stderr)
        return 2

    if args.json:
        # 机器可读输出只含 JSON；违规链同时落在 violations 字段与 stderr。
        print(json.dumps(result.to_dict(), ensure_ascii=False, indent=2))
        if result.violations:
            for violation in result.violations:
                print(f"ERROR 发现禁入依赖：{violation.chain_text}", file=sys.stderr)
            print(
                f"check-ffi-no-axum: {len(result.violations)} 条禁入依赖路径"
                f"（禁止：{', '.join(FORBIDDEN_CRATES)}）",
                file=sys.stderr,
            )
        return 1 if result.violations else 0

    if result.violations:
        for violation in result.violations:
            print(f"ERROR 发现禁入依赖：{violation.chain_text}", file=sys.stderr)
        print(
            f"check-ffi-no-axum: {len(result.violations)} 条禁入依赖路径"
            f"（禁止：{', '.join(FORBIDDEN_CRATES)}）",
            file=sys.stderr,
        )
        return 1

    print(
        f"check-ffi-no-axum: {result.entry} 普通生产依赖闭包干净"
        f"（{len(result.workspace_crates)} 个 workspace crate，"
        f"{len(result.external_crates)} 个外部 crate），"
        f"未发现 {', '.join(FORBIDDEN_CRATES)}。"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
