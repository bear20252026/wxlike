#!/usr/bin/env python3
"""scripts/adr28_async_db_guard.py 的纯 Python 单测（零编译、零第三方依赖）。

运行：
    python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v

覆盖 #639 修复：
- drop_test_modules 先词法掩码注释/字符串，再精确剥离单个 #[cfg(test)] item
  （mod/fn/impl/struct/use 及其前置属性块），保留其它生产代码与行号映射；
- async move { .. } / tokio::spawn(async { .. }) 块内同步 DB 锁形状被检测，
  且 async fn 体内的块不重复上报；
- ui/src-tauri 与 crates/features/media 不再被 skip 名单静默跳过；/ffi/ 仍跳过。
"""

from __future__ import annotations

import importlib.util
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GUARD_PATH = ROOT / "scripts" / "adr28_async_db_guard.py"


def load_guard():
    spec = importlib.util.spec_from_file_location("adr28_async_db_guard", GUARD_PATH)
    module = importlib.util.module_from_spec(spec)
    sys.modules["adr28_async_db_guard"] = module
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


guard = load_guard()


def write_file(root: Path, rel: str, content: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


class DropTestModulesTests(unittest.TestCase):
    def strip(self, text: str) -> str:
        return guard.drop_test_modules(text)

    def test_comment_cfg_test_does_not_truncate_file(self):
        # 旧实现 text.find 命中注释里的 #[cfg(test)] 会把文件剩余部分整体抹掉。
        text = (
            "//! 迁移说明：原内联 `#[cfg(test)]` 已外迁。\n"
            "fn production() {\n    let x = 1;\n}\n"
        )
        out = self.strip(text)
        self.assertIn("fn production", out)
        self.assertIn("let x = 1", out)

    def test_string_literal_cfg_test_ignored(self):
        text = 'let marker = "#[cfg(test)]";\nfn after() {}\n'
        out = self.strip(text)
        self.assertIn("fn after", out)

    def test_inline_mod_stripped_but_production_after_kept(self):
        text = (
            "fn before() {}\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    fn t() { let x = 1; }\n"
            "}\n"
            "fn after() {}\n"
        )
        out = self.strip(text)
        self.assertIn("fn before", out)
        self.assertIn("fn after", out)
        self.assertNotIn("fn t", out)

    def test_cfg_test_fn_stripped(self):
        out = self.strip("#[cfg(test)]\nfn t() {}\nfn keep() {}\n")
        self.assertNotIn("fn t", out)
        self.assertIn("fn keep", out)

    def test_cfg_test_impl_stripped(self):
        out = self.strip("#[cfg(test)]\nimpl Foo {\n    fn t() {}\n}\nfn keep() {}\n")
        self.assertNotIn("impl Foo", out)
        self.assertIn("fn keep", out)

    def test_cfg_test_struct_stripped(self):
        out = self.strip("#[cfg(test)]\nstruct S { a: u8 }\nfn keep() {}\n")
        self.assertNotIn("struct S", out)
        self.assertIn("fn keep", out)

    def test_cfg_test_use_stripped_through_semicolon(self):
        out = self.strip("#[cfg(test)]\nuse std::collections::HashMap;\nfn keep() {}\n")
        self.assertNotIn("HashMap", out)
        self.assertIn("fn keep", out)

    def test_multiple_test_items_all_stripped(self):
        text = (
            "#[cfg(test)]\nmod a { fn t1() {} }\n"
            "fn middle() {}\n"
            "#[cfg(test)]\nmod b { fn t2() {} }\n"
            "fn end() {}\n"
        )
        out = self.strip(text)
        self.assertNotIn("fn t1", out)
        self.assertNotIn("fn t2", out)
        self.assertIn("fn middle", out)
        self.assertIn("fn end", out)

    def test_sibling_attributes_included_in_span(self):
        text = (
            "#[cfg(test)]\n"
            "#[allow(dead_code)]\n"
            "mod tests { fn t() {} }\n"
            "fn keep() {}\n"
        )
        out = self.strip(text)
        self.assertNotIn("allow(dead_code)", out)
        self.assertIn("fn keep", out)

    def test_line_mapping_preserved(self):
        text = (
            "fn before() {}\n"
            "#[cfg(test)]\n"
            "mod tests {\n    fn t() {}\n}\n"
            "fn after() {}\n"
        )
        out = self.strip(text)
        self.assertEqual(out.count("\n"), text.count("\n"))
        # after 仍在原第 6 行（换行未被增删）。
        self.assertEqual(out.index("fn after"), text.index("fn after"))


class AsyncBlockScanTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def scan_file(self, rel: str, content: str):
        write_file(self.root, rel, content)
        return guard.scan(self.root)

    def test_spawn_async_move_db_lock_flagged(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "fn spawn_worker() {\n"
            "    tokio::spawn(async move {\n"
            "        let mut c = self.db().lock();\n"
            "        c.transaction(|_| Ok(()));\n"
            "    });\n"
            "}\n",
        )
        self.assertTrue(any("async block" in f and "db().lock" in f for f in findings), findings)

    def test_bare_async_block_lock_flagged(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "fn f() {\n"
            "    let fut = async {\n"
            "        let g = state.db().lock();\n"
            "    };\n"
            "}\n",
        )
        self.assertTrue(any("async block" in f for f in findings), findings)

    def test_clean_async_block_no_finding(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "fn f() {\n"
            "    tokio::spawn(async move {\n"
            "        let x = 1;\n"
            "        let y = offload(|| 2);\n"
            "    });\n"
            "}\n",
        )
        self.assertEqual(findings, [])

    def test_block_inside_async_fn_not_duplicated(self):
        # 外层 async fn 自身无锁，内层块被函数级覆盖跳过 → 0 条。
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn handler() {\n"
            "    tokio::spawn(async move {\n"
            "        let x = 1;\n"
            "    });\n"
            "}\n",
        )
        self.assertEqual(findings, [])

    def test_lock_inside_spawn_in_async_fn_reported_once_under_fn(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn handler() {\n"
            "    tokio::spawn(async move {\n"
            "        let c = self.db().lock();\n"
            "    });\n"
            "}\n",
        )
        self.assertEqual(len(findings), 1, findings)
        self.assertIn("handler", findings[0])
        self.assertNotIn("async block", findings[0])

    def test_async_block_waiver_suppresses(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "fn f() {\n"
            "    tokio::spawn(async move {\n"
            "        // TODO(ADR-28)\n"
            "        let c = self.db().lock();\n"
            "    });\n"
            "}\n",
        )
        self.assertEqual(findings, [])

    def test_stale_waiver_in_async_block_flagged(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "fn f() {\n"
            "    tokio::spawn(async move {\n"
            "        // TODO(ADR-28)\n"
            "        let x = 1;\n"
            "    });\n"
            "}\n",
        )
        self.assertTrue(any("TODO(ADR-28)" in f for f in findings), findings)

    def test_enforced_async_block_leaked_sync_db_call_flagged(self):
        # admin 整 crate 强制：async 块里裸调同步持锁方法（未包 offload）→ 规则 3。
        findings = self.scan_file(
            "crates/admin/src/demo.rs",
            "struct S;\n"
            "impl S {\n"
            "    fn sync_db(&self) {\n"
            "        let c = self.db().lock();\n"
            "        let _ = c;\n"
            "    }\n"
            "}\n"
            "fn spawn_worker() {\n"
            "    tokio::spawn(async move {\n"
            "        let x = self.sync_db();\n"
            "    });\n"
            "}\n",
        )
        self.assertTrue(
            any("async block" in f and "sync_db" in f for f in findings), findings
        )


class AsyncFnRegressionTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def scan_file(self, rel: str, content: str):
        write_file(self.root, rel, content)
        return guard.scan(self.root)

    def test_async_fn_direct_lock_flagged(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h() {\n    let c = self.db().lock();\n}\n",
        )
        self.assertTrue(any("db().lock" in f for f in findings), findings)

    def test_async_fn_waiver_suppresses(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h() {\n"
            "    // TODO(ADR-28)\n"
            "    let c = self.db().lock();\n"
            "}\n",
        )
        self.assertEqual(findings, [])

    def test_async_fn_stale_waiver_flagged(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h() {\n    // TODO(ADR-28)\n    let x = 1;\n}\n",
        )
        self.assertTrue(any("挂着 TODO(ADR-28)" in f for f in findings), findings)


class ScopeCoverageTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def test_ui_tauri_and_media_are_scanned_ffi_still_skipped(self):
        write_file(self.root, "ui/src-tauri/src/commands.rs", "fn x() {}\n")
        write_file(self.root, "crates/features/media/src/lib.rs", "fn x() {}\n")
        write_file(self.root, "crates/ffi/src/lib.rs", "fn x() {}\n")
        rels = {p.relative_to(self.root).as_posix() for p in guard.production_files(self.root)}
        self.assertIn("ui/src-tauri/src/commands.rs", rels)
        self.assertIn("crates/features/media/src/lib.rs", rels)
        self.assertNotIn("crates/ffi/src/lib.rs", rels)

    def test_ui_tauri_async_block_lock_end_to_end(self):
        write_file(
            self.root,
            "ui/src-tauri/src/commands.rs",
            "#[tauri::command]\n"
            "fn run() {\n"
            "    tokio::spawn(async move {\n"
            "        let c = self.db().lock();\n"
            "    });\n"
            "}\n",
        )
        findings = guard.scan(self.root)
        self.assertTrue(
            any("ui/src-tauri/src/commands.rs" in f and "async block" in f for f in findings),
            findings,
        )


if __name__ == "__main__":
    unittest.main(verbosity=2)
