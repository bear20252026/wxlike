#!/usr/bin/env python3
"""scripts/dep_graph_guard.py 的纯 Python 单测（#639 / #681）。

零 cargo / 零网络：
- ui/src-tauri/Cargo.toml 改用 tomllib 解析（target-specific 表、多行/表依赖、dev/build 排除、
  解析失败 fail-closed）；
- FFI 零 axum 断言直接消费 cargo metadata resolve 图（dep_kinds 仅 null/normal 边，
  排除 dev/build）：直接/ workspace 传递/外部 crate 传递命中、dev/build-only 不误报、
  干净闭包通过、缺 resolve/缺入口/空图 fail-closed；--metadata 主流程同样执行，不得旁路；
- 新增 wxlike-client-core / wxlike-types / wxlike-transport-client 反向禁边，
  且不得误伤三者当前合法生产依赖；
- 主流程 --metadata 合成夹具：干净图 exit 0，违规边 exit 1 且报 layering。

运行：
    python3 -m unittest scripts.tests.test_dep_graph_guard -v
"""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GUARD_PATH = ROOT / "scripts" / "dep_graph_guard.py"


def load_guard():
    spec = importlib.util.spec_from_file_location("dep_graph_guard", GUARD_PATH)
    module = importlib.util.module_from_spec(spec)
    sys.modules["dep_graph_guard"] = module
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


dg = load_guard()


def write_file(root: Path, rel: str, content: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


def pkg(
    name: str,
    deps: list[str | tuple[str, str | None]] | None = None,
    *,
    dev: list[str] | None = None,
    build: list[str] | None = None,
) -> dict:
    """合成一个 workspace 成员包。

    deps 元素可为依赖名（普通生产边）或 ``(name, kind)`` 元组；dev/build 关键字
    追加 kind="dev"/"build" 的包级依赖（build_graph 与 resolve 夹具都据此生成）。
    """
    raw: list[dict] = []
    for dep in deps or []:
        if isinstance(dep, tuple):
            dep_name, kind = dep
        else:
            dep_name, kind = dep, None
        raw.append({"name": dep_name, "kind": kind})
    for dep_name in dev or []:
        raw.append({"name": dep_name, "kind": "dev"})
    for dep_name in build or []:
        raw.append({"name": dep_name, "kind": "build"})
    return {
        "id": f"path+file:///repo#{name}",
        "name": name,
        "dependencies": raw,
    }


def metadata(packages: list[dict]) -> dict:
    """把合成包列表包装成完整 cargo metadata 形态（含 resolve.nodes/deps/dep_kinds）。

    未显式声明的依赖名自动补一个 registry 外部包节点（workspace_members 不含它），
    因此合成夹具可以表达「经外部 crate 传递」。resolve 边的 dep_kinds 由包级
    dependencies[].kind 映射：None/normal → kind=null，dev/build 原样保留。
    """
    by_name: dict[str, dict] = {p["name"]: p for p in packages}
    extra: list[dict] = []
    for p in packages:
        for dep in p.get("dependencies", []):
            dep_name = dep["name"]
            if dep_name not in by_name and not any(e["name"] == dep_name for e in extra):
                ext = {
                    "id": f"registry+https://github.com/rust-lang/crates.io-index#{dep_name}@1.0.0",
                    "name": dep_name,
                    "dependencies": [],
                }
                extra.append(ext)
                by_name[dep_name] = ext
    all_packages = packages + extra

    nodes: list[dict] = []
    for p in all_packages:
        resolve_deps: list[dict] = []
        for dep in p.get("dependencies", []):
            target = by_name[dep["name"]]
            kind = dep.get("kind")
            dep_kinds = [{"kind": kind, "target": None}] if kind in (None, "normal", "dev", "build") else [
                {"kind": None, "target": None}
            ]
            resolve_deps.append({
                "name": dep["name"],
                "pkg": target["id"],
                "dep_kinds": dep_kinds,
            })
        nodes.append({"id": p["id"], "deps": resolve_deps})

    return {
        "workspace_members": [p["id"] for p in packages],
        "packages": all_packages,
        "resolve": {"root": None, "nodes": nodes},
    }


def ffi_node(meta: dict) -> dict:
    """从合成 metadata 中取出 wxlike-ffi 的 resolve 节点。"""
    pkg_by_id = {p["id"]: p for p in meta["packages"]}
    matches = [
        n for n in meta["resolve"]["nodes"]
        if pkg_by_id[n["id"]]["name"] == "wxlike-ffi"
    ]
    assert len(matches) == 1, f"期望唯一 wxlike-ffi 节点，实际 {len(matches)}"
    return matches[0]


class TomlExternalEntryTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        self.manifest = self.root / "ui" / "src-tauri" / "Cargo.toml"
        self._orig = dg.EXTERNAL_ENTRIES
        dg.EXTERNAL_ENTRIES = (self.manifest,)

    def tearDown(self):
        dg.EXTERNAL_ENTRIES = self._orig
        self._td.cleanup()

    def test_parses_normal_and_target_tables_and_excludes_dev_build(self):
        write_file(self.root, "ui/src-tauri/Cargo.toml", """\
[package]
name = "wxlike-ui"

[dependencies]
wxlike-client = { path = "../../crates/client" }
wxlike-types = { path = "../../crates/types" }
serde = "1"

[target.'cfg(windows)'.dependencies]
wxlike-client-core = { path = "../../crates/client-core" }

[target.'cfg(unix)'.dev-dependencies]
wxlike-server = { path = "../../server" }

[dev-dependencies]
wxlike-net = { path = "../../crates/net" }

[build-dependencies]
wxlike-mq = { path = "../../crates/mq" }
""")
        names = {"wxlike-client", "wxlike-types", "wxlike-client-core",
                 "wxlike-server", "wxlike-net", "wxlike-mq"}
        deps = dg.external_entry_deps(names)
        self.assertEqual(deps, {"wxlike-client", "wxlike-types", "wxlike-client-core"})

    def test_multiline_table_dependency(self):
        # 合法的多行依赖：用 [dependencies.<name>] 表段（值为表，path 跨行书写）。
        write_file(self.root, "ui/src-tauri/Cargo.toml", """\
[dependencies.wxlike-transport-client]
path = "../../crates/transport-client"
features = ["frame-io"]
""")
        deps = dg.external_entry_deps({"wxlike-transport-client"})
        self.assertEqual(deps, {"wxlike-transport-client"})

    def test_package_rename_alias_resolves_to_real_member(self):
        # foo = { package = "wxlike-client" }：源码/真实包名是 package= 值，
        # 别名 key 不得导致桌面宿主入口接线漏检。
        write_file(self.root, "ui/src-tauri/Cargo.toml", """\
[package]
name = "wxlike-ui"

[dependencies]
client_alias = { package = "wxlike-client", path = "../../crates/client" }
""")
        deps = dg.external_entry_deps({"wxlike-client"})
        self.assertEqual(deps, {"wxlike-client"})

    def test_missing_manifest_raises(self):
        with self.assertRaises(FileNotFoundError):
            dg.external_entry_deps({"wxlike-client"})

    def test_malformed_toml_raises_fail_closed(self):
        write_file(self.root, "ui/src-tauri/Cargo.toml", "[dependencies\nthis is not = valid toml")
        with self.assertRaises(ValueError):
            dg.external_entry_deps({"wxlike-client"})


class FfiProductionClosureTests(unittest.TestCase):
    """#681：FFI 生产闭包断言直接消费 cargo metadata resolve 图。"""

    def _closure(self, packages: list[dict]) -> list[str]:
        return dg.check_ffi_production_closure(metadata(packages))

    def test_direct_forbidden_crate_reports_chain(self):
        findings = self._closure([pkg("wxlike-ffi", ["axum"])])
        self.assertEqual(len(findings), 1)
        self.assertIn("ffi-no-axum", findings[0])
        self.assertIn("wxlike-ffi -> axum", findings[0])

    def test_all_six_forbidden_crates_are_blocked(self):
        for forbidden in ("axum", "axum-core", "tower", "tower-http", "hyper", "wxlike-net"):
            with self.subTest(forbidden=forbidden):
                findings = self._closure([pkg("wxlike-ffi", [forbidden])])
                self.assertTrue(
                    any(forbidden in f for f in findings),
                    f"{forbidden} 必须被拦截：{findings}",
                )

    def test_transitive_via_workspace_crate_reports_full_chain(self):
        findings = self._closure([
            pkg("wxlike-ffi", ["wxlike-client"]),
            pkg("wxlike-client", ["axum"]),
        ])
        self.assertEqual(len(findings), 1)
        self.assertIn("wxlike-ffi -> wxlike-client -> axum", findings[0])

    def test_transitive_via_external_crate_reports_chain(self):
        # 经外部 crate 传递：ffi -> ext-a(registry) -> axum（合成 resolve 可表达）。
        findings = self._closure([
            pkg("wxlike-ffi", ["ext-a"]),
            pkg("ext-a", ["axum"]),
        ])
        self.assertTrue(
            any("wxlike-ffi -> ext-a -> axum" in f for f in findings),
            findings,
        )

    def test_dev_only_dependency_not_flagged(self):
        # 仅 dev-dependencies 引入 axum/tower：生产闭包不含，不得误报。
        findings = self._closure([
            pkg("wxlike-ffi", ["serde"], dev=["axum", "tower", "hyper"]),
        ])
        self.assertEqual(findings, [])

    def test_build_only_dependency_not_flagged(self):
        # 仅 build-dependencies 引入 axum：不得误报。
        findings = self._closure([
            pkg("wxlike-ffi", ["serde"], build=["axum", "tower-http"]),
        ])
        self.assertEqual(findings, [])

    def test_mixed_normal_and_dev_edge_is_flagged(self):
        # 同一禁包同时有 normal 与 dev dep_kinds：normal 边存在，必须拦截。
        meta = metadata([pkg("wxlike-ffi", ["serde"])])
        axum_id = "registry+https://github.com/rust-lang/crates.io-index#axum@1.0.0"
        meta["packages"].append({"id": axum_id, "name": "axum", "dependencies": []})
        meta["resolve"]["nodes"].append({"id": axum_id, "deps": []})
        ffi_node(meta)["deps"].append({
            "name": "axum",
            "pkg": axum_id,
            "dep_kinds": [{"kind": None, "target": None}, {"kind": "dev", "target": None}],
        })
        findings = dg.check_ffi_production_closure(meta)
        self.assertTrue(any("axum" in f for f in findings), findings)

    def test_target_specific_normal_edge_flagged_target_dev_not(self):
        # target-specific 普通依赖（kind=null + target=cfg(...)）必须拦截；
        # target-specific dev 依赖（kind=dev）不得拦截。
        axum_id = "registry+https://github.com/rust-lang/crates.io-index#axum@1.0.0"

        def with_axum_edge(kind: str | None, target: str | None) -> dict:
            meta = metadata([pkg("wxlike-ffi", ["serde"])])
            meta["packages"].append({"id": axum_id, "name": "axum", "dependencies": []})
            meta["resolve"]["nodes"].append({"id": axum_id, "deps": []})
            ffi_node(meta)["deps"].append({
                "name": "axum", "pkg": axum_id,
                "dep_kinds": [{"kind": kind, "target": target}],
            })
            return meta

        meta_normal = with_axum_edge(None, "cfg(unix)")
        self.assertTrue(
            any("axum" in f for f in dg.check_ffi_production_closure(meta_normal))
        )

        meta_dev = with_axum_edge("dev", "cfg(unix)")
        self.assertEqual(dg.check_ffi_production_closure(meta_dev), [])

    def test_clean_closure_passes(self):
        findings = self._closure([
            pkg("wxlike-ffi", ["wxlike-client-core", "serde"]),
            pkg("wxlike-client-core", ["wxlike-types"]),
            pkg("wxlike-types", []),
        ])
        self.assertEqual(findings, [])

    def test_missing_resolve_fails_closed(self):
        with self.assertRaises(dg.FfiClosureError):
            dg.check_ffi_production_closure({
                "workspace_members": [],
                "packages": [],
            })

    def test_empty_resolve_nodes_fails_closed(self):
        with self.assertRaises(dg.FfiClosureError):
            dg.check_ffi_production_closure({
                "workspace_members": [],
                "packages": [],
                "resolve": {"root": None, "nodes": []},
            })

    def test_missing_entry_fails_closed(self):
        # 解析图里没有 wxlike-ffi：fail-closed，不能静默通过。
        with self.assertRaises(dg.FfiClosureError):
            self._closure([pkg("wxlike-server", ["wxlike-platform"])])

    def test_empty_entry_graph_fails_closed(self):
        # 入口存在但没有任何普通生产依赖边：空扫描不能判通过。
        with self.assertRaises(dg.FfiClosureError):
            self._closure([pkg("wxlike-ffi", [])])

    def test_malformed_edge_missing_dep_kinds_fails_closed(self):
        meta = metadata([pkg("wxlike-ffi", ["serde"])])
        del ffi_node(meta)["deps"][0]["dep_kinds"]
        with self.assertRaises(dg.FfiClosureError):
            dg.check_ffi_production_closure(meta)

    def test_resolve_node_missing_package_fails_closed(self):
        meta = metadata([pkg("wxlike-ffi", ["serde"])])
        meta["packages"] = [p for p in meta["packages"] if p["name"] != "serde"]
        with self.assertRaises(dg.FfiClosureError):
            dg.check_ffi_production_closure(meta)

    def test_dep_target_without_resolve_node_fails_closed(self):
        meta = metadata([pkg("wxlike-ffi", ["serde"])])
        # 保留 ffi 节点但删掉 serde 的 resolve 节点：边指向缺失节点必须 fail-closed。
        meta["resolve"]["nodes"] = [
            n for n in meta["resolve"]["nodes"] if n["id"].endswith("#wxlike-ffi")
        ]
        with self.assertRaises(dg.FfiClosureError):
            dg.check_ffi_production_closure(meta)


class ClientLayerWhitelistTests(unittest.TestCase):
    """#656：client-core/types/transport-client 由巨型黑名单收敛为精确白名单。"""

    def test_three_crates_registered_as_whitelist_and_not_blacklist(self):
        for src in ("wxlike-client-core", "wxlike-types", "wxlike-transport-client"):
            self.assertIn(src, dg.ALLOWED_EDGES, f"缺少 {src} 白名单")
            self.assertNotIn(src, dg.FORBIDDEN_EDGES, f"{src} 不应再走旧黑名单")

    def test_allowed_sets_match_verified_production_deps(self):
        # 2026-12-20 纯 tomllib 核实的生产 [dependencies] 集合（dev-dep 不计）。
        self.assertEqual(dg.ALLOWED_EDGES["wxlike-types"], frozenset())
        self.assertEqual(
            dg.ALLOWED_EDGES["wxlike-client-core"],
            frozenset({"wxlike-types", "wxlike-cmd", "wxlike-limits"}),
        )
        self.assertEqual(
            dg.ALLOWED_EDGES["wxlike-transport-client"],
            frozenset({"wxlike-core", "wxlike-wire", "wxlike-client-core", "wxlike-types"}),
        )

    def test_legal_current_deps_are_allowed(self):
        for dst in ("wxlike-types", "wxlike-cmd", "wxlike-limits"):
            self.assertIn(dst, dg.ALLOWED_EDGES["wxlike-client-core"])
        for dst in ("wxlike-core", "wxlike-wire", "wxlike-client-core", "wxlike-types"):
            self.assertIn(dst, dg.ALLOWED_EDGES["wxlike-transport-client"])

    def test_whitelist_excludes_server_ffi_ui_and_other_clients(self):
        # 白名单外的服务端/FFI/UI/其它客户端外壳一律不允许（主流程负向用例另证）。
        for src in ("wxlike-client-core", "wxlike-transport-client"):
            for dst in ("wxlike-ffi", "wxlike-server", "wxlike-ui", "wxlike-platform"):
                self.assertNotIn(dst, dg.ALLOWED_EDGES[src])
        # types 是零内部依赖叶子：白名单为空集。
        self.assertEqual(set(dg.ALLOWED_EDGES["wxlike-types"]), set())

    def test_money_edges_remain_in_blacklist(self):
        # 资金链路三条硬边不受白名单改造影响。
        self.assertIn("wxlike-ledger", dg.FORBIDDEN_EDGES["wxlike-platform"])
        self.assertIn("wxlike-platform", dg.FORBIDDEN_EDGES["wxlike-commerce"])
        self.assertIn("wxlike-commerce", dg.FORBIDDEN_EDGES["wxlike-ledger"])
        self.assertIn("wxlike-platform", dg.FORBIDDEN_EDGES["wxlike-ledger"])


class MainMetadataFlowTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        self.meta = self.root / "meta.json"
        self.empty_wiring = self.root / "wiring.json"
        self.empty_wiring.write_text('{"seams": []}', encoding="utf-8")
        # 合成小图必须隔离真实孤儿基线（否则真实基线成员不在夹具 names 中会被判陈旧）。
        self.empty_orphans = self.root / "orphans.json"
        self.empty_orphans.write_text('{"orphans": []}', encoding="utf-8")
        # 隔离真实 ui manifest：指向不存在文件，external_entry_deps 会 fail-closed，
        # 但合成夹具的 names 不含 ui 依赖；为避免干扰主流程，用一个合法空 manifest。
        self.ui = self.root / "ui" / "src-tauri" / "Cargo.toml"
        write_file(self.root, "ui/src-tauri/Cargo.toml", '[package]\nname = "wxlike-ui"\n[dependencies]\n')
        self._orig_entries = dg.EXTERNAL_ENTRIES
        dg.EXTERNAL_ENTRIES = (self.ui,)

    def tearDown(self):
        dg.EXTERNAL_ENTRIES = self._orig_entries
        self._td.cleanup()

    def _run(self, packages: list[dict]) -> tuple[int, str]:
        self.meta.write_text(json.dumps(metadata(packages)), encoding="utf-8")
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            rc = dg.main([
                "--metadata", str(self.meta),
                "--wiring-baseline", str(self.empty_wiring),
                "--orphan-baseline", str(self.empty_orphans),
            ])
        return rc, out.getvalue()

    def test_clean_core_graph_passes(self):
        packages = [
            pkg("wxlike-server", ["wxlike-client-core", "wxlike-transport-client", "wxlike-ffi"]),
            pkg("wxlike-client-core", ["wxlike-types"]),
            pkg("wxlike-transport-client", ["wxlike-core", "wxlike-wire"]),
            pkg("wxlike-ffi", ["wxlike-client-core"]),
            pkg("wxlike-types", []),
            pkg("wxlike-core", []),
            pkg("wxlike-wire", []),
        ]
        rc, out = self._run(packages)
        self.assertEqual(rc, 0, out)

    def test_client_core_to_ffi_is_blocked(self):
        packages = [
            pkg("wxlike-server", ["wxlike-client-core", "wxlike-ffi"]),
            pkg("wxlike-client-core", ["wxlike-types", "wxlike-ffi"]),
            pkg("wxlike-ffi", ["wxlike-types"]),
            pkg("wxlike-types", []),
        ]
        rc, out = self._run(packages)
        self.assertEqual(rc, 1)
        self.assertIn("layering", out)
        self.assertIn("wxlike-client-core -> wxlike-ffi", out)

    def test_types_to_server_is_blocked(self):
        packages = [
            pkg("wxlike-server", ["wxlike-types"]),
            pkg("wxlike-types", ["wxlike-ffi"]),
            pkg("wxlike-ffi", ["wxlike-core"]),
            pkg("wxlike-core", []),
        ]
        rc, out = self._run(packages)
        self.assertEqual(rc, 1)
        self.assertIn("wxlike-types -> wxlike-ffi", out)

    def test_transport_client_to_ffi_is_blocked(self):
        packages = [
            pkg("wxlike-server", ["wxlike-transport-client"]),
            pkg("wxlike-transport-client", ["wxlike-core", "wxlike-ffi"]),
            pkg("wxlike-core", []),
            pkg("wxlike-ffi", ["wxlike-core"]),
        ]
        rc, out = self._run(packages)
        self.assertEqual(rc, 1)
        self.assertIn("wxlike-transport-client -> wxlike-ffi", out)

    def test_renamed_ffi_dependency_is_blocked_by_whitelist(self):
        # cargo metadata 形态：name=真实包名 wxlike-ffi，rename=别名 ffi_alias；
        # 白名单禁止边必须按真实包名命中（旧实现若只看别名会漏检）。
        packages = [
            pkg("wxlike-server", ["wxlike-client-core", "wxlike-ffi"]),
            {
                "id": "path+file:///repo#wxlike-client-core",
                "name": "wxlike-client-core",
                "dependencies": [{"name": "wxlike-ffi", "rename": "ffi_alias", "kind": None}],
            },
            pkg("wxlike-ffi", ["wxlike-types"]),
            pkg("wxlike-types", []),
        ]
        rc, out = self._run(packages)
        self.assertEqual(rc, 1)
        self.assertIn("layering", out)
        self.assertIn("wxlike-client-core -> wxlike-ffi", out)

    def test_stale_orphan_baseline_entry_is_blocked(self):
        # 基线含已删除成员 wxlike-gone，以及已成为组合根（不再是孤儿）的 wxlike-server：
        # 过期基线必须失败，不能只查“新增孤儿”。wxlike-ffi 是本图孤儿，显式登记基线
        # 以隔离 FFI 断言（ffi -> platform 干净）。
        stale = self.root / "stale-orphans.json"
        stale.write_text(
            json.dumps({"orphans": ["wxlike-gone", "wxlike-server", "wxlike-ffi"]}),
            encoding="utf-8",
        )
        packages = [
            pkg("wxlike-server", ["wxlike-platform"]),
            pkg("wxlike-ffi", ["wxlike-platform"]),
            pkg("wxlike-platform", []),
        ]
        self.meta.write_text(json.dumps(metadata(packages)), encoding="utf-8")
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            rc = dg.main([
                "--metadata", str(self.meta),
                "--wiring-baseline", str(self.empty_wiring),
                "--orphan-baseline", str(stale),
            ])
        self.assertEqual(rc, 1)
        self.assertIn("orphan-baseline", out.getvalue())
        self.assertIn("wxlike-gone", out.getvalue())
        self.assertIn("wxlike-server", out.getvalue())

    def test_fresh_empty_orphan_baseline_passes_clean_graph(self):
        # 空基线 + 干净图：无新增、无过期 → exit 0（隔离真实基线后合成图可绿）。
        # server 同时接线 ffi，ffi -> platform，FFI 生产闭包干净。
        packages = [
            pkg("wxlike-server", ["wxlike-platform", "wxlike-ffi"]),
            pkg("wxlike-ffi", ["wxlike-platform"]),
            pkg("wxlike-platform", []),
        ]
        rc, out = self._run(packages)
        self.assertEqual(rc, 0, out)

    def test_malformed_ui_manifest_fails_closed_exit2(self):
        write_file(self.root, "ui/src-tauri/Cargo.toml", "[dependencies\nbroken = ")
        packages = [pkg("wxlike-server", []), pkg("wxlike-types", [])]
        rc, _ = self._run(packages)
        self.assertEqual(rc, 2)

    # -- 规则 5 主流程：--metadata 夹具不得旁路 FFI 断言 -----------------------

    def test_metadata_fixture_direct_ffi_violation_exits_1(self):
        rc, out = self._run([pkg("wxlike-ffi", ["axum"])])
        self.assertEqual(rc, 1)
        self.assertIn("ffi-no-axum", out)
        self.assertIn("wxlike-ffi -> axum", out)

    def test_metadata_fixture_without_resolve_fails_closed_exit2(self):
        # 旧夹具只有 workspace_members/packages、没有 resolve：必须 fail-closed，
        # 不能把 --metadata 自测当成静默旁路。
        self.meta.write_text(json.dumps({
            "workspace_members": ["path+file:///repo#wxlike-ffi"],
            "packages": [pkg("wxlike-ffi", ["serde"])],
        }), encoding="utf-8")
        out = io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(out):
            rc = dg.main([
                "--metadata", str(self.meta),
                "--wiring-baseline", str(self.empty_wiring),
                "--orphan-baseline", str(self.empty_orphans),
            ])
        self.assertEqual(rc, 2)
        self.assertIn("resolve", out.getvalue())

    def test_metadata_fixture_missing_ffi_entry_fails_closed_exit2(self):
        rc, out = self._run([pkg("wxlike-server", ["wxlike-platform"]),
                             pkg("wxlike-platform", [])])
        self.assertEqual(rc, 2)
        self.assertIn("wxlike-ffi", out)

    def test_metadata_fixture_empty_ffi_graph_fails_closed_exit2(self):
        rc, out = self._run([pkg("wxlike-ffi", [])])
        self.assertEqual(rc, 2)
        self.assertIn("依赖图为空", out)


class AliasResolutionTests(unittest.TestCase):
    """#656：cargo metadata 依赖别名/rename 与 tomllib 直解的真实包名解析。"""

    def test_build_graph_resolves_rename_to_real_member(self):
        meta = {
            "workspace_members": ["id#core", "id#ffi"],
            "packages": [
                {
                    "id": "id#core", "name": "wxlike-client-core",
                    "dependencies": [
                        {"name": "wxlike-ffi", "rename": "ffi_alias", "kind": None}
                    ],
                },
                {"id": "id#ffi", "name": "wxlike-ffi", "dependencies": []},
            ],
        }
        _, adj, _ = dg.build_graph(meta)
        self.assertIn("wxlike-ffi", adj["wxlike-client-core"])

    def test_build_graph_falls_back_to_rename_when_name_is_alias(self):
        # 合成夹具/旧 schema 把别名放进 name、真实名放进 rename：仍按成员真实名建边。
        meta = {
            "workspace_members": ["id#core", "id#ffi"],
            "packages": [
                {
                    "id": "id#core", "name": "wxlike-client-core",
                    "dependencies": [
                        {"name": "ffi_alias", "rename": "wxlike-ffi", "kind": None}
                    ],
                },
                {"id": "id#ffi", "name": "wxlike-ffi", "dependencies": []},
            ],
        }
        _, adj, _ = dg.build_graph(meta)
        self.assertIn("wxlike-ffi", adj["wxlike-client-core"])

    def test_check_orphan_baseline_flags_deleted_and_reconnected(self):
        findings = dg.check_orphan_baseline(
            orphans={"wxlike-admin"},
            names={"wxlike-admin", "wxlike-server"},
            baseline={"wxlike-gone", "wxlike-server", "wxlike-admin"},
        )
        joined = "\n".join(findings)
        self.assertIn("wxlike-gone", joined)       # 成员已删除
        self.assertIn("wxlike-server", joined)     # 已不是孤儿（组合根）
        self.assertNotIn("wxlike-admin", joined)   # 仍是孤儿且在基线 → 干净


if __name__ == "__main__":
    unittest.main(verbosity=2)
