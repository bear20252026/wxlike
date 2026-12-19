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
    let _ = tokio::task::spawn_blocking(|| {});
}
async fn callback_lookup() {
    let _ = tokio::task::spawn_blocking(|| {});
}
async fn provider_callback() {
    let _ = tokio::task::spawn_blocking(|| {});
}
async fn payment_webhook() {
    let _ = tokio::task::spawn_blocking(|| {});
}
async fn run_sweep() {
    let _ = tokio::task::spawn_blocking(|| {});
}
pub fn spawn_commerce_workers(commerce: Arc<Commerce>) -> Vec<tokio::task::JoinHandle<()>> {
    tokio::spawn(commerce_sweep_loop());
}
"""


class RealRepoTests(unittest.TestCase):
    def test_current_repo_is_clean(self):
        violations = guard.scan(ROOT)
        self.assertEqual(violations, [], "\n".join(violations))

    def test_real_mount_handlers_are_offloaded(self):
        text = (ROOT / guard.COMMERCE_MOUNT_REL).read_text(encoding="utf-8")
        for handler in guard.OFFLOAD_HANDLERS:
            body = guard.top_level_fn_span(text, handler)
            self.assertIsNotNone(body, f"缺少 handler {handler}")
            self.assertIn("spawn_blocking", body, f"{handler} 必须 offload 同步域调用")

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

    def test_insufficient_offload_is_violation(self):
        text = VALID_MOUNT.replace(
            "async fn run_sweep() {\n    let _ = tokio::task::spawn_blocking(|| {});\n}\n",
            "async fn run_sweep() {}\n",
        )
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), text)
        violations = guard.scan_commerce_mount(self.root)
        self.assertTrue(any("offload 不足" in v for v in violations), violations)

    def test_handler_without_offload_is_violation(self):
        text = VALID_MOUNT.replace(
            "async fn run_action() {\n    let _ = tokio::task::spawn_blocking(|| {});\n}\n",
            "async fn run_action() { wxlike_commerce::http::dispatch(); }\n",
        )
        write_file(self.root, str(guard.COMMERCE_MOUNT_REL), text)
        violations = guard.scan_commerce_mount(self.root)
        self.assertTrue(any("run_action" in v and "spawn_blocking" in v for v in violations), violations)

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


if __name__ == "__main__":
    unittest.main()
