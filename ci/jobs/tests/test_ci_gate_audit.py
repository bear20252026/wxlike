#!/usr/bin/env python3
"""优化 5（audit 拆分）+ 优化 8（gate↔required parity / OR 条件 AST 化）测试。

本文件只放新增测试，避免在既有 ``test_ci.py`` 里堆更多用例：

* ``GateRequiredParityTest``：generated ci.yml 的 ``gate.needs`` 与
  ``policy/required-checks.json`` 的 required 双向对账（漏接 / 多接 / 拼错 /
  continue-on-error / needs 可达性），让 gate.needs 漂移在提交期失败。
* ``IfExprAstTest``：gate.py 的 GitHub Actions ``if:`` 词法+递归下降解析器，
  覆盖现有全部表达式与旧字符串启发式一致、full_tier 顶层 OR / AND 门 / 括号 /
  嵌套分支，以及无法解析时 fail-closed。
* ``AuditSplitWiringTest``：优化 5 拆分后的 audit-python / audit-rust 接线、
  步骤无遗漏、required 登记、gate.needs 与 ci-only PR 合法跳过。
"""

from __future__ import annotations

import importlib.util
import json
import sys
import unittest
from pathlib import Path
from unittest import mock

import yaml

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "ci" / "jobs"


def load_gate():
    """以独立模块名加载 build/gate.py（test_ci.py 也加载为 ``gate``，互不干扰）。"""
    spec = importlib.util.spec_from_file_location("gate_audit_under_test", JOBS / "build" / "gate.py")
    module = importlib.util.module_from_spec(spec)
    sys.modules["gate_audit_under_test"] = module
    spec.loader.exec_module(module)
    return module


def _load_generated_ci() -> dict:
    return yaml.safe_load((JOBS / "generated" / "ci.yml").read_text(encoding="utf-8"))


def _load_required() -> list[str]:
    return json.loads((JOBS / "policy" / "required-checks.json").read_text(encoding="utf-8"))["required"]


class GateRequiredParityTest(unittest.TestCase):
    """gate.needs ↔ required-checks.json 提交期 parity（优化 8①）。"""

    @classmethod
    def setUpClass(cls) -> None:
        cls.workflow = _load_generated_ci()
        cls.jobs = cls.workflow.get("jobs") or {}
        cls.required = _load_required()
        cls.gate_needs = list((cls.jobs.get("gate") or {}).get("needs") or [])

    def test_required_except_gate_subset_of_gate_needs(self):
        missing = [name for name in self.required if name != "gate" and name not in self.gate_needs]
        self.assertEqual(missing, [], f"gate.needs 漏接 required job: {missing}")

    def test_gate_needs_has_no_extra_jobs(self):
        # 多接（gate.needs 里出现非 required id）同样在提交期失败。
        required_set = set(self.required) - {"gate"}
        extra = [name for name in self.gate_needs if name not in required_set]
        self.assertEqual(extra, [], f"gate.needs 多接了非 required job: {extra}")

    def test_gate_needs_ids_exist_in_workflow(self):
        unknown = [name for name in self.gate_needs if name not in self.jobs]
        self.assertEqual(unknown, [], f"gate.needs 拼错 / 指向不存在的 job: {unknown}")

    def test_required_jobs_exist_and_have_no_continue_on_error(self):
        for name in self.required:
            self.assertIn(name, self.jobs, f"required job {name} 不在 generated ci.yml")
            job = self.jobs[name]
            self.assertNotIn(
                "continue-on-error", job, f"{name} 不允许 job 级 continue-on-error"
            )
            for index, step in enumerate(job.get("steps") or []):
                self.assertNotEqual(
                    step.get("continue-on-error"),
                    True,
                    f"{name} step[{index}] 不允许 continue-on-error",
                )

    def test_required_jobs_reachable_from_gate(self):
        """gate 沿 needs 图（直接/间接）必须可达每个 required job。"""
        reachable: set[str] = set()
        stack = ["gate"]
        while stack:
            current = stack.pop()
            if current in reachable:
                continue
            reachable.add(current)
            for need in self.jobs.get(current, {}).get("needs") or []:
                if need in self.jobs and need not in reachable:
                    stack.append(need)
        for name in self.required:
            if name == "gate":
                continue
            self.assertIn(name, reachable, f"required job {name} 不可从 gate 经 needs 到达")

    def test_required_jobs_depend_on_select_or_are_gate_needed(self):
        """每个 required job 的 needs 闭包包含 select，或直接被 gate 依赖（OR 语义）。"""
        for name in self.required:
            if name == "gate":
                continue
            closure: set[str] = set()
            stack = [name]
            while stack:
                current = stack.pop()
                if current in closure:
                    continue
                closure.add(current)
                for need in self.jobs.get(current, {}).get("needs") or []:
                    if need in self.jobs and need not in closure:
                        stack.append(need)
            self.assertTrue(
                "select" in closure or name in self.gate_needs,
                f"{name} 既不（传递）依赖 select，也不在 gate.needs 中",
            )


class IfExprAstTest(unittest.TestCase):
    """gate.py OR 条件 AST 解析器（优化 8②）。"""

    @classmethod
    def setUpClass(cls) -> None:
        cls.gate = load_gate()
        cls.workflow = _load_generated_ci()

    def test_all_live_expressions_match_legacy_string_heuristic(self):
        # 旧字符串启发式作为回归 oracle：现有全部 if 表达式的 AST 判定必须一致，
        # 保证 AST 化不改变任何既有 job 的选路行为。
        for name, job in (self.workflow.get("jobs") or {}).items():
            expr = job.get("if")
            if not isinstance(expr, str):
                continue
            legacy = "full_tier" in expr and "||" in expr and "&&" not in expr
            ast = self.gate.parse_if_expr(expr)
            self.assertEqual(
                self.gate.full_tier_is_top_level_or(ast),
                legacy,
                f"{name} 的 AST 分类与旧启发式不一致: {expr}",
            )

    def test_full_tier_in_top_level_or_left_arm(self):
        ast = self.gate.parse_if_expr("full_tier == 'true' || (a == 'true' && b == 'true')")
        self.assertTrue(self.gate.full_tier_is_top_level_or(ast))

    def test_full_tier_in_top_level_or_chain(self):
        ast = self.gate.parse_if_expr(
            "a == 'true' || b == 'true' || needs.select.outputs.full_tier == 'true'"
        )
        self.assertTrue(self.gate.full_tier_is_top_level_or(ast))

    def test_full_tier_under_and_in_or_arm_is_not_top_level_or(self):
        # #656：根虽是 OR，但 full_tier 被包在某个 OR 臂的 AND 子树里
        # （a || (b && full_tier)），它受 AND 门控，不是顶层 OR 析取项 → False。
        ast = self.gate.parse_if_expr("a == 'true' || (b == 'true' && full_tier == 'true')")
        self.assertFalse(self.gate.full_tier_is_top_level_or(ast))

    def test_full_tier_under_and_in_left_or_arm_is_not_top_level_or(self):
        ast = self.gate.parse_if_expr("(a == 'true' && full_tier == 'true') || b == 'true'")
        self.assertFalse(self.gate.full_tier_is_top_level_or(ast))

    def test_full_tier_in_nested_or_arm_flattens_to_top_level_or(self):
        # OR 结合律：嵌套 OR 臂里的 full_tier 等价于顶层 OR 析取项 → True。
        ast = self.gate.parse_if_expr("a == 'true' || (b == 'true' || full_tier == 'true')")
        self.assertTrue(self.gate.full_tier_is_top_level_or(ast))

    def test_full_tier_direct_left_arm_with_and_right_arm_is_top_level_or(self):
        # full_tier 本身是左侧直接 OR 分支，右侧 AND 不影响其顶层析取地位 → True。
        ast = self.gate.parse_if_expr("full_tier == 'true' || (a == 'true' && b == 'true')")
        self.assertTrue(self.gate.full_tier_is_top_level_or(ast))

    def test_and_gate_with_full_tier_right_arm(self):
        ast = self.gate.parse_if_expr("(a == 'true' || b == 'true') && full_tier == 'true'")
        self.assertFalse(self.gate.full_tier_is_top_level_or(ast))

    def test_root_and_with_full_tier_nested_in_inner_or_is_and_gate(self):
        # 根节点是 AND：即使 full_tier 在内层 OR 里，也不是顶层 OR 组（AND 门）。
        ast = self.gate.parse_if_expr("(full_tier == 'true' || a == 'true') && b == 'true'")
        self.assertFalse(self.gate.full_tier_is_top_level_or(ast))

    def test_nested_parens_and_gate(self):
        ast = self.gate.parse_if_expr(
            "((needs.select.outputs.a == 'true' || needs.select.outputs.b == 'true')) "
            "&& needs.select.outputs.full_tier == 'true'"
        )
        self.assertFalse(self.gate.full_tier_is_top_level_or(ast))

    def test_not_operator_parses(self):
        # `!` 一元优先级高于比较：`!a == 'true'` 解析为 `not(a == 'true')`。
        ast = self.gate.parse_if_expr("!needs.select.outputs.ci == 'true'")
        self.assertEqual(ast[0], "not")
        self.assertEqual(ast[1][0], "cmp")

    def test_function_call_parses(self):
        ast = self.gate.parse_if_expr("always()")
        self.assertEqual(ast[0], "call")
        self.assertEqual(ast[1], "always")

    def test_unknown_syntax_raises(self):
        with self.assertRaises(self.gate.IfExprParseError):
            self.gate.parse_if_expr("needs.select.outputs.rust == 'true' ||")
        with self.assertRaises(self.gate.IfExprParseError):
            self.gate.parse_if_expr("(a == 'true' && b == 'true'")
        with self.assertRaises(self.gate.IfExprParseError):
            self.gate.parse_if_expr("a == 'true' &&")

    def test_select_skips_job_fail_closed_on_unparseable_expression(self):
        # 含 select 标志但条件无法解析：不得把 observed skip 解释为路径跳过
        # （select_skips_job 返回 False → gate 判红），fail-closed 方向。
        with mock.patch.dict(self.gate.JOB_SELECT_FLAGS, {"mystery": ["rust"]}), \
                mock.patch.dict(self.gate.JOB_IF_EXPRS, {"mystery": "rust == 'true' ||"}):
            self.assertFalse(
                self.gate.select_skips_job("mystery", {"rust": "false"}),
                "无法解析的 if 表达式不得被误判为合法路径跳过",
            )

    def test_select_skips_job_uses_ast_for_mobile_or_form(self):
        # mobile-android 真实表达式为顶层 OR：mobile=false + full_tier=false 才合法跳过。
        self.assertTrue(
            self.gate.select_skips_job(
                "mobile-android", {"mobile": "false", "full_tier": "false"}
            )
        )
        self.assertFalse(
            self.gate.select_skips_job(
                "mobile-android", {"mobile": "true", "full_tier": "false"}
            )
        )
        self.assertFalse(
            self.gate.select_skips_job(
                "mobile-android", {"mobile": "false", "full_tier": "true"}
            )
        )


class AuditSplitWiringTest(unittest.TestCase):
    """优化 5：audit 拆分为 audit-python（快）+ audit-rust（重）。"""

    @classmethod
    def setUpClass(cls) -> None:
        cls.fragment = yaml.safe_load((JOBS / "audit" / "job.yml").read_text(encoding="utf-8"))
        cls.fragment_jobs = cls.fragment.get("jobs") or {}
        cls.generated = _load_generated_ci().get("jobs") or {}
        cls.required = _load_required()
        cls.gate = load_gate()

    def test_two_jobs_exist_with_expected_conditions(self):
        self.assertIn("audit-python", self.fragment_jobs)
        self.assertIn("audit-rust", self.fragment_jobs)
        self.assertNotIn("audit", self.fragment_jobs, "旧单 audit job 必须已删除")
        self.assertEqual(
            self.fragment_jobs["audit-python"]["if"],
            "needs.select.outputs.rust == 'true' || needs.select.outputs.ci == 'true'",
        )
        self.assertEqual(
            self.fragment_jobs["audit-rust"]["if"],
            "needs.select.outputs.rust == 'true'",
        )
        self.assertEqual(self.fragment_jobs["audit-python"]["needs"], ["select"])
        self.assertEqual(self.fragment_jobs["audit-rust"]["needs"], ["select"])

    def test_generated_and_required_carry_both(self):
        for name in ("audit-python", "audit-rust"):
            self.assertIn(name, self.generated, f"generated ci.yml 缺少 {name}")
            self.assertIn(name, self.required, f"required-checks.json 缺少 {name}")
        self.assertNotIn("audit", self.required)

    def test_gate_needs_both_and_not_old_audit(self):
        gate_needs = self.fragment_jobs["gate"]["needs"]
        self.assertIn("audit-python", gate_needs)
        self.assertIn("audit-rust", gate_needs)
        self.assertNotIn("audit", gate_needs)

    def test_no_continue_on_error_in_either_job(self):
        for name in ("audit-python", "audit-rust"):
            job = self.fragment_jobs[name]
            self.assertNotIn("continue-on-error", job)
            for index, step in enumerate(job.get("steps") or []):
                self.assertNotEqual(
                    step.get("continue-on-error"), True, f"{name} step[{index}] 违规"
                )

    def test_every_original_audit_check_still_runs(self):
        # 原单 audit job 的每一条关键命令必须在两个新 job 之一中保留（无遗漏、无跳过）。
        all_run = "\n".join(
            step.get("run", "")
            for name in ("audit-python", "audit-rust")
            for step in self.fragment_jobs[name].get("steps") or []
        )
        for needle in (
            "quality-gate.py --diff --slack 5",
            "check_domain_sql.py",
            "typos",
            "cargo deny check advisories bans sources",
            "cargo metadata --locked --format-version 1",
            "dep_graph_guard.py",
            "guard_scope_guard.py",
            "progress_snapshot.py --check",
            "cargo audit",
            "check_pins.py --pins-only",
            "check_integration_requests.py",
            "compose.py --check --check-live",
            "discover -s ci/jobs/tests",
            "discover -s scripts/tests",
            "check-native-shell.py",
        ):
            self.assertIn(needle, all_run, f"audit 拆分后遗漏步骤命令: {needle}")

    def test_security_artifacts_wired_into_pr_audit_jobs(self):
        """#656：provenance/sbom 进 audit-python（纯 Python），tests/security --locked 进 audit-rust。

        security.yml 按设计不监听 pull_request（见 test_ci.py 的
        SecurityWorkflowCoverageTest），因此 PR 快车道必须在 ci.yml 的 audit 作业里以
        最小步骤覆盖这三项；片段、compose 生成物、live .github/workflows 三处必须一致。
        不得用 continue-on-error 吞错，也不得把 cargo 步骤放进无工具链的 audit-python。
        """

        def run_script(job_name: str, jobs: dict) -> str:
            return "\n".join(
                step.get("run", "") for step in jobs[job_name].get("steps") or []
            )

        py_fragment = run_script("audit-python", self.fragment_jobs)
        rust_fragment = run_script("audit-rust", self.fragment_jobs)
        py_generated = run_script("audit-python", self.generated)
        rust_generated = run_script("audit-rust", self.generated)

        # 纯 Python 快守卫：provenance 指纹 + SBOM 漂移；job 级 PYTHONPATH 指向仓库内工具包。
        for script in (py_fragment, py_generated):
            self.assertIn("sourceaudit provenance check --root .", script)
            self.assertIn("sourceaudit sbom check --root .", script)
            self.assertIn("python3 scripts/adr28_async_db_guard.py", script)
            self.assertIn("python3 scripts/wallet_layering_guard.py", script)
        self.assertEqual(
            self.fragment_jobs["audit-python"].get("env", {}).get("PYTHONPATH"),
            "tools/source-audit",
        )
        self.assertEqual(
            self.generated["audit-python"].get("env", {}).get("PYTHONPATH"),
            "tools/source-audit",
        )

        # 独立安全回归 workspace 的 --locked 测试只能落在有 Rust 工具链的 audit-rust。
        security_test = "cargo test --locked --manifest-path tests/security/Cargo.toml"
        for script in (rust_fragment, rust_generated):
            self.assertIn(security_test, script)
        self.assertNotIn(security_test, py_fragment)
        self.assertNotIn(security_test, py_generated)

        # PR 实际触发的 live workflow 也必须携带这三项（compose --check-live 之外的显式锚点）。
        live_ci = (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        self.assertIn("sourceaudit provenance check --root .", live_ci)
        self.assertIn("sourceaudit sbom check --root .", live_ci)
        self.assertIn("python3 scripts/adr28_async_db_guard.py", live_ci)
        self.assertIn("python3 scripts/wallet_layering_guard.py", live_ci)
        self.assertIn(security_test, live_ci)

    def test_python_job_has_no_rust_toolchain_and_rust_job_has_it(self):
        python_dump = yaml.safe_dump(self.fragment_jobs["audit-python"])
        self.assertNotIn("rustup", python_dump)
        self.assertNotIn("taiki-e/install-action", python_dump)
        self.assertNotIn("cargo ", python_dump)
        rust_dump = yaml.safe_dump(self.fragment_jobs["audit-rust"])
        self.assertIn("rustup toolchain install", rust_dump)
        self.assertIn("taiki-e/install-action", rust_dump)
        self.assertIn("typos-cli,cargo-deny,cargo-audit", rust_dump)

    def test_ci_only_pr_audit_rust_is_legal_path_skip(self):
        # ci-only PR（rust=false, ci=true）：audit-rust 条件为假，gate 必须判为合法
        # 路径跳过（绿）；audit-python 条件为真，不得判为跳过。
        self.assertTrue(
            self.gate.select_skips_job("audit-rust", {"rust": "false", "ci": "true"}),
            "ci-only PR 上 audit-rust 应被 gate 判为合法路径跳过",
        )
        self.assertFalse(
            self.gate.select_skips_job("audit-python", {"rust": "false", "ci": "true"}),
            "ci-only PR 上 audit-python 应运行",
        )

    def test_rust_pr_runs_both_audit_jobs(self):
        self.assertFalse(
            self.gate.select_skips_job("audit-rust", {"rust": "true", "ci": "false"})
        )
        self.assertFalse(
            self.gate.select_skips_job("audit-python", {"rust": "true", "ci": "false"})
        )

    def test_docs_only_pr_skips_both_audit_jobs(self):
        self.assertTrue(
            self.gate.select_skips_job("audit-python", {"rust": "false", "ci": "false"})
        )
        self.assertTrue(
            self.gate.select_skips_job("audit-rust", {"rust": "false", "ci": "false"})
        )


if __name__ == "__main__":
    unittest.main()
