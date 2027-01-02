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


class MaskLexerTests(unittest.TestCase):
    """#656：mask() 必须是正确的 Rust 词法器，不能把生命周期/raw string/char/嵌套注释吞错。"""

    def test_lifetime_not_treated_as_string_start(self):
        text = "fn f<'a>(x: &'a str) { let y = 1; }\n"
        out = guard.mask(text)
        self.assertEqual(len(out), len(text))  # 下标/行号对齐
        # 生命周期引号原样保留，且其后的真实代码没有被吞掉。
        self.assertIn("'a", out)
        self.assertIn("fn f", out)
        self.assertIn("str", out)
        self.assertIn("let y = 1", out)
        self.assertEqual(out.count("'"), text.count("'"))

    def test_static_lifetime_not_swallowed(self):
        text = "fn f() -> &'static str { \"x\" }\n"
        out = guard.mask(text)
        self.assertIn("'static", out)
        self.assertIn("fn f", out)
        self.assertIn("str", out)

    def test_raw_string_with_embedded_quotes_and_slashes_masked(self):
        text = 'let s = r#"he said "hi" // not a comment \'x\'"#;\nlet z = 2;\n'
        out = guard.mask(text)
        self.assertEqual(len(out), len(text))
        self.assertNotIn("he said", out)
        self.assertNotIn("not a comment", out)
        self.assertIn("let z = 2", out)  # raw 字符串之后的代码存活

    def test_byte_raw_string_with_double_hash(self):
        text = 'let b = br##"a "b" # c"##;\nlet after = 3;\n'
        out = guard.mask(text)
        self.assertNotIn("a ", out)
        self.assertIn("let after = 3", out)
        self.assertEqual(len(out), len(text))

    def test_c_raw_string_with_hash_and_embedded_content_masked(self):
        # #670：cr#"..."#（C 原始字符串）必须按 # 数量闭环，内部 " 与 /* 都是普通内容。
        text = 'let s = cr#"wxlike_craw "x" /* y */"#;\nlet after = 3;\n'
        out = guard.mask(text)
        self.assertEqual(len(out), len(text))
        self.assertNotIn("wxlike_craw", out)
        self.assertIn("let after = 3", out)

    def test_c_raw_string_zero_hash_and_normal_c_string(self):
        # cr"..."（零个 #）走 raw 状态；非 raw 的 c"..." 回落普通字符串状态。
        text = 'let a = cr"wxlike_cr0";\nlet b = c"wxlike_cstr";\nlet after = 4;\n'
        out = guard.mask(text)
        self.assertEqual(len(out), len(text))
        self.assertNotIn("wxlike_cr0", out)
        self.assertNotIn("wxlike_cstr", out)
        self.assertIn("let after = 4", out)

    def test_char_literal_braces_do_not_unbalance(self):
        text = "fn f() { let c = '}'; let d = '{'; }\n"
        out = guard.mask(text)
        # 两个字符字面量里的 }/{ 被抹掉，只剩函数体闭合的那个 }。
        self.assertEqual(out.count("}"), 1)
        self.assertIn("fn f", out)
        self.assertTrue(out.rstrip().endswith("}"))

    def test_escaped_char_literal(self):
        text = "let nl = '\\n'; let tab = '\\t';\n"
        out = guard.mask(text)
        self.assertEqual(len(out), len(text))
        self.assertIn("let tab", out)

    def test_nested_block_comments_fully_masked(self):
        text = "/* outer /* inner */ still outer */ let x = 1;\n"
        out = guard.mask(text)
        self.assertNotIn("outer", out)
        self.assertNotIn("inner", out)
        self.assertIn("let x = 1", out)

    def test_line_comment_with_quote_does_not_swallow_code(self):
        text = "// don't \"swallow\" the rest\nlet y = 2;\n"
        out = guard.mask(text)
        self.assertNotIn("swallow", out)
        self.assertIn("let y = 2", out)

    def test_escaped_quote_in_normal_string(self):
        text = 'let s = "a\\"b"; let z = 3;\n'
        out = guard.mask(text)
        self.assertEqual(len(out), len(text))
        self.assertIn("let z = 3", out)
        # 字符串内容（含被转义的引号）整体被抹成空格，a/b 不残留。
        self.assertNotIn("a", out)
        self.assertNotIn("b", out)

    def test_mask_literals_keeps_comments_but_blanks_strings(self):
        text = '// TODO(ADR-28) real comment\nlet s = "TODO(ADR-28) in string";\n'
        out = guard.mask_literals(text)
        self.assertIn("TODO(ADR-28)", out)  # 真实注释保留
        # 字符串里的标记被抹掉（字符串整体变空格）。
        self.assertNotIn("in string", out)


class Adr28BlindSpotRegressionTests(unittest.TestCase):
    """#656：补齐 acquire/with_tx/block_on/非白名单接收者/多空格 async fn/字符串豁免。"""

    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def scan_file(self, rel: str, content: str):
        write_file(self.root, rel, content)
        return guard.scan(self.root)

    def test_db_acquire_is_safe_with_async_port(self):
        # 新 async 端口：db().acquire() 只克隆 owned Arc 句柄，不取同步锁、
        # 不持守卫，跨 await 安全，不再判违规。
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h() {\n    let c = self.db().acquire();\n}\n",
        )
        self.assertEqual(findings, [], findings)

    def test_held_connection_with_tx_flagged(self):
        # 持有连接变量再 with_tx（非安全的 db().with_tx 一次性链）必须报。
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h(conn: &Connection) {\n"
            "    conn.with_tx(|tx| Ok(()));\n"
            "}\n",
        )
        self.assertTrue(any("with_tx" in f for f in findings), findings)

    def test_safe_db_with_tx_one_shot_not_flagged(self):
        # 真实仓库形状：self.db().with_tx(|c| ..)?; 内部加锁、闭包返回即释放，
        # 锁不跨 await，不得误报（#656 反 Goodhart：精确区分而非一刀切）。
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h() {\n"
            "    let x = self.db().with_tx(|c| Ok(()));\n"
            "    let _ = x;\n"
            "}\n",
        )
        self.assertEqual(findings, [])

    def test_block_on_flagged_in_async_fn(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h() {\n"
            "    futures::executor::block_on(async { let x = 1; });\n"
            "}\n",
        )
        self.assertTrue(any("block_on" in f for f in findings), findings)

    def test_non_whitelist_receiver_sync_db_call_flagged(self):
        # 旧 RECEIVER 白名单只有 self/this/platform/state/p；conn 这类句柄变量
        # 必须被规则 3 捕获（admin 整 crate 强制）。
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
            "        let conn = acquire_conn();\n"
            "        conn.sync_db();\n"
            "    });\n"
            "}\n",
        )
        self.assertTrue(any("sync_db" in f for f in findings), findings)

    def test_async_fn_multiple_spaces_still_flagged(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async  fn h() {\n    let c = self.db().lock();\n}\n",
        )
        self.assertTrue(any("h" in f and "db().lock" in f for f in findings), findings)

    def test_iter_fns_skips_async_fn_with_multiple_spaces_for_sync_path(self):
        # SYNC_FN 那一路不得把 `async  fn h` 当成同步 fn 收进种子闭包。
        code = "async  fn h() {}\nfn real_sync() {}\n"
        names = [n for n, _, _, _ in guard.iter_fns(code, guard.SYNC_FN)]
        self.assertNotIn("h", names)
        self.assertIn("real_sync", names)

    def test_todo_in_string_does_not_waive_real_lock(self):
        # 字符串字面量里的 TODO(ADR-28) 不是真实豁免：仍须报 db().lock()。
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h() {\n"
            '    let marker = "TODO(ADR-28)";\n'
            "    let c = self.db().lock();\n"
            "}\n",
        )
        self.assertTrue(any("db().lock" in f for f in findings), findings)

    def test_string_only_todo_does_not_create_stale_waiver(self):
        # 只有字符串里的标记、体内无违规：不得误报“挂着 TODO 但已无违规”。
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h() {\n"
            '    let marker = "TODO(ADR-28)";\n'
            "    let x = 1;\n"
            "}\n",
        )
        self.assertEqual(findings, [])

    def test_real_comment_todo_still_waives(self):
        findings = self.scan_file(
            "crates/platform/src/demo.rs",
            "async fn h() {\n"
            "    // TODO(ADR-28)\n"
            "    let c = self.db().lock();\n"
            "}\n",
        )
        self.assertEqual(findings, [])


class NonDbImplSkipTests(unittest.TestCase):
    """#670：登记的内存锁替身 impl 内跳过 acquire/with_tx/block_on 通用同步原语，
    但 db().lock() / .lock()+transaction 连接锁硬形状不豁免；豁免按 (文件, 类型) 登记。"""

    REL = "crates/admin/src/privacy_port.rs"

    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def scan_file(self, rel: str, content: str):
        write_file(self.root, rel, content)
        return guard.scan(self.root)

    def test_registered_fixture_skips_sync_primitives(self):
        findings = self.scan_file(
            self.REL,
            "impl FixturePrivacyPort {\n"
            "    async fn h(&self) {\n"
            "        let c = self.db().acquire();\n"
            "        conn.with_tx(|t| Ok(()));\n"
            "        futures::executor::block_on(async {});\n"
            "    }\n"
            "}\n",
        )
        self.assertEqual(findings, [], findings)

    def test_registered_fixture_async_block_skips_primitives(self):
        findings = self.scan_file(
            self.REL,
            "impl FixturePrivacyPort {\n"
            "    fn spawn(&self) {\n"
            "        tokio::spawn(async move {\n"
            "            let c = self.db().acquire();\n"
            "            futures::executor::block_on(async {});\n"
            "        });\n"
            "    }\n"
            "}\n",
        )
        self.assertEqual(findings, [], findings)

    def test_registered_fixture_still_flags_db_lock(self):
        findings = self.scan_file(
            self.REL,
            "impl FixturePrivacyPort {\n"
            "    async fn h(&self) {\n"
            "        let c = self.db().lock();\n"
            "    }\n"
            "}\n",
        )
        self.assertTrue(any("db().lock" in f for f in findings), findings)

    def test_registered_fixture_still_flags_lock_then_transaction(self):
        findings = self.scan_file(
            self.REL,
            "impl FixturePrivacyPort {\n"
            "    async fn h(&self) {\n"
            "        let g = self.inner.lock();\n"
            "        g.transaction();\n"
            "    }\n"
            "}\n",
        )
        self.assertTrue(any("transaction" in f for f in findings), findings)

    def test_unregistered_type_in_same_file_not_exempt(self):
        # 豁免按 (rel, 类型名) 登记；同文件里未登记的 impl 不得享受跳过。
        findings = self.scan_file(
            self.REL,
            "impl UnregisteredPort {\n"
            "    async fn h(&self) {\n"
            "        let g = self.inner.lock();\n"
            "        g.transaction();\n"
            "    }\n"
            "}\n",
        )
        self.assertTrue(any("transaction" in f for f in findings), findings)


class RealRepoBaselineTests(unittest.TestCase):
    """#656：修好词法器后对真实仓库做一次完整扫描，基线必须仍为 0（不得靠放宽过关）。"""

    def test_real_repo_scan_clean(self):
        findings = guard.scan(ROOT)
        self.assertEqual(findings, [], findings[:10])


if __name__ == "__main__":
    unittest.main(verbosity=2)
