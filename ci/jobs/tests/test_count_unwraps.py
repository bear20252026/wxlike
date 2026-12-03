#!/usr/bin/env python3
"""count_unwraps 扫描覆盖自测。

目录化拆分（``crates/admin/src/commerce.rs`` → ``crates/admin/src/commerce/``
目录）后，文件路径从单层变成多层，最容易出现"按文件名/固定层级扫描"的漏扫。
这里钉死两件事：

1. 真实仓库里目录化后的嵌套子模块确实被递归扫到；
2. 临时合成仓库里 ``rglob`` 能覆盖任意深度子目录，同时仍排除
   ``tests/``、``examples/``、``benches/`` 与独立 ``tests.rs``。

另钉死当前生产 ``unwrap/expect`` 基线为 0（历史文档里的"70 处"只是旧快照）。
"""

from __future__ import annotations

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "scripts" / "count_unwraps.py"


def load_module():
    spec = importlib.util.spec_from_file_location("count_unwraps", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class CountUnwrapsCoverageTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.cu = load_module()

    def test_real_repo_scans_directoryized_submodules(self):
        files = self.cu.rust_files()
        # admin 四模块已目录化：commerce/identity/jobs/publishing 下的子文件必须在列。
        admin_nested = [
            f for f in files
            if f.startswith("crates/admin/src/")
            and "/" in f[len("crates/admin/src/"):]
        ]
        self.assertTrue(admin_nested, "admin 目录化子模块应被递归扫描，实际为空")
        # service.rs 已继续拆成 service/ 目录（mod/export/journal/merchant/...），
        # 这里钉住"两层嵌套的子文件"确实被 rglob 扫到，而不是旧单文件路径。
        self.assertTrue(
            any(f.endswith("commerce/service/export.rs") for f in admin_nested),
            f"缺少 commerce/service/export.rs，实际：{admin_nested[:10]}",
        )
        # 排除口径：测试目录 / 示例 / 基准 / 独立 tests.rs 一律不扫。
        leaked = [
            f for f in files
            if "/tests/" in f or "/examples/" in f or "/benches/" in f
            or f.endswith("tests.rs")
        ]
        self.assertEqual(leaked, [], f"测试/示例文件被误扫：{leaked[:5]}")

    def test_tmp_tree_nested_modules_included_and_tests_excluded(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            nested = root / "crates" / "foo" / "src" / "sub" / "deep"
            nested.mkdir(parents=True)
            (root / "crates" / "foo" / "src" / "sub" / "mod.rs").write_text(
                "fn a() {}\n", encoding="utf-8"
            )
            (nested / "child.rs").write_text("fn b() {}\n", encoding="utf-8")
            # 独立测试文件与集成测试目录都必须排除。
            (root / "crates" / "foo" / "src" / "tests.rs").write_text(
                "fn t() {}\n", encoding="utf-8"
            )
            (root / "crates" / "foo" / "tests").mkdir(parents=True)
            (root / "crates" / "foo" / "tests" / "it.rs").write_text(
                "fn it() {}\n", encoding="utf-8"
            )
            (root / "crates" / "foo" / "examples").mkdir(parents=True)
            (root / "crates" / "foo" / "examples" / "ex.rs").write_text(
                "fn ex() {}\n", encoding="utf-8"
            )

            files = self.cu.rust_files(root)
            self.assertIn("crates/foo/src/sub/mod.rs", files)
            self.assertIn("crates/foo/src/sub/deep/child.rs", files)
            self.assertNotIn("crates/foo/src/tests.rs", files)
            self.assertNotIn("crates/foo/tests/it.rs", files)
            self.assertNotIn("crates/foo/examples/ex.rs", files)

    def test_baseline_is_zero(self):
        data = json.loads(
            (ROOT / "scripts" / "unwrap-baseline.json").read_text(encoding="utf-8")
        )
        self.assertEqual(data.get("total"), 0)
        self.assertEqual(data.get("by_file"), {})
        self.assertEqual(
            data.get("roots"), ["crates", "server/src", "ui/src-tauri/src"]
        )


if __name__ == "__main__":
    unittest.main()
