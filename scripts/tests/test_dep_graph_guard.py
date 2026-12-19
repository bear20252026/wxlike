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


class CoreForbiddenEdgesTests(unittest.TestCase):
    def test_three_crates_have_reverse_edges(self):
        for src in ("wxlike-client-core", "wxlike-types", "wxlike-transport-client"):
            self.assertIn(src, dg.FORBIDDEN_EDGES, f"缺少 {src} 禁边")

    def test_legal_current_deps_not_forbidden(self):
        # 静态核实的当前合法生产依赖不得被新禁边误伤。
        self.assertNotIn("wxlike-types", dg.FORBIDDEN_EDGES["wxlike-client-core"])
        self.assertNotIn("wxlike-cmd", dg.FORBIDDEN_EDGES["wxlike-client-core"])
        self.assertNotIn("wxlike-limits", dg.FORBIDDEN_EDGES["wxlike-client-core"])
        self.assertNotIn("wxlike-core", dg.FORBIDDEN_EDGES["wxlike-transport-client"])
        self.assertNotIn("wxlike-wire", dg.FORBIDDEN_EDGES["wxlike-transport-client"])
        # types 是叶子：禁边集合不得包含它自己。
        self.assertNotIn("wxlike-types", dg.FORBIDDEN_EDGES["wxlike-types"])

    def test_client_core_cannot_depend_on_ffi_server_ui(self):
        for dst in ("wxlike-ffi", "wxlike-server", "wxlike-ui", "wxlike-platform"):
            self.assertIn(dst, dg.FORBIDDEN_EDGES["wxlike-client-core"])

    def test_transport_client_cannot_depend_on_server_ffi(self):
        for dst in ("wxlike-server", "wxlike-ffi", "wxlike-net", "wxlike-client-core"):
            self.assertIn(dst, dg.FORBIDDEN_EDGES["wxlike-transport-client"])


class MainMetadataFlowTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        self.meta = self.root / "meta.json"
        self.empty_wiring = self.root / "wiring.json"
        self.empty_wiring.write_text('{"seams": []}', encoding="utf-8")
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

    def test_malformed_ui_manifest_fails_closed_exit2(self):
        write_file(self.root, "ui/src-tauri/Cargo.toml", "[dependencies\nbroken = ")
        packages = [pkg("wxlike-server", []), pkg("wxlike-types", [])]
        rc, _ = self._run(packages)
        self.assertEqual(rc, 2)


if __name__ == "__main__":
    unittest.main(verbosity=2)
