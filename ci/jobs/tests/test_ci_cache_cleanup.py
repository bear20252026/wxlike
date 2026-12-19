#!/usr/bin/env python3
"""CI cache/cleanup batch regression tests（优化 2 / 7 / 9 + mobile-apk paths）。

纯 stdlib + PyYAML，无网络、无编译。覆盖：

* 优化 2：mobile-android 接入官方 gradle/actions/setup-gradle@v4 缓存，pin 合法，
  且只加缓存、不动 testDebugUnitTest/assembleDebug 断言步骤；
* 优化 7：mobile-android / mobile-ios 有意不启用 npm 缓存（无 lockfile、
  node 脚本仅用内置模块），防止后续被“凑一致”盲目加 cache: npm；
* 优化 9：contract / release 不再拉全量 fetch-depth（脚本不依赖 git 历史）；
  空 fragment `mobile` 已从 compose 列表退役且 job.yml 删除；
* mobile-apk.yml：push main 增加 paths 过滤，docs/根 md 不命中、真实 APK 输入命中，
  workflow_dispatch 保留，所有 uses 仍被 check_pins 接受；
* README 缓存文档同步（不再声称 “No Gradle cache configured yet”）。

audit/job.yml 与 build/job.yml 的 fetch-depth 归其他并行线，本文件只断言本批
名下文件，不锁定那两处（报告中给建议）。
"""

from __future__ import annotations

import importlib.util
import json
import re
import unittest
from fnmatch import fnmatchcase
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "ci" / "jobs"
POLICY = JOBS / "policy"

_spec = importlib.util.spec_from_file_location("check_pins", JOBS / "audit" / "check_pins.py")
check_pins = importlib.util.module_from_spec(_spec)
assert _spec.loader is not None
_spec.loader.exec_module(check_pins)


def load_yaml(rel: str) -> dict:
    return yaml.safe_load((ROOT / rel).read_text(encoding="utf-8"))


def get_on(data: dict):
    # PyYAML 1.1 会把未加引号的 `on` 解析成 True；本仓 workflow 统一加引号，
    # 这里两种键都兼容。
    return data.get("on", data.get(True))


def steps_of(job_doc: dict, job_id: str) -> list[dict]:
    return job_doc["jobs"][job_id].get("steps", [])


def checkout_step(steps: list[dict]) -> dict | None:
    for step in steps:
        uses = str(step.get("uses", ""))
        if "actions/checkout" in uses:
            return step
    return None


class MobileApkPathsFilterTest(unittest.TestCase):
    """手写 .github/workflows/mobile-apk.yml 的 push paths 过滤。"""

    @classmethod
    def setUpClass(cls):
        cls.path = ROOT / ".github" / "workflows" / "mobile-apk.yml"
        cls.doc = load_yaml(".github/workflows/mobile-apk.yml")
        cls.on = get_on(cls.doc)
        cls.patterns = list(cls.on["push"]["paths"])

    def test_push_main_branch_and_paths_and_dispatch(self):
        self.assertIn("main", self.on["push"]["branches"])
        self.assertTrue(self.patterns, "push.paths must be a non-empty list")
        self.assertIn("workflow_dispatch", self.on)

    def test_docs_and_root_markdown_never_match(self):
        doc_like = [
            "docs/architecture/12-async-db-guard.md",
            "docs/mobile-native/release-manifest.md",
            "README.md",
            "CHANGELOG.md",
            "CONTRIBUTING.md",
            "design/overview.md",
            "design/2026-12-19-ci-cache.md",
        ]
        for path in doc_like:
            matched = [p for p in self.patterns if fnmatchcase(path, p)]
            self.assertEqual(matched, [], f"{path} must not trigger mobile-apk; matched {matched}")

    def test_real_apk_inputs_match(self):
        real_inputs = [
            "apps/mobile-android/app/build.gradle.kts",
            "apps/mobile-android/gradlew",
            "apps/mobile-android/gradle/wrapper/gradle-wrapper.properties",
            "apps/mobile-android/app/src/main/AndroidManifest.xml",
            "crates/ffi/src/lib.rs",
            "crates/ffi/regenerate.sh",
            "crates/core/src/lib.rs",
            "Cargo.toml",
            "Cargo.lock",
            "rust-toolchain.toml",
            ".cargo/config.toml",
            "scripts/mobile/build-android-so.sh",
            ".github/workflows/mobile-apk.yml",
        ]
        for path in real_inputs:
            self.assertTrue(
                any(fnmatchcase(path, p) for p in self.patterns),
                f"{path} must match at least one push.paths pattern",
            )

    def test_unrelated_paths_do_not_match(self):
        # 逐条核对 workflow 实际步骤后刻意排除的路径（见 workflow 头注释）。
        unrelated = [
            "server/src/main.rs",
            "ui/src/App.tsx",
            "apps/mobile-ios/project.yml",
            "scripts/qa/android-arch-guard.sh",
            "ci/jobs/mobile-android/job.yml",
            "deploy/signing-docs/android.md",
        ]
        for path in unrelated:
            matched = [p for p in self.patterns if fnmatchcase(path, p)]
            self.assertEqual(matched, [], f"{path} was checked and excluded; matched {matched}")

    def test_every_uses_is_pinned_and_policy_accepts(self):
        pins = json.loads((POLICY / "action-pins.json").read_text(encoding="utf-8"))["actions"]
        for _path, _line, ref in check_pins.scan_files([self.path]):
            self.assertIsNone(check_pins.check_uses(ref, pins), f"unpinned/invalid action: {ref}")


class GradleCacheWiringTest(unittest.TestCase):
    """优化 2：mobile-android 接 setup-gradle@v4，只加缓存不改断言。"""

    @classmethod
    def setUpClass(cls):
        cls.raw = (JOBS / "mobile-android" / "job.yml").read_text(encoding="utf-8")
        cls.doc = yaml.safe_load(cls.raw)
        cls.steps = steps_of(cls.doc, "mobile-android")
        cls.pins = json.loads((POLICY / "action-pins.json").read_text(encoding="utf-8"))["actions"]

    def test_setup_gradle_pinned_and_accepted(self):
        refs = re.findall(r"uses:\s*gradle/actions/setup-gradle@([0-9a-f]{40})", self.raw)
        self.assertEqual(len(refs), 1, "mobile-android must declare exactly one setup-gradle step")
        sha = refs[0]
        pin_key = "gradle/actions/setup-gradle@v4"
        self.assertEqual(self.pins.get(pin_key), sha, "pin must match action-pins.json")
        self.assertIsNone(
            check_pins.check_uses(f"gradle/actions/setup-gradle@{sha}", self.pins)
        )

    def test_setup_gradle_runs_after_setup_java(self):
        names = [str(s.get("uses", "")) for s in self.steps]
        java_idx = next(i for i, u in enumerate(names) if "actions/setup-java" in u)
        gradle_idx = next(i for i, u in enumerate(names) if "gradle/actions/setup-gradle" in u)
        self.assertLess(java_idx, gradle_idx)

    def test_cache_is_enabled_by_default(self):
        gradle_step = next(
            s for s in self.steps if "gradle/actions/setup-gradle" in str(s.get("uses", ""))
        )
        with_block = gradle_step.get("with") or {}
        self.assertNotEqual(str(with_block.get("cache-disabled", "")).lower(), "true")

    def test_gradle_assertion_steps_are_unchanged(self):
        # 缓存步骤不得替换/删除既有 Gradle 断言步骤。
        for marker in ("testDebugUnitTest", "assembleDebug", "app-debug.apk"):
            self.assertIn(marker, self.raw, f"mobile-android job lost {marker}")
        # 断言步骤仍在原工作目录 apps/mobile-android。
        self.assertIn("working-directory: apps/mobile-android", self.raw)


class NpmCacheExceptionTest(unittest.TestCase):
    """优化 7：mobile-android/mobile-ios 无 lockfile，有意不启用 cache: npm。"""

    @classmethod
    def setUpClass(cls):
        cls.jobs = {
            name: (JOBS / name / "job.yml").read_text(encoding="utf-8")
            for name in ("mobile-android", "mobile-ios")
        }

    def test_setup_node_has_no_npm_cache_and_documents_exception(self):
        for name, raw in self.jobs.items():
            doc = yaml.safe_load(raw)
            node_step = next(
                s for s in steps_of(doc, name) if "actions/setup-node" in str(s.get("uses", ""))
            )
            with_block = node_step.get("with") or {}
            self.assertNotEqual(with_block.get("cache"), "npm", f"{name} must not blindly cache npm")
            self.assertIn("有意不启用 npm 缓存", raw, f"{name} must document the intentional exception")

    def test_no_npm_lockfile_or_package_json_in_mobile_shells(self):
        for shell in ("mobile-android", "mobile-ios"):
            root = ROOT / "apps" / shell
            self.assertFalse(list(root.rglob("package-lock.json")), f"{shell} has a lockfile?")
            self.assertFalse(list(root.rglob("package.json")), f"{shell} has package.json?")

    def test_verify_bindings_script_uses_node_builtins_only(self):
        script = (ROOT / "scripts" / "mobile" / "verify-bindings.mjs").read_text(encoding="utf-8")
        specifiers = re.findall(r"""from\s+['"]([^'"]+)['"]""", script)
        self.assertTrue(specifiers)
        for spec in specifiers:
            self.assertTrue(
                spec.startswith("node:") or spec.startswith("."),
                f"verify-bindings.mjs imports non-builtin/non-relative specifier: {spec}",
            )


class FetchDepthCleanupTest(unittest.TestCase):
    """优化 9①：contract/release 不依赖完整历史，去掉 fetch-depth: 0。"""

    def test_contract_checkout_uses_default_depth(self):
        doc = load_yaml("ci/jobs/contract/job.yml")
        step = checkout_step(steps_of(doc, "contract"))
        self.assertIsNotNone(step)
        self.assertNotEqual((step.get("with") or {}).get("fetch-depth"), 0)

    def test_release_checkout_uses_default_depth(self):
        doc = load_yaml("ci/jobs/release/job.yml")
        step = checkout_step(steps_of(doc, "release"))
        self.assertIsNotNone(step)
        self.assertNotEqual((step.get("with") or {}).get("fetch-depth"), 0)

    def test_contract_job_scripts_do_not_invoke_git_history(self):
        # 动态提取 contract job 实际执行的脚本，断言没有 argv 形式的 git 调用
        # （注释里的 “git diff” 文本不会匹配 ["git"]/'git' 字面量）。
        doc = load_yaml("ci/jobs/contract/job.yml")
        scripts: set[Path] = set()
        for step in steps_of(doc, "contract"):
            for match in re.finditer(
                r"(?:python3?|bash)\s+([\w./-]+\.(?:py|sh))", step.get("run", "")
            ):
                scripts.add(ROOT / match.group(1))
        self.assertTrue(scripts, "contract job should run at least one script")
        for script in scripts:
            if not script.is_file():
                continue
            text = script.read_text(encoding="utf-8")
            self.assertNotRegex(
                text,
                r'''["']git["']''',
                f"{script.relative_to(ROOT)} invokes git; contract fetch-depth removal needs review",
            )


class MobileFragmentRetirementTest(unittest.TestCase):
    """优化 9②：空 fragment `mobile` 从 compose 列表退役并删除 job.yml。"""

    def test_fragment_list_drops_mobile_but_keeps_native_jobs(self):
        base = load_yaml("ci/jobs/workflows/ci.workflow.yml")
        fragments = base["x-wxlike-fragments"]
        self.assertNotIn("mobile", fragments)
        self.assertIn("mobile-android", fragments)
        self.assertIn("mobile-ios", fragments)

    def test_empty_mobile_fragment_file_removed_but_gate_scripts_remain(self):
        self.assertFalse((JOBS / "mobile" / "job.yml").exists())
        # test_ci.py 仍加载这三个静态门禁脚本，不能随 job.yml 一起删。
        for name in ("check_apk.py", "check_device_evidence.py", "check_ipa.py"):
            self.assertTrue((JOBS / "mobile" / name).is_file(), name)

    def test_composed_and_live_ci_have_no_mobile_job_key(self):
        for rel in (".github/workflows/ci.yml", "ci/jobs/generated/ci.yml"):
            path = ROOT / rel
            if not path.exists():
                continue  # generated 在 compose 重生成前可能缺失；live 必须存在
            doc = yaml.safe_load(path.read_text(encoding="utf-8"))
            jobs = doc.get("jobs", {})
            self.assertNotIn("mobile", jobs, f"{rel} still composes the empty mobile job")
            self.assertIn("mobile-android", jobs, rel)
            self.assertIn("mobile-ios", jobs, rel)


class ReadmeCacheDocsTest(unittest.TestCase):
    """README 缓存说明与本批改动一致。"""

    @classmethod
    def setUpClass(cls):
        cls.text = (JOBS / "README.md").read_text(encoding="utf-8")

    def test_stale_no_gradle_cache_claim_removed(self):
        self.assertNotIn("No Gradle cache is configured yet", self.text)

    def test_gradle_cache_documented(self):
        self.assertIn("setup-gradle@v4", self.text)
        self.assertIn("mobile-android", self.text)

    def test_npm_exception_documented(self):
        self.assertIn("有意不启用 npm 缓存", self.text)
        self.assertIn("mobile-ios", self.text)

    def test_mobile_apk_paths_filter_documented(self):
        self.assertIn("mobile-apk.yml", self.text)
        self.assertIn("docs-only", self.text)
        self.assertIn("workflow_dispatch", self.text)


if __name__ == "__main__":
    unittest.main()
