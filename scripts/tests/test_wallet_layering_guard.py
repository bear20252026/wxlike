#!/usr/bin/env python3
"""scripts/wallet_layering_guard.py 的纯 Python 单测（#571 方向 3 阶段 3）。

零 cargo / 零网络：
- 真实仓库当前必须干净（单向分层 + commerce offload/worker 生命周期不变量）；
- 合成夹具证明反向源码引用、offload 缺失、worker 签名退化、按请求 spawn 都会被抓；
- 注释里的架构讨论不得误报；
- 顶层 fn 切片能正确取到 handler 函数体。

运行：
    python3 -m unittest scripts.tests.test_wallet_layering_guard -v
"""

from __future__ import annotations

import contextlib
import importlib.util
import io
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
GUARD_PATH = ROOT / "scripts" / "wallet_layering_guard.py"


def load_guard():
    spec = importlib.util.spec_from_file_location("wallet_layering_guard", GUARD_PATH)
    module = importlib.util.module_from_spec(spec)
    sys.modules["wallet_layering_guard"] = module
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


guard = load_guard()


def write_file(root: Path, rel: str, content: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


# 满足全部 commerce_mount 结构不变量的最小合法夹具。
VALID_MOUNT = """
async fn run_action() {
    let _ = dispatch().await;
}
async fn callback_lookup() {
    let _ = lookup().await;
}
async fn provider_callback() {
    let _ = callback().await;
}
async fn payment_webhook() {
    let _ = webhook().await;
}
async fn run_sweep() {
    let _ = sweep().await;
}
pub fn spawn_commerce_workers(commerce: Arc<Commerce>) -> Vec<tokio::task::JoinHandle<()>> {
    tokio::spawn(commerce_sweep_loop());
}
"""


class RealRepoTests(unittest.TestCase):
    def test_current_repo_is_clean(self):
        violations = guard.scan(ROOT)
        self.assertEqual(violations, [], "\n".join(violations))

    def test_real_mount_handlers_are_native_async(self):
        text = (ROOT / guard.COMMERCE_MOUNT_REL).read_text(encoding="utf-8")
        for handler in guard.OFFLOAD_HANDLERS:
            body = guard.top_level_fn_span(text, handler)
            self.assertIsNotNone(body, f"缺少 handler {handler}")
            self.assertIn(".await", body, f"{handler} 必须直接 await 异步域调用")
            self.assertNotIn("spawn_blocking", body, f"{handler} 不得回退阻塞桥")

    def test_top_level_fn_span_missing_returns_none(self):
        self.assertIsNone(guard.top_level_fn_span("fn other() {}", "does_not_exist"))


class SourceEdgeTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def test_commerce_must_not_reference_platform(self):
        write_file(
            self.root,
            "crates/features/commerce/src/lib.rs",
            "use wxlike_platform::PlatformState;\n",
        )
        violations = guard.scan_source_edges(self.root)
        self.assertTrue(any("wxlike_platform" in v for v in violations), violations)

    def test_platform_must_not_skip_commerce_to_ledger(self):
        write_file(
            self.root,
            "crates/platform/src/lib.rs",
            "use wxlike_ledger::Money;\n",
        )
        violations = guard.scan_source_edges(self.root)
        self.assertTrue(any("wxlike_ledger" in v for v in violations), violations)

    def test_ledger_must_not_reference_upper_layers(self):
        write_file(
            self.root,
            "crates/ledger/src/lib.rs",
            "use wxlike_commerce::Commerce;\nuse wxlike_platform::Platform;\n",
        )
        violations = guard.scan_source_edges(self.root)
        self.assertEqual(len(violations), 2, violations)

    def test_allowed_directions_pass(self):
        write_file(
            self.root,
            "crates/features/commerce/src/lib.rs",
            "use wxlike_ledger::Money;\n",  # commerce -> ledger 合法
        )
        write_file(
            self.root,
            "crates/platform/src/lib.rs",
            "use wxlike_commerce::Commerce;\n",  # platform -> commerce 是规划方向，当前不禁
        )
        write_file(
            self.root,
            "crates/ledger/src/lib.rs",
            "use wxlike_types::Money;\n",
        )
        self.assertEqual(guard.scan_source_edges(self.root), [])

    def test_comments_do_not_trigger(self):
        write_file(
            self.root,
            "crates/features/commerce/src/lib.rs",
            "// 架构说明：commerce 不得依赖 wxlike_platform\n"
            "//! 文档注释同样提到 wxlike_platform\n"
            "pub fn ok() {}\n",
        )
        self.assertEqual(guard.scan_source_edges(self.root), [])


class CommerceMountTests(unittest.TestCase):
    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), VALID_MOUNT)

    def tearDown(self):
        self._td.cleanup()

    def test_valid_mount_passes(self):
        self.assertEqual(guard.scan_commerce_mount(self.root), [])

    def test_missing_mount_file_is_violation(self):
        empty = Path(tempfile.mkdtemp())
        try:
            violations = guard.scan_commerce_mount(empty)
            self.assertTrue(any("缺少 commerce 组合根" in v for v in violations))
        finally:
            import shutil

            shutil.rmtree(empty, ignore_errors=True)

    def test_missing_await_is_violation(self):
        text = VALID_MOUNT.replace(
            "async fn run_sweep() {\n    let _ = sweep().await;\n}\n",
            "async fn run_sweep() {}\n",
        )
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), text)
        violations = guard.scan_commerce_mount(self.root)
        self.assertTrue(any("run_sweep" in v and "await" in v for v in violations), violations)

    def test_handler_without_await_is_violation(self):
        text = VALID_MOUNT.replace(
            "async fn run_action() {\n    let _ = dispatch().await;\n}\n",
            "async fn run_action() { wxlike_commerce::http::dispatch(); }\n",
        )
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), text)
        violations = guard.scan_commerce_mount(self.root)
        self.assertTrue(any("run_action" in v and "await" in v for v in violations), violations)

    def test_spawn_blocking_bridge_is_violation(self):
        text = VALID_MOUNT.replace(
            "    let _ = sweep().await;",
            "    let _ = tokio::task::spawn_blocking(|| {}).await;",
        )
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), text)
        violations = guard.scan_commerce_mount(self.root)
        self.assertTrue(any("spawn_blocking" in v for v in violations), violations)

    def test_worker_signature_regression_is_violation(self):
        text = VALID_MOUNT.replace(
            "pub fn spawn_commerce_workers(commerce: Arc<Commerce>) -> Vec<tokio::task::JoinHandle<()>> {",
            "pub fn spawn_commerce_workers(commerce: Arc<Commerce>) {",
        )
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), text)
        violations = guard.scan_commerce_mount(self.root)
        self.assertTrue(any("JoinHandle" in v for v in violations), violations)

    def test_per_request_spawn_is_violation(self):
        text = VALID_MOUNT + "\nfn per_request() { tokio::spawn(async {}); }\n"
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), text)
        violations = guard.scan_commerce_mount(self.root)
        self.assertTrue(any("tokio::spawn 出现 2 处" in v for v in violations), violations)

    def test_main_exit_codes(self):
        # 干净夹具 → 0
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = guard.main(["--root", str(self.root)])
        self.assertEqual(code, 0, err.getvalue())

        # 破坏夹具 → 1
        write_file(
            self.root,
            "crates/features/commerce/src/lib.rs",
            "use wxlike_platform::X;\n",
        )
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = guard.main(["--root", str(self.root)])
        self.assertEqual(code, 1)
        self.assertIn("wxlike_platform", err.getvalue())


class RustSourceMaskingTests(unittest.TestCase):
    """#656：注释/字符串/#[cfg(test)] 必须先遮蔽，避免误报或掩盖真实代码。"""

    def test_line_and_block_comments_are_blanked(self):
        masked = guard.mask_rust_source(
            "// wxlike_platform\n"
            "/* wxlike_ledger\n   wxlike_commerce */\n"
            "pub fn ok() {}\n"
        )
        self.assertNotIn("wxlike_platform", masked)
        self.assertNotIn("wxlike_ledger", masked)
        self.assertIn("pub fn ok()", masked)
        # 换行保留（4 个物理行），行号对齐。
        self.assertEqual(masked.count("\n"), 4)

    def test_string_and_char_literals_are_blanked(self):
        masked = guard.mask_rust_source(
            'let s = "wxlike_platform";\n'
            "let c = 'x';\n"
            'let raw = r#"wxlike_ledger"#;\n'
            "pub fn ok() {}\n"
        )
        self.assertNotIn("wxlike_platform", masked)
        self.assertNotIn("wxlike_ledger", masked)
        self.assertIn("pub fn ok()", masked)

    def test_cfg_test_item_is_blanked_but_production_code_remains(self):
        source = (
            "pub fn production() {}\n"
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    use wxlike_platform::X;\n"
            "    fn t() { let _ = wxlike_ledger::Y; }\n"
            "}\n"
            "pub fn after_test() {}\n"
        )
        masked = guard.mask_rust_source(source)
        self.assertIn("pub fn production()", masked)
        self.assertIn("pub fn after_test()", masked)
        self.assertNotIn("wxlike_platform", masked)
        self.assertNotIn("wxlike_ledger", masked)

    def test_lifetime_apostrophe_is_not_treated_as_char_literal(self):
        # 生命周期 'a 不得被当成字符字面量吞掉后续真实代码。
        masked = guard.mask_rust_source("fn f<'a>(x: &'a str) -> &'a str { x }\n")
        self.assertIn("fn f<'a>", masked)


class MaskCrossNestingTests(unittest.TestCase):
    """#670：单遍状态机必须正确处理注释/字符串/字符/原始串的交叉嵌套。

    旧实现“先正则遮字符串、再剥注释”，注释里的引号会破坏词法；r#"..."# 的开闭
    # 数量独立且非贪婪，会在首个 `"` 提前闭合。以下用例钉死正确边界。
    """

    def assert_masked_keeps_code(self, source: str, *forbidden: str, keep: str):
        masked = guard.mask_rust_source(source)
        self.assertEqual(len(masked), len(source), "掩码必须等长以保持行号对齐")
        self.assertEqual(masked.count("\n"), source.count("\n"))
        for token in forbidden:
            self.assertNotIn(token, masked, f"字面量/注释内容未被遮蔽：{token}")
        self.assertIn(keep, masked, "字面量/注释之后的真实代码被吞掉")
        return masked

    def test_quote_inside_block_comment_does_not_pair_with_later_string(self):
        # 块注释里的孤立 `"` 不得与后面真实字符串的开引号配对，否则字符串内的
        # 禁边标识符会漏网（旧正则-first 实现的假阴性）。
        self.assert_masked_keeps_code(
            '/* he said " */\n'
            'let s = "wxlike_platform";\n'
            "let after_code = 1;\n",
            "wxlike_platform",
            keep="let after_code = 1;",
        )

    def test_double_slash_inside_normal_string_is_not_comment(self):
        self.assert_masked_keeps_code(
            'let u = "// wxlike_platform";\n'
            "let after_code = 1;\n",
            "wxlike_platform",
            keep="let after_code = 1;",
        )

    def test_block_comment_markers_inside_raw_string_are_content(self):
        self.assert_masked_keeps_code(
            'let r = r#"a /* wxlike_ledger */ c"#;\n'
            "let after_code = 1;\n",
            "wxlike_ledger",
            keep="let after_code = 1;",
        )

    def test_double_hash_raw_string_closes_by_matching_hash_count(self):
        # r##"..."## 内部可含单个 " 与单个 #；必须按 2 个 # 闭环，不能在首个 " 提前闭合。
        self.assert_masked_keeps_code(
            'let s = r##"a "b" c# d wxlike_commerce"##;\n'
            "let after_code = 2;\n",
            "wxlike_commerce",
            '"b"',
            keep="let after_code = 2;",
        )

    def test_single_hash_raw_string_with_embedded_quote_closes_at_hash_quote(self):
        # r#"a"b"# 中第一个 " 后不是 #，不得提前闭合；结尾 "# 才是定界符。
        self.assert_masked_keeps_code(
            'let s = r#"a"b"#;\n'
            "let after_code = 3;\n",
            '"b"#',
            keep="let after_code = 3;",
        )

    def test_block_comment_markers_inside_line_comment_do_not_open_block(self):
        self.assert_masked_keeps_code(
            "// /* not a block wxlike_platform */\n"
            "let after_code = 4;\n",
            "wxlike_platform",
            keep="let after_code = 4;",
        )

    def test_nested_block_comments_fully_blanked(self):
        self.assert_masked_keeps_code(
            "/* outer /* inner wxlike_ledger */ still */\n"
            "let after_code = 5;\n",
            "wxlike_ledger",
            keep="let after_code = 5;",
        )

    def test_char_literal_containing_double_quote_is_blanked(self):
        self.assert_masked_keeps_code(
            'let c = \'"\';\n'
            "let after_code = 6;\n",
            keep="let after_code = 6;",
        )

    def test_c_raw_string_prefix_recognized(self):
        # cr#"..."# 是 C 原始字符串，按 # 数量闭环；内部 /* 与引号均为内容。
        self.assert_masked_keeps_code(
            'let c = cr#"a "b" /* wxlike_platform */"#;\n'
            "let after_code = 7;\n",
            "wxlike_platform",
            keep="let after_code = 7;",
        )


class SourceEdgeBypassTests(unittest.TestCase):
    """#656：字符串/注释/cfg(test) 不得误报；package= 重命名别名必须被抓。"""

    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def test_string_and_comment_and_cfg_test_do_not_trigger(self):
        write_file(
            self.root,
            "crates/features/commerce/src/lib.rs",
            "// 注释提到 wxlike_platform\n"
            'const NOTE: &str = "wxlike_platform";\n'
            "#[cfg(test)]\n"
            "mod tests {\n"
            "    use wxlike_platform::X;\n"
            "}\n"
            "pub fn ok() {}\n",
        )
        self.assertEqual(guard.scan_source_edges(self.root), [])

    def test_package_rename_alias_is_detected(self):
        # Cargo.toml 用 package= 把真实包 wxlike-platform 起别名为 platform_alias，
        # 源码只能用别名；守卫必须按真实包名映射后抓到，而不是只认目录/规范名。
        write_file(
            self.root,
            "crates/features/commerce/Cargo.toml",
            '[package]\nname = "wxlike-commerce"\n'
            "[dependencies]\n"
            'platform_alias = { package = "wxlike-platform", path = "../platform" }\n',
        )
        write_file(
            self.root,
            "crates/features/commerce/src/lib.rs",
            "use platform_alias::PlatformState;\n",
        )
        violations = guard.scan_source_edges(self.root)
        self.assertTrue(any("platform_alias" in v for v in violations), violations)
        self.assertTrue(any("wxlike_platform" in v for v in violations), violations)

    def test_canonical_ref_still_detected_with_manifest_present(self):
        write_file(
            self.root,
            "crates/features/commerce/Cargo.toml",
            '[package]\nname = "wxlike-commerce"\n[dependencies]\n'
            'wxlike-platform = { path = "../platform" }\n',
        )
        write_file(
            self.root,
            "crates/features/commerce/src/lib.rs",
            "use wxlike_platform::PlatformState;\n",
        )
        violations = guard.scan_source_edges(self.root)
        self.assertTrue(any("wxlike_platform" in v for v in violations), violations)

    def test_rename_alias_in_dev_dependency_table_also_watched(self):
        write_file(
            self.root,
            "crates/platform/Cargo.toml",
            '[package]\nname = "wxlike-platform"\n'
            "[dev-dependencies]\n"
            'ledger_alias = { package = "wxlike-ledger", path = "../ledger" }\n',
        )
        write_file(
            self.root,
            "crates/platform/src/lib.rs",
            "use ledger_alias::Money;\n",
        )
        violations = guard.scan_source_edges(self.root)
        self.assertTrue(any("ledger_alias" in v for v in violations), violations)


class SpawnAliasTests(unittest.TestCase):
    """#656：use tokio::spawn 导入后的裸 spawn( 调用也要计入真实 spawn 形态。"""

    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def _mount(self, factory_body: str, extra: str = "") -> str:
        return (
            "use tokio::spawn;\n"
            "async fn run_action() { let _ = dispatch().await; }\n"
            "async fn callback_lookup() { let _ = lookup().await; }\n"
            "async fn provider_callback() { let _ = callback().await; }\n"
            "async fn payment_webhook() { let _ = webhook().await; }\n"
            "async fn run_sweep() { let _ = sweep().await; }\n"
            "pub fn spawn_commerce_workers(commerce: Arc<Commerce>) "
            "-> Vec<tokio::task::JoinHandle<()>> {\n"
            f"{factory_body}\n"
            "}\n"
            f"{extra}"
        )

    def test_bare_spawn_after_import_counts_as_single_worker_spawn(self):
        mount = self._mount("    spawn(commerce_sweep_loop());")
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), mount)
        self.assertEqual(guard.scan_commerce_mount(self.root), [])

    def test_brace_import_alias_counts(self):
        mount = self._mount("    spawn(commerce_sweep_loop());").replace(
            "use tokio::spawn;", "use tokio::{spawn};"
        )
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), mount)
        self.assertEqual(guard.scan_commerce_mount(self.root), [])

    def test_second_bare_spawn_is_violation(self):
        mount = self._mount(
            "    spawn(commerce_sweep_loop());",
            "\nfn per_request() { spawn(async {}); }\n",
        )
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), mount)
        violations = guard.scan_commerce_mount(self.root)
        self.assertTrue(any("tokio::spawn 出现 2 处" in v for v in violations), violations)

    def test_spawn_blocking_is_not_mistaken_for_spawn(self):
        # spawn_blocking( 不得被裸 spawn 正则误计为 tokio::spawn。
        self.assertEqual(guard._tokio_spawn_call_count("tokio::task::spawn_blocking(|| {})"), 0)


class RunSweepRegistrationTests(unittest.TestCase):
    """#656：run_sweep 必须逐函数体校验 offload，不能只靠全文件总数兜底。"""

    def setUp(self):
        self._td = tempfile.TemporaryDirectory()
        self.root = Path(self._td.name)

    def tearDown(self):
        self._td.cleanup()

    def test_run_sweep_body_without_await_is_violation_even_with_bridge_elsewhere(self):
        # 删掉 run_sweep 的直接 await，却在工厂里补一处 spawn_blocking；
        # 全文件阻塞桥检查与逐函数体检查都必须抓到。
        text = VALID_MOUNT.replace(
            "async fn run_sweep() {\n    let _ = sweep().await;\n}\n",
            "async fn run_sweep() {}\n",
        ).replace(
            "pub fn spawn_commerce_workers(commerce: Arc<Commerce>) -> Vec<tokio::task::JoinHandle<()>> {\n"
            "    tokio::spawn(commerce_sweep_loop());\n",
            "pub fn spawn_commerce_workers(commerce: Arc<Commerce>) -> Vec<tokio::task::JoinHandle<()>> {\n"
            "    let _ = tokio::task::spawn_blocking(|| {});\n"
            "    tokio::spawn(commerce_sweep_loop());\n",
        )
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), text)
        violations = guard.scan_commerce_mount(self.root)
        self.assertTrue(any("spawn_blocking" in v for v in violations), violations)
        self.assertTrue(
            any("run_sweep" in v and "await" in v for v in violations),
            violations,
        )


if __name__ == "__main__":
    unittest.main()
