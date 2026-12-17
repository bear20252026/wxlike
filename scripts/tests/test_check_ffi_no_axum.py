#!/usr/bin/env python3
"""scripts/check-ffi-no-axum.py 的纯 Python 单测（零编译、零第三方依赖）。

运行：
    python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v

硬验收覆盖（issue #571 方向 1 静态守卫）：
- 正向：ffi -> transport-client -> wire/core，无禁包 → exit 0；
- 破坏 1：ffi 直接依赖 axum → exit 1；
- 破坏 2：传递路径 ffi -> transport-client -> axum → exit 1 且输出完整依赖链；
- 破坏 3：axum 只出现在 [dev-dependencies] → 不得误报（exit 0）；
- 破坏 4：ffi 依赖 workspace 服务端 crate wxlike-net → exit 1；
- 破坏 5：缺少 wxlike-ffi 入口包 → fail-closed exit 2；
- 额外：target-specific 普通依赖中的 axum 必须拦截；target dev 依赖不得拦截；
  空 workspace.members / 空依赖图同样 fail-closed。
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
GUARD_PATH = ROOT / "scripts" / "check-ffi-no-axum.py"


def load_guard():
    spec = importlib.util.spec_from_file_location("check_ffi_no_axum", GUARD_PATH)
    module = importlib.util.module_from_spec(spec)
    sys.modules["check_ffi_no_axum"] = module
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


guard = load_guard()


def write_file(root: Path, rel: str, content: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


def write_workspace(root: Path, members: list[str]) -> None:
    write_file(
        root,
        "Cargo.toml",
        "[workspace]\nresolver = \"2\"\nmembers = " + json.dumps(members) + "\n",
    )


def _toml_inline_table(spec: dict[str, object]) -> str:
    """把依赖规格 dict 序列化为合法 TOML inline table（注意分隔符是 = 不是 :）。"""
    parts: list[str] = []
    for key, value in spec.items():
        if isinstance(value, bool):
            parts.append(f"{key} = {'true' if value else 'false'}")
        elif isinstance(value, (int, float)):
            parts.append(f"{key} = {value}")
        else:
            parts.append(f'{key} = "{value}"')
    return "{ " + ", ".join(parts) + " }"


def _emit_dep_table(lines: list[str], title: str, deps: dict[str, object]) -> None:
    if not deps:
        return
    lines.append(f"[{title}]")
    for dep, spec in deps.items():
        if isinstance(spec, dict):
            lines.append(f"{dep} = {_toml_inline_table(spec)}")
        else:
            lines.append(f'{dep} = "{spec}"')
    lines.append("")


def write_crate(
    root: Path,
    rel: str,
    name: str,
    deps: dict[str, object] | None = None,
    dev_deps: dict[str, object] | None = None,
    target_deps: dict[str, dict[str, object]] | None = None,
    target_dev_deps: dict[str, dict[str, object]] | None = None,
) -> None:
    lines = [
        "[package]",
        f'name = "{name}"',
        'version = "0.1.0"',
        'edition = "2021"',
        "",
    ]
    _emit_dep_table(lines, "dependencies", deps or {})
    _emit_dep_table(lines, "dev-dependencies", dev_deps or {})
    for target, table in (target_deps or {}).items():
        _emit_dep_table(lines, f"target.'{target}'.dependencies", table)
    for target, table in (target_dev_deps or {}).items():
        _emit_dep_table(lines, f"target.'{target}'.dev-dependencies", table)
    write_file(root, f"{rel}/Cargo.toml", "\n".join(lines))


def path_dep(rel: str) -> dict[str, str]:
    return {"path": rel}


class SyntheticWorkspaceTest(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def _run(self, *extra: str) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            rc = guard.main(["--root", str(self.root), *extra])
        return rc, out.getvalue(), err.getvalue()

    # -- 正向 -------------------------------------------------------------

    def test_clean_closure_exit_0(self):
        write_workspace(
            self.root,
            ["crates/ffi", "crates/transport-client", "crates/wire", "crates/core"],
        )
        write_crate(
            self.root, "crates/ffi", "wxlike-ffi",
            deps={
                "wxlike-transport-client": path_dep("../transport-client"),
                "wxlike-wire": path_dep("../wire"),
                "wxlike-core": path_dep("../core"),
                "serde": "1",
            },
        )
        write_crate(
            self.root, "crates/transport-client", "wxlike-transport-client",
            deps={
                "wxlike-wire": path_dep("../wire"),
                "wxlike-core": path_dep("../core"),
            },
        )
        write_crate(self.root, "crates/wire", "wxlike-wire",
                    deps={"wxlike-core": path_dep("../core")})
        write_crate(self.root, "crates/core", "wxlike-core")

        rc, out, err = self._run()
        self.assertEqual(rc, 0, f"stdout={out}\nstderr={err}")
        self.assertIn("干净", out)

        rc, out, err = self._run("--json")
        self.assertEqual(rc, 0, f"json stderr={err}")
        payload = json.loads(out)
        self.assertEqual(payload["entry"], "wxlike-ffi")
        self.assertEqual(payload["violations"], [])
        self.assertIn("wxlike-transport-client", payload["workspace_crates"])
        self.assertIn("wxlike-wire", payload["workspace_crates"])
        self.assertIn("wxlike-core", payload["workspace_crates"])
        self.assertIn("serde", payload["external_crates"])

    # -- 破坏 1：直接 axum -------------------------------------------------

    def test_direct_axum_exit_1(self):
        write_workspace(self.root, ["crates/ffi"])
        write_crate(
            self.root, "crates/ffi", "wxlike-ffi",
            deps={"axum": "0.8", "serde": "1"},
        )
        rc, out, err = self._run()
        self.assertEqual(rc, 1)
        combined = out + err
        self.assertIn("axum", combined)
        self.assertIn("wxlike-ffi -> axum", combined)

    # -- 破坏 2：传递 axum，必须打印完整依赖链 ------------------------------

    def test_transitive_axum_chain_exit_1(self):
        write_workspace(self.root, ["crates/ffi", "crates/transport-client"])
        write_crate(
            self.root, "crates/ffi", "wxlike-ffi",
            deps={"wxlike-transport-client": path_dep("../transport-client")},
        )
        write_crate(
            self.root, "crates/transport-client", "wxlike-transport-client",
            deps={"axum": "0.8"},
        )
        rc, out, err = self._run()
        self.assertEqual(rc, 1)
        combined = out + err
        self.assertIn("wxlike-ffi -> wxlike-transport-client -> axum", combined)

    # -- 破坏 3：dev-dependencies 里的 axum 不得误报 -------------------------

    def test_dev_dependency_axum_not_flagged(self):
        write_workspace(self.root, ["crates/ffi"])
        write_crate(
            self.root, "crates/ffi", "wxlike-ffi",
            deps={"serde": "1"},
            dev_deps={"axum": "0.8", "tower": "0.5"},
        )
        rc, out, err = self._run()
        self.assertEqual(rc, 0, f"dev-deps 中的 axum/tower 不应被拦截：{err}")
        rc, out, err = self._run("--json")
        self.assertEqual(rc, 0)
        self.assertEqual(json.loads(out)["violations"], [])

    # -- 破坏 4：依赖 wxlike-net 服务端 crate ------------------------------

    def test_wxlike_net_exit_1(self):
        write_workspace(self.root, ["crates/ffi", "crates/net"])
        write_crate(
            self.root, "crates/ffi", "wxlike-ffi",
            deps={"wxlike-net": path_dep("../net")},
        )
        write_crate(self.root, "crates/net", "wxlike-net")
        rc, out, err = self._run()
        self.assertEqual(rc, 1)
        combined = out + err
        self.assertIn("wxlike-net", combined)
        self.assertIn("wxlike-ffi -> wxlike-net", combined)

    # -- 破坏 5：缺少 wxlike-ffi 入口，fail-closed exit 2 -------------------

    def test_missing_entry_exit_2(self):
        write_workspace(self.root, ["crates/other"])
        write_crate(self.root, "crates/other", "wxlike-other", deps={"serde": "1"})
        rc, out, err = self._run()
        self.assertEqual(rc, 2)
        self.assertIn("wxlike-ffi", err)

    # -- 额外：空 members / 空依赖图 fail-closed -----------------------------

    def test_empty_workspace_members_exit_2(self):
        write_file(self.root, "Cargo.toml", '[workspace]\nmembers = []\n')
        rc, _out, err = self._run()
        self.assertEqual(rc, 2)
        self.assertIn("members", err)

    def test_entry_with_empty_dep_graph_exit_2(self):
        write_workspace(self.root, ["crates/ffi"])
        write_crate(self.root, "crates/ffi", "wxlike-ffi")  # 无任何依赖
        rc, _out, err = self._run()
        self.assertEqual(rc, 2)
        self.assertIn("依赖图为空", err)

    # -- 额外：target-specific 普通依赖拦截 / target dev 不拦截 -------------

    def test_target_specific_normal_axum_caught(self):
        write_workspace(self.root, ["crates/ffi"])
        write_crate(
            self.root, "crates/ffi", "wxlike-ffi",
            deps={"serde": "1"},
            target_deps={"cfg(unix)": {"axum": "0.8"}},
        )
        rc, out, err = self._run()
        self.assertEqual(rc, 1)
        self.assertIn("axum", out + err)

    def test_target_specific_dev_axum_not_flagged(self):
        write_workspace(self.root, ["crates/ffi"])
        write_crate(
            self.root, "crates/ffi", "wxlike-ffi",
            deps={"serde": "1"},
            target_dev_deps={"cfg(unix)": {"axum": "0.8"}},
        )
        rc, _out, err = self._run()
        self.assertEqual(rc, 0, f"target dev-dependencies 不应被拦截：{err}")

    # -- 额外：hyper / tower-http 等其余禁包同样命中 -------------------------

    def test_other_forbidden_crates_exit_1(self):
        for forbidden in ("hyper", "tower", "tower-http", "axum-core"):
            with self.subTest(forbidden=forbidden):
                # 每个子测试使用独立临时根，避免相互污染。
                with tempfile.TemporaryDirectory() as td:
                    root = Path(td)
                    write_workspace(root, ["crates/ffi"])
                    write_crate(
                        root, "crates/ffi", "wxlike-ffi",
                        deps={forbidden: "1"},
                    )
                    out, err = io.StringIO(), io.StringIO()
                    with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                        rc = guard.main(["--root", str(root)])
                    self.assertEqual(rc, 1, f"{forbidden} 必须被拦截")
                    self.assertIn(forbidden, out.getvalue() + err.getvalue())


class DependencyGuardWiringTest(unittest.TestCase):
    """dep_graph_guard 全仓扫描时必须调用本守卫（CI audit job 已有入口，零 workflow 改动）。"""

    def test_dep_graph_guard_reports_clean_repo(self):
        spec = importlib.util.spec_from_file_location(
            "dep_graph_guard_wiring", ROOT / "scripts" / "dep_graph_guard.py"
        )
        assert spec.loader is not None
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        self.assertIsNone(module.check_ffi_no_axum(ROOT))

    def test_dep_graph_guard_propagates_ffi_violation(self):
        spec = importlib.util.spec_from_file_location(
            "dep_graph_guard_wiring_bad", ROOT / "scripts" / "dep_graph_guard.py"
        )
        assert spec.loader is not None
        module = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(module)
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_workspace(root, ["crates/ffi"])
            write_crate(root, "crates/ffi", "wxlike-ffi", deps={"axum": "0.8"})
            finding = module.check_ffi_no_axum(root)
        self.assertIsNotNone(finding)
        self.assertIn("axum", finding)


if __name__ == "__main__":
    unittest.main(verbosity=2)
