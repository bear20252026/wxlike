#!/usr/bin/env python3
"""scripts/check-ffi-surface.py 的纯 Python 单测（零编译、零第三方依赖）。

运行：
    python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v

硬验收覆盖（issue #529 D2）：
- 解析 #[uniffi::export] impl 块方法（含构造器/async）、自由函数、callback trait、Record；
- 未导出 impl 块与私有方法不得计入；
- 模拟破坏：改一个方法名 / 删一个契约条目，守卫必须 exit=1 并列出精确双向差异。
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
GUARD_PATH = ROOT / "scripts" / "check-ffi-surface.py"


def load_guard():
    spec = importlib.util.spec_from_file_location("check_ffi_surface", GUARD_PATH)
    module = importlib.util.module_from_spec(spec)
    sys.modules["check_ffi_surface"] = module
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


guard = load_guard()


def write_file(root: Path, rel: str, content: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


SYNTH_RS = '''\
//! synthetic FFI surface for unit tests.

#[derive(uniffi::Record, Clone, Debug)]
pub struct Rec {
    pub a: String,
    pub b: i32,
}

#[derive(uniffi::Enum, Clone, Copy)]
pub enum IgnoredEnum { A, B }

#[uniffi::export]
impl WxlikeClient {
    #[uniffi::constructor]
    pub fn new() -> Self { Self }

    pub fn foo(&self) -> String { String::new() }

    pub async fn bar(&self) -> Result<u32, String> { Ok(1) }

    fn private_hidden(&self) {}
}

impl WxlikeClient {
    pub fn non_exported_secret(&self) {}
}

#[uniffi::export]
pub fn baz_free(x: String) -> String { x }

#[uniffi::export(callback_interface)]
pub trait EventSink {
    fn on_event(&self, event_json: String);
}
'''


class ParseTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        write_file(self.root, "crates/ffi/src/client/x.rs", SYNTH_RS)

    def tearDown(self):
        self._td.cleanup()

    def test_parses_methods_functions_records_and_excludes_private(self):
        surface = guard.parse_ffi_surface(self.root)
        self.assertEqual(surface.errors, [])
        ids = set(surface.methods)
        # 导出 impl 块内 pub 方法（含构造器、async）
        for expected in [
            "WxlikeClient.new",
            "WxlikeClient.foo",
            "WxlikeClient.bar",
            "baz_free",
            "EventSink.on_event",
        ]:
            self.assertIn(expected, ids, f"missing {expected}")
        # 私有方法与未导出 impl 块不得计入
        self.assertNotIn("WxlikeClient.private_hidden", ids)
        self.assertNotIn("WxlikeClient.non_exported_secret", ids)
        # Record 字段
        self.assertIn("Rec", surface.records)
        self.assertEqual(surface.records["Rec"], ["a", "b"])
        # 非 Record 的 Enum 不强制收集
        self.assertNotIn("IgnoredEnum", surface.records)

    def test_update_then_check_green(self):
        rc = guard.main(["--root", str(self.root), "--update"])
        self.assertEqual(rc, 0)
        snap_path = self.root / "contracts/mobile/ffi-surface.json"
        self.assertTrue(snap_path.exists())
        snap = json.loads(snap_path.read_text(encoding="utf-8"))
        self.assertEqual(snap["schema_version"], 1)
        rc = guard.main(["--root", str(self.root)])
        self.assertEqual(rc, 0)

    def test_missing_snapshot_fails_with_hint(self):
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            rc = guard.main(["--root", str(self.root)])
        self.assertEqual(rc, 1)
        self.assertIn("--update", stderr.getvalue())


class BreakSimulationTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        write_file(self.root, "crates/ffi/src/client/x.rs", SYNTH_RS)
        self.assertEqual(guard.main(["--root", str(self.root), "--update"]), 0)

    def tearDown(self):
        self._td.cleanup()

    def _check(self) -> tuple[int, str]:
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            rc = guard.main(["--root", str(self.root)])
        return rc, stderr.getvalue()

    def test_rename_method_code_only_and_doc_only_red(self):
        """破坏：代码把 foo 改名为 foo2，契约未更新 → 双向差异都必须报红。"""
        rs = self.root / "crates/ffi/src/client/x.rs"
        rs.write_text(rs.read_text(encoding="utf-8").replace("fn foo(", "fn foo2("), encoding="utf-8")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("WxlikeClient.foo2", err)   # 代码新增、契约缺失
        self.assertIn("WxlikeClient.foo", err)    # 契约声称、代码已删

    def test_delete_record_entry_in_contract_red(self):
        """破坏：从 ffi-surface.json 删掉 Rec 条目 → 代码新增 Record 报红。"""
        snap_path = self.root / "contracts/mobile/ffi-surface.json"
        snap = json.loads(snap_path.read_text(encoding="utf-8"))
        snap["records"] = [r for r in snap["records"] if r["name"] != "Rec"]
        snap_path.write_text(json.dumps(snap), encoding="utf-8")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("Rec", err)
        self.assertIn("代码新增 Record", err)

    def test_remove_code_method_doc_only_red(self):
        """破坏：代码删除 bar 方法，契约仍登记 → 契约声称存在但代码没有，报红。"""
        rs = self.root / "crates/ffi/src/client/x.rs"
        text = rs.read_text(encoding="utf-8")
        text = text.replace("    pub async fn bar(&self) -> Result<u32, String> { Ok(1) }\n", "")
        rs.write_text(text, encoding="utf-8")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("WxlikeClient.bar", err)
        self.assertIn("已不存在", err)

    def test_add_record_field_red(self):
        """破坏：Record 新增字段而契约未更新 → 字段级漂移报红。"""
        rs = self.root / "crates/ffi/src/client/x.rs"
        text = rs.read_text(encoding="utf-8").replace(
            "    pub b: i32,\n", "    pub b: i32,\n    pub c: String,\n"
        )
        rs.write_text(text, encoding="utf-8")
        rc, err = self._check()
        self.assertEqual(rc, 1)
        self.assertIn("Rec", err)
        self.assertIn("新增字段", err)


if __name__ == "__main__":
    unittest.main(verbosity=2)
