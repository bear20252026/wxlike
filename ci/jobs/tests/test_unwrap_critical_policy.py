#!/usr/bin/env python3
"""#681：unwrap/expect 守卫已由 clippy 原生 lint 等价接管。

旧守卫 ``ci/jobs/build/check_added_unwraps.py`` 配合
``ci/jobs/policy/unwrap-critical.json``（只在 diff 新增行上扫关键生产路径）已删除。
新硬阻断是**生产目标** clippy restriction lint ``clippy::unwrap_used`` /
``clippy::expect_used``：

* 根 workspace：``ci/jobs/build/job.yml`` 的 ``clippy`` 作业，full 与 quick
  两条路径都跑，且生产命令**不带** ``--all-targets``（``#[cfg(test)]`` 模块与
  tests 目标不编译，避免测试代码合法 ``.unwrap()`` 被误伤）；原有
  ``--all-targets`` 常规 clippy 步骤保留不削弱。
* 独立 workspace ``ui/src-tauri``（根 ``Cargo.toml`` ``exclude = ["ui"]``，
  根 clippy 不覆盖）：``ci/jobs/desktop/job.yml`` 的 ``desktop`` 作业安装
  clippy component 后跑独立 manifest 的生产目标检查。

``unwrap`` 作业保留 ``scripts/count_unwraps.py --fail-on-increase`` 基线统计。

零 cargo / 零网络：解析 YAML 片段、生成物与 live workflow，并用 select_targets
纯函数钉住 ``ui/src-tauri/**`` 变更必开 desktop 作业。
"""

from __future__ import annotations

import importlib.util
import json
import re
import sys
import unittest
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "ci" / "jobs"

OLD_GUARD = JOBS / "build" / "check_added_unwraps.py"
OLD_POLICY = JOBS / "policy" / "unwrap-critical.json"

BUILD_FRAGMENT = JOBS / "build" / "job.yml"
DESKTOP_FRAGMENT = JOBS / "desktop" / "job.yml"
AUDIT_FRAGMENT = JOBS / "audit" / "job.yml"
GENERATED_CI = JOBS / "generated" / "ci.yml"
LIVE_CI = ROOT / ".github" / "workflows" / "ci.yml"
PATHS_POLICY = JOBS / "policy" / "paths.json"
REQUIRED_CHECKS = JOBS / "policy" / "required-checks.json"
UI_TAURI_BUILD_RS = ROOT / "ui" / "src-tauri" / "build.rs"
UI_DESKTOP_CORE_BUILD_RS = ROOT / "ui" / "desktop-core" / "build.rs"

# 直接 .unwrap()/.expect() 调用；unwrap_or_else 等组合子不在此列（不触发 restriction lint）。
DIRECT_UNWRAP_RE = re.compile(r"\.unwrap\s*\(|\.expect\s*\(")

# 生产目标 clippy 命令的权威形态（flags 顺序允许等价调整，但这些 token 必须齐全）。
ROOT_FULL_PRODUCTION = (
    "cargo clippy --workspace --locked -- "
    "-D clippy::unwrap_used -D clippy::expect_used -D warnings"
)
ROOT_QUICK_PRODUCTION = (
    'cargo clippy --locked --manifest-path "$manifest" -- '
    "-D clippy::unwrap_used -D clippy::expect_used -D warnings"
)
DESKTOP_PRODUCTION = (
    "cargo clippy --locked --manifest-path ui/src-tauri/Cargo.toml -- "
    "-D clippy::unwrap_used -D clippy::expect_used"
)
# 原有常规 clippy 步骤必须保留（不削弱）。
ROOT_FULL_ALL_TARGETS = "cargo clippy --workspace --all-targets --locked -- -D warnings"
ROOT_QUICK_ALL_TARGETS_NEEDLE = (
    'cargo clippy --locked --manifest-path "$manifest" --all-targets -- -D warnings'
)
DESKTOP_TEST_STEP = "cargo test --locked --manifest-path ui/src-tauri/Cargo.toml"

OLD_TOKENS = ("check_added_unwraps", "unwrap-critical.json", "C11 no new unwrap")


def load_yaml(path: Path) -> dict:
    return yaml.safe_load(path.read_text(encoding="utf-8"))


def job_steps(job: dict) -> list[dict]:
    return list(job.get("steps") or [])


def step_runs(job: dict) -> list[str]:
    return [str(step.get("run") or "") for step in job_steps(job) if step.get("run")]


def production_steps(job: dict) -> list[dict]:
    return [
        step
        for step in job_steps(job)
        if "clippy::unwrap_used" in str(step.get("run") or "")
    ]


def load_select_targets():
    """以独立模块名加载 build/select_targets.py（其内部自行插入 sys.path）。"""
    spec = importlib.util.spec_from_file_location(
        "select_targets_under_test", JOBS / "build" / "select_targets.py"
    )
    module = importlib.util.module_from_spec(spec)
    sys.modules["select_targets_under_test"] = module
    spec.loader.exec_module(module)
    return module


class OldGuardRemovalTest(unittest.TestCase):
    def test_old_guard_script_and_policy_deleted(self):
        self.assertFalse(OLD_GUARD.exists(), "check_added_unwraps.py 必须删除")
        self.assertFalse(OLD_POLICY.exists(), "unwrap-critical.json 必须删除")

    def test_audit_unwrap_job_keeps_baseline_and_drops_old_scan(self):
        audit = load_yaml(AUDIT_FRAGMENT)["jobs"]
        unwrap = audit["unwrap"]
        runs = step_runs(unwrap)
        combined = "\n".join(runs)

        self.assertIn(
            "python scripts/count_unwraps.py --fail-on-increase --details",
            combined,
            "count_unwraps --fail-on-increase 基线步骤必须保留",
        )
        self.assertNotIn("check_added_unwraps", combined)
        self.assertNotIn("unwrap-critical", combined)
        self.assertNotIn("C11 no new unwrap", combined)

        # 旧 diff 扫描专用的 CI_BASE_SHA/CI_HEAD_SHA env 必须随步骤一起删除。
        for step in job_steps(unwrap):
            env = step.get("env") or {}
            self.assertNotIn("CI_BASE_SHA", env)
            self.assertNotIn("CI_HEAD_SHA", env)

        # unwrap 作业仍是 required job（gate 聚合、required-checks 登记）。
        required = json.loads(REQUIRED_CHECKS.read_text(encoding="utf-8"))["required"]
        self.assertIn("unwrap", required)

    def test_no_old_invocation_tokens_in_active_ci_wiring(self):
        # 可执行 CI 接线（片段/生成物/live workflow 的 name/if/run/env 等活动字段）
        # 不得再调用旧守卫；YAML 注释与 README 历史说明不在扫描范围。
        def active_strings(node):
            if isinstance(node, str):
                yield node
            elif isinstance(node, dict):
                for value in node.values():
                    yield from active_strings(value)
            elif isinstance(node, list):
                for item in node:
                    yield from active_strings(item)

        for path in (AUDIT_FRAGMENT, BUILD_FRAGMENT, DESKTOP_FRAGMENT,
                     GENERATED_CI, LIVE_CI):
            data = load_yaml(path)
            for value in active_strings(data):
                for token in OLD_TOKENS:
                    self.assertNotIn(token, value, f"{path} 活动字段仍引用旧守卫: {token}")


class RootClippyProductionLintTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.build_jobs = load_yaml(BUILD_FRAGMENT)["jobs"]
        cls.clippy = cls.build_jobs["clippy"]
        cls.generated = load_yaml(GENERATED_CI)["jobs"]
        cls.live_jobs = load_yaml(LIVE_CI)["jobs"]

    def test_full_tier_production_step_present_without_all_targets(self):
        steps = production_steps(self.clippy)
        full = [s for s in steps if "--workspace" in str(s.get("run"))]
        self.assertEqual(len(full), 1, "full 档必须恰有一条 workspace 生产 clippy 步骤")
        run = full[0]["run"]
        self.assertIn(ROOT_FULL_PRODUCTION, run)
        self.assertNotIn("--all-targets", run, "生产目标检查不得带 --all-targets")
        self.assertIn("full_tier == 'true'", full[0].get("if", ""))

    def test_quick_tier_production_step_present_per_package_without_all_targets(self):
        steps = production_steps(self.clippy)
        quick = [s for s in steps if "--manifest-path" in str(s.get("run"))]
        self.assertEqual(len(quick), 1, "quick 档必须恰有一条逐包生产 clippy 步骤")
        run = quick[0]["run"]
        self.assertIn(ROOT_QUICK_PRODUCTION, run)
        self.assertNotIn("--all-targets", run, "生产目标检查不得带 --all-targets")
        self.assertIn("full_tier != 'true'", quick[0].get("if", ""))

    def test_original_all_targets_clippy_steps_retained(self):
        runs = step_runs(self.clippy)
        self.assertIn(ROOT_FULL_ALL_TARGETS, runs, "full 档 --all-targets 常规 clippy 不得削弱")
        self.assertTrue(
            any(ROOT_QUICK_ALL_TARGETS_NEEDLE in run for run in runs),
            "quick 档 --all-targets 常规 clippy 循环不得削弱",
        )

    def test_generated_and_live_carry_root_production_commands(self):
        gen_clippy_runs = "\n".join(step_runs(self.generated["clippy"]))
        live_clippy_runs = "\n".join(step_runs(self.live_jobs["clippy"]))
        for runs in (gen_clippy_runs, live_clippy_runs):
            self.assertIn(ROOT_FULL_PRODUCTION, runs)
            self.assertIn(ROOT_QUICK_PRODUCTION, runs)

    def test_new_steps_have_no_swallowing_or_allow(self):
        for step in production_steps(self.clippy):
            self.assertNotIn("continue-on-error", step)
            self.assertNotIn("#[allow]", str(step.get("run") or ""))
            self.assertNotIn("|| true", str(step.get("run") or ""))


class DesktopUiSrcTauriProductionLintTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.desktop_jobs = load_yaml(DESKTOP_FRAGMENT)["jobs"]
        cls.desktop = cls.desktop_jobs["desktop"]
        cls.generated = load_yaml(GENERATED_CI)["jobs"]
        cls.live_jobs = load_yaml(LIVE_CI)["jobs"]

    def test_toolchain_installs_clippy_component(self):
        toolchain = next(
            step for step in job_steps(self.desktop) if step.get("name") == "toolchain"
        )
        self.assertIn("--component clippy", toolchain["run"])

    def test_desktop_runs_production_clippy_on_independent_workspace(self):
        steps = production_steps(self.desktop)
        self.assertEqual(len(steps), 1, "desktop 作业必须有一条 ui/src-tauri 生产 clippy")
        run = steps[0]["run"]
        self.assertIn(DESKTOP_PRODUCTION, run)
        self.assertNotIn("--all-targets", run, "ui/src-tauri 生产检查不得带 --all-targets")
        self.assertIn("ui/src-tauri/Cargo.toml", run)

    def test_desktop_keeps_existing_tauri_test_step(self):
        self.assertTrue(
            any(DESKTOP_TEST_STEP in run for run in step_runs(self.desktop)),
            "desktop 作业原有 cargo test 步骤不得删除",
        )

    def test_desktop_clippy_runs_after_frontend_bundle(self):
        names = [step.get("name", "") for step in job_steps(self.desktop)]
        clippy_idx = next(
            i for i, name in enumerate(names) if name.startswith("C11 production unwrap/expect")
        )
        bundle_idx = next(
            i for i, name in enumerate(names) if name.startswith("C9 new UI bundle")
        )
        self.assertGreater(
            clippy_idx,
            bundle_idx,
            "clippy 必须在 frontendDist 生成之后运行，否则 tauri::generate_context! 会失败",
        )

    def test_generated_and_live_carry_desktop_command(self):
        gen_runs = "\n".join(step_runs(self.generated["desktop"]))
        live_runs = "\n".join(step_runs(self.live_jobs["desktop"]))
        self.assertIn(DESKTOP_PRODUCTION, gen_runs)
        self.assertIn(DESKTOP_PRODUCTION, live_runs)

    def test_desktop_job_condition_covers_ui_src_tauri(self):
        # ui/src-tauri 变更同时置 desktop/ui 域标志；desktop 作业 if 含二者与 full_tier。
        expr = self.desktop.get("if", "")
        self.assertIn("desktop", expr)
        self.assertIn("ui", expr)
        self.assertIn("full_tier", expr)

    def test_new_desktop_step_has_no_swallowing_or_allow(self):
        for step in production_steps(self.desktop):
            self.assertNotIn("continue-on-error", step)
            self.assertNotIn("#[allow]", str(step.get("run") or ""))
            self.assertNotIn("|| true", str(step.get("run") or ""))


class UiSrcTauriSelectionCoverageTest(unittest.TestCase):
    """ui/src-tauri 是独立 workspace，根 clippy 不覆盖；必须由 desktop 作业兜底。"""

    def test_ui_src_tauri_is_full_matrix_trigger(self):
        policy = json.loads(PATHS_POLICY.read_text(encoding="utf-8"))
        self.assertIn("ui/src-tauri/**", policy["full_matrix_triggers"])
        # desktop 域与 ui 域都覆盖 ui/**（含 ui/src-tauri/**）。
        self.assertIn("ui/**", policy["targets"]["desktop"])
        self.assertIn("ui/**", policy["targets"]["ui"])

    def test_ui_src_tauri_change_forces_full_tier_and_desktop_targets(self):
        select = load_select_targets()
        policy = json.loads(PATHS_POLICY.read_text(encoding="utf-8"))
        result = select.classify(["ui/src-tauri/src/commands.rs"], policy)
        self.assertTrue(result["targets"]["desktop"])
        self.assertTrue(result["targets"]["ui"])
        self.assertTrue(result["full"], "ui/src-tauri/** 命中 full_matrix_trigger")
        tiered = select.apply_tier(dict(result), "pull_request", changed_lines=10)
        self.assertEqual(tiered["tier"], "full", "小改动快车道也不得跳过 desktop 作业")

    def test_root_clippy_is_rust_only_so_desktop_is_required(self):
        build_jobs = load_yaml(BUILD_FRAGMENT)["jobs"]
        self.assertEqual(
            build_jobs["clippy"].get("if"),
            "needs.select.outputs.rust == 'true'",
        )
        # 纯 ui/src-tauri 变更不置 rust 标志（paths.json rust 目标不含 ui/），
        # 因此根 clippy 作业会跳过；desktop 作业是唯一的生产 unwrap/expect 覆盖。
        policy = json.loads(PATHS_POLICY.read_text(encoding="utf-8"))
        self.assertFalse(
            any("ui/src-tauri" in pattern for pattern in policy["targets"]["rust"]),
            "rust 目标不应包含 ui/src-tauri（独立 workspace 由 desktop 覆盖）",
        )


class UiSrcTauriBuildScriptTest(unittest.TestCase):
    """build.rs 是 custom-build target，默认也被 desktop job 的生产 clippy 检查。

    ``count_unwraps.py`` 只扫 ``ui/src-tauri/src``，不覆盖 build script；
    这里用文本断言钉住 build.rs 不得重新引入直接 ``.unwrap()/.expect()``，
    且两个 cargo 注入变量仍保持「缺失即 panic」的 fail-closed 语义。
    """

    @classmethod
    def setUpClass(cls) -> None:
        cls.ui_text = UI_TAURI_BUILD_RS.read_text(encoding="utf-8")
        cls.text = UI_DESKTOP_CORE_BUILD_RS.read_text(encoding="utf-8")

    def test_build_rs_has_no_direct_unwrap_or_expect(self):
        for path, text in (
            ("ui/src-tauri/build.rs", self.ui_text),
            ("ui/desktop-core/build.rs", self.text),
        ):
            matches = DIRECT_UNWRAP_RE.findall(text)
            self.assertEqual(matches, [], f"{path} 仍有直接 unwrap/expect: {matches}")

    def test_build_rs_keeps_fail_closed_panic_semantics(self):
        for env_var in ("CARGO_MANIFEST_DIR", "OUT_DIR"):
            self.assertIn(env_var, self.text)
        # 两处都必须经 unwrap_or_else + panic! 失败，而不是静默降级。
        self.assertIn("unwrap_or_else", self.text)
        self.assertIn("panic!", self.text)

    def test_build_rs_is_part_of_desktop_clippy_package(self):
        # desktop 生产 clippy 以 ui/src-tauri/Cargo.toml 为 manifest，
        # build.rs 属于该 package 的 custom-build target，随默认目标被 lint。
        desktop = load_yaml(DESKTOP_FRAGMENT)["jobs"]["desktop"]
        runs = "\n".join(step_runs(desktop))
        self.assertIn(DESKTOP_PRODUCTION, runs)
        self.assertIn("--manifest-path ui/src-tauri/Cargo.toml", runs)


if __name__ == "__main__":
    unittest.main()
