#!/usr/bin/env python3
"""scripts/dep_graph_guard.py 的纯 Python 单测（#639）。

零 cargo / 零网络：
- ui/src-tauri/Cargo.toml 改用 tomllib 解析（target-specific 表、多行/表依赖、dev/build 排除、
  解析失败 fail-closed）；
- 子守卫 check-ffi-no-axum.py 缺失/异常时 fail-closed（不再静默跳过）；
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


def pkg(name: str, deps: list[str]) -> dict:
    return {
        "id": f"path+file:///repo#{name}",
        "name": name,
        "dependencies": [{"name": d, "kind": None} for d in deps],
    }


def metadata(packages: list[dict]) -> dict:
    return {
        "workspace_members": [p["id"] for p in packages],
        "packages": packages,
    }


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


class FfiNoAxumFailClosedTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        self._orig = dg.FFI_NO_AXUM_GUARD
        self.guard = self.root / "check-ffi-no-axum.py"
        dg.FFI_NO_AXUM_GUARD = self.guard

    def tearDown(self):
        dg.FFI_NO_AXUM_GUARD = self._orig
        self._td.cleanup()

    def test_missing_subguard_is_finding_not_silent(self):
        dg.FFI_NO_AXUM_GUARD = self.root / "does-not-exist.py"
        finding = dg.check_ffi_no_axum(self.root)
        self.assertIsNotNone(finding)
        self.assertIn("fail-closed", finding)

    def test_nonzero_exit_is_finding(self):
        self.guard.write_text("import sys; sys.exit(1)\n", encoding="utf-8")
        finding = dg.check_ffi_no_axum(self.root)
        self.assertIsNotNone(finding)
        self.assertIn("ffi-no-axum", finding)

    def test_zero_exit_is_clean(self):
        self.guard.write_text("import sys; sys.exit(0)\n", encoding="utf-8")
        self.assertIsNone(dg.check_ffi_no_axum(self.root))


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
            frozenset({"wxlike-core", "wxlike-wire"}),
        )

    def test_legal_current_deps_are_allowed(self):
        for dst in ("wxlike-types", "wxlike-cmd", "wxlike-limits"):
            self.assertIn(dst, dg.ALLOWED_EDGES["wxlike-client-core"])
        for dst in ("wxlike-core", "wxlike-wire"):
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
            pkg("wxlike-ffi", []),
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
            pkg("wxlike-ffi", []),
        ]
        rc, out = self._run(packages)
        self.assertEqual(rc, 1)
        self.assertIn("wxlike-types -> wxlike-ffi", out)

    def test_transport_client_to_ffi_is_blocked(self):
        packages = [
            pkg("wxlike-server", ["wxlike-transport-client"]),
            pkg("wxlike-transport-client", ["wxlike-core", "wxlike-ffi"]),
            pkg("wxlike-core", []),
            pkg("wxlike-ffi", []),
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
            pkg("wxlike-ffi", []),
        ]
        rc, out = self._run(packages)
        self.assertEqual(rc, 1)
        self.assertIn("layering", out)
        self.assertIn("wxlike-client-core -> wxlike-ffi", out)

    def test_stale_orphan_baseline_entry_is_blocked(self):
        # 基线含已删除成员 wxlike-gone，以及已成为组合根（不再是孤儿）的 wxlike-server：
        # 过期基线必须失败，不能只查“新增孤儿”。
        stale = self.root / "stale-orphans.json"
        stale.write_text(
            json.dumps({"orphans": ["wxlike-gone", "wxlike-server"]}), encoding="utf-8"
        )
        packages = [
            pkg("wxlike-server", ["wxlike-platform"]),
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
        packages = [
            pkg("wxlike-server", ["wxlike-platform"]),
            pkg("wxlike-platform", []),
        ]
        rc, out = self._run(packages)
        self.assertEqual(rc, 0, out)

    def test_malformed_ui_manifest_fails_closed_exit2(self):
        write_file(self.root, "ui/src-tauri/Cargo.toml", "[dependencies\nbroken = ")
        packages = [pkg("wxlike-server", []), pkg("wxlike-types", [])]
        rc, _ = self._run(packages)
        self.assertEqual(rc, 2)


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
