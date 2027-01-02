#!/usr/bin/env python3
"""Unit tests for the CI control plane (no network, no Docker)."""

from __future__ import annotations

import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import unittest
import zipfile
import yaml
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "ci" / "jobs"


def load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


def load_optional(name: str, path: Path):
    return load(name, path) if path.is_file() else None


select_targets = load("select_targets", JOBS / "build" / "select_targets.py")
workspace_impact = load("workspace_impact", JOBS / "build" / "workspace_impact.py")
gate = load("gate", JOBS / "build" / "gate.py")
check_pins = load("check_pins", JOBS / "audit" / "check_pins.py")
device = load_optional("check_device_evidence", JOBS / "mobile" / "check_device_evidence.py")
apk_gate = load_optional("check_apk", JOBS / "mobile" / "check_apk.py")
ipa_gate = load_optional("check_ipa", JOBS / "mobile" / "check_ipa.py")
docs_only = load("is_docs_only", JOBS / "build" / "is_docs_only.py")


class PathSelectionTest(unittest.TestCase):
    def setUp(self):
        self.policy = json.loads((JOBS / "policy" / "paths.json").read_text(encoding="utf-8"))

    def test_docs_only_selects_nothing(self):
        # design/** 已取消忽略（#656），这里用仍在 ignore 的 docs 与 LICENSE 夹具。
        result = select_targets.classify(["docs/guide.md", "LICENSE"], self.policy)
        self.assertFalse(result["full"])
        self.assertFalse(any(result["targets"].values()))

    def test_ci_metadata_does_not_force_the_full_matrix(self):
        # CI policy/tests and workflow edits must run CI checks, not every
        # Rust/UI/platform job. This is the regression that made every
        # docs+test batch pay for Windows and macOS.
        for path in (
            "ci/jobs/build/select_targets.py",
            "ci/jobs/tests/test_ci.py",
            ".github/workflows/security.yml",
        ):
            result = select_targets.classify([path], self.policy)
            self.assertFalse(result["full"], path)
            self.assertEqual(
                [name for name, on in result["targets"].items() if on],
                ["ci"],
                path,
            )

    def test_pr_tier_defaults_to_coarse_full_when_stats_unknown(self):
        # 默认 fail-safe：不传 changed_lines（未知/旧调用方）时 PR 保持 coarse
        # full（full_tier=true，platforms=ubuntu+windows）；只有显式小改动统计
        # 才由 apply_tier 收窄为 quick 快车道。
        tier, platforms = select_targets.tier_for("pull_request")
        self.assertEqual(tier, "full")
        self.assertEqual(platforms, ["ubuntu-latest", "windows-latest"])
        result = select_targets.apply_tier(
            select_targets.classify(["crates/features/media/src/lib.rs"], self.policy),
            "pull_request",
        )
        self.assertEqual(result["tier"], "full")
        self.assertEqual(str(result["tier"] == "full").lower(), "true")
        self.assertEqual(result["platforms"], ["ubuntu-latest", "windows-latest"])
        self.assertFalse(result["small_change"])
        # 显式 None 与未知统计同义：回落 full，不能误走快车道。
        explicit_none = select_targets.apply_tier(
            select_targets.classify(["crates/features/media/src/lib.rs"], self.policy),
            "pull_request",
            changed_lines=None,
        )
        self.assertEqual(explicit_none["tier"], "full")
        self.assertEqual(explicit_none["platforms"], ["ubuntu-latest", "windows-latest"])
        self.assertFalse(explicit_none["small_change"])

    def test_main_push_is_quick_but_release_is_full(self):
        tier, platforms = select_targets.tier_for("push")
        self.assertEqual(tier, "quick")
        self.assertEqual(platforms, ["ubuntu-latest"])
        for event in ("workflow_dispatch", "workflow_call", None):
            tier, platforms = select_targets.tier_for(event)
            self.assertEqual(tier, "full")
            self.assertEqual(
                platforms,
                ["ubuntu-latest", "windows-latest", "macos-latest"],
            )

    def test_full_trigger_upgrades_pr_to_full_tier_even_for_one_line(self):
        # full-matrix trigger 与行数无关：即使只有 1 行改动也升级完整三平台。
        result = select_targets.classify(["Cargo.lock"], self.policy)
        result = select_targets.apply_tier(result, "pull_request", changed_lines=1)
        self.assertEqual(result["tier"], "full")
        self.assertEqual(str(result["tier"] == "full").lower(), "true")
        self.assertFalse(result["small_change"])
        self.assertEqual(
            result["platforms"],
            ["ubuntu-latest", "windows-latest", "macos-latest"],
        )
        # 未分类路径同样不是快车道。
        unknown = select_targets.apply_tier(
            select_targets.classify(["mystery/new.bin"], self.policy),
            "pull_request",
            changed_lines=1,
        )
        self.assertEqual(unknown["tier"], "full")
        self.assertEqual(
            unknown["platforms"],
            ["ubuntu-latest", "windows-latest", "macos-latest"],
        )
        self.assertFalse(unknown["small_change"])

    def test_leaf_change_pr_small_uses_quick_fast_lane(self):
        result = select_targets.classify(
            ["crates/features/media/src/lib.rs"], self.policy
        )
        result = select_targets.apply_tier(result, "pull_request", changed_lines=120)
        # 小改动快车道：quick / full_tier=false / ubuntu 单平台 / 仅 changed packages。
        self.assertEqual(result["tier"], "quick")
        self.assertEqual(str(result["tier"] == "full").lower(), "false")
        self.assertEqual(result["platforms"], ["ubuntu-latest"])
        self.assertTrue(result["small_change"])
        self.assertEqual(result["changed_lines"], 120)
        # A3：packages 是反向依赖闭包——media 被 server 依赖，server 一并进入。
        # #684 3B-2f：platform/net/admin 集成测试经 dev-dep 复用 server 关系挂载；
        # selector 有意把 dev 边纳入反向图，闭包经 server 反向扩展到这些测试
        # crate，再经其正常反向依赖扩散到 push/rtc/sqlstore，并经 platform 的测试 dev 边
        # 扩大到 identity（与下方 net/wire 闭包同口径）。
        self.assertEqual(
            result["packages"],
            [
                "crates/admin/Cargo.toml",
                "crates/features/identity/Cargo.toml",
                "crates/features/media/Cargo.toml",
                
                "crates/net/Cargo.toml",
                "crates/platform/Cargo.toml",
                "crates/push/Cargo.toml",
                "crates/rtc/Cargo.toml",
                "crates/sqlstore/Cargo.toml",
                "crates/video/Cargo.toml",
                "server/Cargo.toml",
            ],
        )
        self.assertFalse(result["full"])
        self.assertFalse(result["workspace_full"])

    def test_small_change_threshold_is_strictly_below_5000_lines(self):
        # 4999 行（added+deleted 合计）走快车道；5000 行及以上回落完整矩阵。
        files = ["crates/features/media/src/lib.rs"]
        for lines, expected in ((0, "quick"), (4999, "quick"), (5000, "full"), (5001, "full")):
            result = select_targets.classify(files, self.policy)
            result = select_targets.apply_tier(
                result, "pull_request", changed_lines=lines
            )
            self.assertEqual(result["tier"], expected, lines)
            self.assertEqual(result["small_change"], expected == "quick", lines)
            self.assertEqual(
                result["platforms"],
                ["ubuntu-latest"] if expected == "quick" else ["ubuntu-latest", "windows-latest"],
                lines,
            )

    def test_small_change_has_no_file_count_limit(self):
        # 追加要求：以行数为准，≤8 文件限制不再存在；多文件小行数仍走快车道。
        files = [f"crates/features/media/src/file_{i}.rs" for i in range(12)]
        result = select_targets.classify(files, self.policy)
        self.assertEqual(len(result["files"]), 12)
        result = select_targets.apply_tier(result, "pull_request", changed_lines=200)
        self.assertEqual(result["tier"], "quick")
        self.assertEqual(result["platforms"], ["ubuntu-latest"])
        self.assertTrue(result["small_change"])
        # A3：12 个 media 源文件仍映射到 media 包，闭包追加反向依赖 server；
        # #684 3B-2f 后 dev 测试边使闭包同样扩展到 platform/net/admin/push/rtc/sqlstore/identity。
        self.assertEqual(
            result["packages"],
            [
                "crates/admin/Cargo.toml",
                "crates/features/identity/Cargo.toml",
                "crates/features/media/Cargo.toml",
                
                "crates/net/Cargo.toml",
                "crates/platform/Cargo.toml",
                "crates/push/Cargo.toml",
                "crates/rtc/Cargo.toml",
                "crates/sqlstore/Cargo.toml",
                "crates/video/Cargo.toml",
                "server/Cargo.toml",
            ],
        )

    def test_quick_fast_lane_does_not_apply_to_push_or_dispatch(self):
        # 快车道仅 pull_request；push 沿用自身 quick，dispatch/call 始终 full 三平台。
        result = select_targets.apply_tier(
            select_targets.classify(["crates/features/media/src/lib.rs"], self.policy),
            "push",
            changed_lines=10,
        )
        self.assertEqual(result["tier"], "quick")
        self.assertEqual(result["platforms"], ["ubuntu-latest"])
        self.assertFalse(result["small_change"])
        for event in ("workflow_dispatch", "workflow_call", None):
            result = select_targets.apply_tier(
                select_targets.classify(["crates/features/media/src/lib.rs"], self.policy),
                event,
                changed_lines=10,
            )
            self.assertEqual(result["tier"], "full", event)
            self.assertEqual(result["small_change"], False, event)
            self.assertEqual(
                result["platforms"],
                ["ubuntu-latest", "windows-latest", "macos-latest"],
                event,
            )

    def test_docs_only_small_change_uses_quick_with_no_targets(self):
        # docs-only / ignored 小改动：tier quick、无目标；gate 也无需 deep 作业。
        # design/** 已取消忽略（#656），第二组改用仍被忽略的 README.md + LICENSE。
        for files in (["docs/guide.md"], ["README.md", "LICENSE"]):
            result = select_targets.classify(files, self.policy)
            result = select_targets.apply_tier(result, "pull_request", changed_lines=20)
            self.assertEqual(result["tier"], "quick", files)
            self.assertEqual(result["platforms"], ["ubuntu-latest"], files)
            self.assertTrue(result["small_change"], files)
            self.assertFalse(any(result["targets"].values()), files)

    def test_cli_pull_request_small_diff_emits_quick_fast_lane_outputs(self):
        # 端到端：真实 git base...head diff → diff_numstat → apply_tier → GITHUB_OUTPUT
        # 只写既有键；小改动 full_tier=false、platforms=["ubuntu-latest"]、packages 单包。
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            env = dict(os.environ)
            env.update({"GIT_AUTHOR_NAME": "ci", "GIT_AUTHOR_EMAIL": "ci@example.com",
                        "GIT_COMMITTER_NAME": "ci", "GIT_COMMITTER_EMAIL": "ci@example.com"})
            def git(*args: str) -> str:
                proc = subprocess.run(
                    ["git", "-C", str(repo), *args], capture_output=True, text=True, env=env
                )
                self.assertEqual(proc.returncode, 0, proc.stderr)
                return proc.stdout.strip()
            git("init", "-q")
            # A3：select 会解析 workspace 反向依赖图；夹具必须提供根 workspace
            # 清单，否则图解析失败会 fail-safe 升级 full（该用例断言 quick 快车道）。
            (repo / "Cargo.toml").write_text(
                '[workspace]\nresolver = "2"\nmembers = ["crates/features/media"]\n',
                encoding="utf-8",
            )
            (repo / "crates" / "features" / "media" / "src").mkdir(parents=True)
            (repo / "crates" / "features" / "media" / "Cargo.toml").write_text(
                '[package]\nname = "wxlike-media"\nversion = "0.1.0"\n', encoding="utf-8"
            )
            (repo / "crates" / "features" / "media" / "src" / "lib.rs").write_text(
                "pub fn v() -> i32 { 1 }\n", encoding="utf-8"
            )
            git("add", ".")
            git("commit", "-q", "-m", "base")
            base = git("rev-parse", "HEAD")
            (repo / "crates" / "features" / "media" / "src" / "lib.rs").write_text(
                "pub fn v() -> i32 { 2 }\n", encoding="utf-8"
            )
            git("add", ".")
            git("commit", "-q", "-m", "small")
            head = git("rev-parse", "HEAD")
            out = repo / "github-output.txt"
            rc = select_targets.main(
                [
                    "--root", str(repo), "--base", base, "--head", head,
                    "--event-name", "pull_request", "--github-output", str(out),
                ]
            )
            self.assertEqual(rc, 0)
            outputs = dict(
                line.split("=", 1) for line in out.read_text(encoding="utf-8").splitlines() if line
            )
            self.assertEqual(
                set(outputs),
                {"rust", "contract", "ui", "mobile", "desktop", "ci", "full",
                 "full_tier", "platforms", "packages", "workspace_full", "reason"},
            )
            self.assertEqual(outputs["rust"], "true")
            self.assertEqual(outputs["full"], "false")
            self.assertEqual(outputs["full_tier"], "false")
            self.assertEqual(outputs["workspace_full"], "false")
            self.assertEqual(outputs["platforms"], '["ubuntu-latest"]')
            self.assertEqual(outputs["packages"], '["crates/features/media/Cargo.toml"]')

            # 对照：同样 1 行改动但命中 full-matrix trigger（contracts/**）→ full 三平台。
            (repo / "contracts" / "proto").mkdir(parents=True)
            (repo / "contracts" / "proto" / "seed.csv").write_text("a,b\n", encoding="utf-8")
            git("add", ".")
            git("commit", "-q", "-m", "contract")
            contract_head = git("rev-parse", "HEAD")
            out2 = repo / "github-output-2.txt"
            rc = select_targets.main(
                [
                    "--root", str(repo), "--base", head, "--head", contract_head,
                    "--event-name", "pull_request", "--github-output", str(out2),
                ]
            )
            self.assertEqual(rc, 0)
            outputs2 = dict(
                line.split("=", 1) for line in out2.read_text(encoding="utf-8").splitlines() if line
            )
            self.assertEqual(outputs2["full_tier"], "true")
            self.assertEqual(
                outputs2["platforms"],
                '["ubuntu-latest", "windows-latest", "macos-latest"]',
            )

    def test_diff_numstat_counts_added_plus_deleted_and_rejects_binary(self):
        # 真实临时 git 仓库：文本 3 增 1 删 = 4 行；二进制 numstat 为 "-" → None。
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            env = dict(os.environ)
            env.update({"GIT_AUTHOR_NAME": "ci", "GIT_AUTHOR_EMAIL": "ci@example.com",
                        "GIT_COMMITTER_NAME": "ci", "GIT_COMMITTER_EMAIL": "ci@example.com"})
            def git(*args: str) -> str:
                proc = subprocess.run(
                    ["git", "-C", str(repo), *args], capture_output=True, text=True, env=env
                )
                self.assertEqual(proc.returncode, 0, proc.stderr)
                return proc.stdout.strip()
            git("init", "-q")
            (repo / "a.txt").write_text("one\n", encoding="utf-8")
            git("add", "a.txt")
            git("commit", "-q", "-m", "base")
            base = git("rev-parse", "HEAD")
            # 改 1 行（1 删）+ 新增 3 行 = added+deleted 4+1 = 5。
            (repo / "a.txt").write_text("ONE\ntwo\nthree\nfour\n", encoding="utf-8")
            git("add", "a.txt")
            git("commit", "-q", "-m", "text")
            head = git("rev-parse", "HEAD")
            self.assertEqual(select_targets.diff_numstat(repo, base, head), 5)
            (repo / "blob.bin").write_bytes(b"\x00\x01\x02\xff")
            git("add", "blob.bin")
            git("commit", "-q", "-m", "binary")
            binary_head = git("rev-parse", "HEAD")
            self.assertIsNone(select_targets.diff_numstat(repo, head, binary_head))
            # 不存在的 revision：git 失败 → None（未知 → full），不抛异常。
            self.assertIsNone(select_targets.diff_numstat(repo, "nope", head))

    def test_contract_change_forces_full_matrix(self):
        result = select_targets.classify(["contracts/proto/seed.csv"], self.policy)
        self.assertTrue(result["full"])
        self.assertTrue(all(result["targets"].values()))

    def test_unknown_path_forces_full_matrix(self):
        result = select_targets.classify(["mystery/new.bin"], self.policy)
        self.assertTrue(result["full"])

    def test_mobile_shell_change_selects_mobile_only(self):
        # apps/mobile-android/**、apps/mobile-ios/** 归 mobile 目标（2026-12-19）：
        # 此前未分类会强制全矩阵；现在小改动走快车道且只跑 mobile-android/-ios。
        for path in (
            "apps/mobile-android/app/build.gradle.kts",
            "apps/mobile-ios/project.yml",
        ):
            result = select_targets.classify([path], self.policy)
            self.assertFalse(result["full"], path)
            self.assertEqual(
                [name for name, on in result["targets"].items() if on],
                ["mobile"],
                path,
            )
        # crates/ffi/** 同时落在 rust（crates/**）与 mobile 目标下。
        ffi = select_targets.classify(["crates/ffi/src/lib.rs"], self.policy)
        self.assertFalse(ffi["full"])
        self.assertTrue(ffi["targets"]["mobile"])
        self.assertTrue(ffi["targets"]["rust"])

    def test_server_change_selects_rust_only(self):
        result = select_targets.classify(["server/src/main.rs"], self.policy)
        self.assertFalse(result["full"])
        self.assertTrue(result["targets"]["rust"])
        self.assertFalse(result["targets"]["ui"])
        # #684 3B-2f：platform/net/admin 测试经 dev-dep 依赖 server，server 的
        # 反向闭包（含 dev 边）扩展到这些 crate 及其正常反向依赖 push/rtc/sqlstore/identity；
        # targets 仍只选 rust（不触发 ui）。
        # B1A：media 不再依赖 wxlike-sqlstore，故不再经 sqlstore 边进入 server 反向闭包。
        self.assertEqual(
            result["packages"],
            [
                "crates/admin/Cargo.toml",
                "crates/features/identity/Cargo.toml",
                "crates/net/Cargo.toml",
                "crates/platform/Cargo.toml",
                "crates/push/Cargo.toml",
                "crates/rtc/Cargo.toml",
                "crates/sqlstore/Cargo.toml",
                "crates/video/Cargo.toml",
                "server/Cargo.toml",
            ],
        )
        self.assertFalse(result["workspace_full"])

    def test_leaf_crate_change_includes_reverse_dependency_closure(self):
        # A3：quick 档 packages 不再只含直接改动包，而是「直接包 + 所有传递
        # 反向依赖者」闭包。media 被 server 依赖，故 server/Cargo.toml 进入。
        # #684 3B-2f 后 platform/net/admin 测试经 dev-dep 复用 server 关系挂载，
        # dev 边被 selector 纳入，闭包经 server 反向扩展到这些测试 crate 及
        # 其正常反向依赖 push/rtc/sqlstore/identity（与 net/wire 闭包同口径）。
        result = select_targets.classify(
            ["crates/features/media/src/lib.rs"], self.policy
        )
        self.assertFalse(result["full"])
        self.assertEqual(
            result["packages"],
            [
                "crates/admin/Cargo.toml",
                "crates/features/identity/Cargo.toml",
                "crates/features/media/Cargo.toml",
                
                "crates/net/Cargo.toml",
                "crates/platform/Cargo.toml",
                "crates/push/Cargo.toml",
                "crates/rtc/Cargo.toml",
                "crates/sqlstore/Cargo.toml",
                "crates/video/Cargo.toml",
                "server/Cargo.toml",
            ],
        )
        self.assertFalse(result["workspace_full"])
        # server 作为顶层二进制，其反向依赖者来自测试 dev-dep（platform/net/admin）
        # 及它们的正常反向依赖（push/rtc/sqlstore/identity）；闭包不再只有 server 自己。
        # B1A：media 不再依赖 wxlike-sqlstore，故不再经 sqlstore 边进入 server 反向闭包。
        server = select_targets.classify(["server/src/main.rs"], self.policy)
        self.assertEqual(
            server["packages"],
            [
                "crates/admin/Cargo.toml",
                "crates/features/identity/Cargo.toml",
                "crates/net/Cargo.toml",
                "crates/platform/Cargo.toml",
                "crates/push/Cargo.toml",
                "crates/rtc/Cargo.toml",
                "crates/sqlstore/Cargo.toml",
                "crates/video/Cargo.toml",
                "server/Cargo.toml",
            ],
        )

    def test_workspace_manifest_forces_workspace_tests(self):
        result = select_targets.classify(["Cargo.lock"], self.policy)
        self.assertTrue(result["full"])
        self.assertTrue(result["workspace_full"])

    def test_audit_third_party_design_paths_no_longer_ignored(self):
        """#656：source-audit / third_party / design 不再被静默忽略。

        ``security/**`` 与 ``tests/security/**`` 早在 A2 移出 ignore 并进入
        full_matrix_triggers；本次把 ``tools/source-audit/**``、``third_party/**``、
        ``design/**`` 也移出 ignore。它们不匹配任何显式 target，按 select_targets
        的 fail-safe 语义成为“未分类路径”并升级 full 矩阵（保守，不静默跳过）。
        source-audit 工具本身仍由无过滤的 security workflow
        （SecurityWorkflowCoverageTest）覆盖。
        """
        for glob in ("tools/source-audit/**", "third_party/**", "design/**"):
            self.assertNotIn(glob, self.policy["ignore"], glob)
        for path in (
            "tools/source-audit/sourceaudit/release.py",
            "third_party/reviews/registry.json",
            "design/ui-v2/a.png",
        ):
            result = select_targets.classify([path], self.policy)
            self.assertTrue(result["full"], path)
            self.assertIn("unclassified", result["reason"], path)
        # 全局 **/*.md 仍保留：design 下的 Markdown 不随 design/** 一起被取消忽略。
        md_result = select_targets.classify(["design/ui-v2/README.md"], self.policy)
        self.assertFalse(md_result["full"])

    def test_integration_requests_select_ci_only(self):
        result = select_targets.classify(["integration-requests/G17/G17-05.yaml"], self.policy)
        self.assertFalse(result["full"])
        self.assertEqual([name for name, on in result["targets"].items() if on], ["ci"])

    def test_git_hooks_select_ci_only(self):
        # .githooks is CI metadata; without this rule the new pre-push hook is
        # "unclassified", which forces a full workspace test on its own PR.
        result = select_targets.classify([".githooks/pre-push"], self.policy)
        self.assertFalse(result["full"])
        self.assertFalse(result["workspace_full"])
        self.assertEqual([name for name, on in result["targets"].items() if on], ["ci"])

    def test_composition_seed_selects_contract_only(self):
        result = select_targets.classify(["composition/entries.json"], self.policy)
        self.assertFalse(result["full"])
        self.assertEqual([name for name, on in result["targets"].items() if on], ["contract"])

    def test_data_import_forces_full_matrix(self):
        """The importer changes the cutover tool, so it must run against PG."""
        result = select_targets.classify(["composition/data-import/wximport/pg.py"], self.policy)
        self.assertTrue(result["full"])
        self.assertTrue(all(result["targets"].values()))

    def test_codegen_still_forces_full_matrix(self):
        """tools/codegen emits contract baselines - deliberately left unclassified."""
        self.assertTrue(select_targets.classify(["tools/codegen/main.rs"], self.policy)["full"])


class WorkspaceImpactTest(unittest.TestCase):
    def setUp(self):
        self.policy = json.loads((JOBS / "policy" / "paths.json").read_text(encoding="utf-8"))

    def test_members_only_manifest_change_is_local(self):
        old = '[workspace]\nresolver = "2"\nmembers = ["crates/a"]\n'
        new = '[workspace]\nresolver = "2"\nmembers = ["crates/a", "crates/b"]\n'
        self.assertTrue(workspace_impact.only_workspace_members_changed(old, new))

    def test_removing_workspace_member_is_not_local(self):
        old = '[workspace]\nresolver = "2"\nmembers = ["crates/a", "crates/b"]\n'
        new = '[workspace]\nresolver = "2"\nmembers = ["crates/a"]\n'
        self.assertFalse(workspace_impact.only_workspace_members_changed(old, new))

    def test_workspace_dependency_change_is_not_local(self):
        old = '[workspace]\nmembers = ["crates/a"]\n[workspace.dependencies]\nserde = "1"\n'
        new = '[workspace]\nmembers = ["crates/a"]\n[workspace.dependencies]\nserde = "2"\n'
        self.assertFalse(workspace_impact.only_workspace_members_changed(old, new))

    def test_local_lock_package_is_local(self):
        old = 'version = 4\n\n[[package]]\nname = "wxlike-a"\nversion = "0.1.0"\n'
        new = (
            'version = 4\n\n[[package]]\nname = "wxlike-a"\nversion = "0.1.0"\n\n'
            '[[package]]\nname = "wxlike-b"\nversion = "0.1.0"\n'
            'dependencies = ["wxlike-a"]\n'
        )
        self.assertTrue(workspace_impact.only_local_lock_packages_changed(old, new))

    def test_removing_local_lock_package_is_not_local(self):
        old = (
            'version = 4\n\n[[package]]\nname = "wxlike-a"\nversion = "0.1.0"\n\n'
            '[[package]]\nname = "wxlike-b"\nversion = "0.1.0"\n'
        )
        new = 'version = 4\n\n[[package]]\nname = "wxlike-a"\nversion = "0.1.0"\n'
        self.assertFalse(workspace_impact.only_local_lock_packages_changed(old, new))

    def test_registry_lock_change_is_not_local(self):
        old = (
            'version = 4\n\n[[package]]\nname = "serde"\nversion = "1.0.0"\n'
            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
            'checksum = "aaaa"\n'
        )
        new = old.replace('checksum = "aaaa"', 'checksum = "bbbb"')
        self.assertFalse(workspace_impact.only_local_lock_packages_changed(old, new))

    def test_local_workspace_change_pr_small_uses_quick_tier(self):
        result = select_targets.classify(
            [
                "Cargo.toml",
                "Cargo.lock",
                "crates/net/Cargo.toml",
                "crates/wire/Cargo.toml",
                "crates/wire/src/lib.rs",
            ],
            self.policy,
            {"Cargo.toml": False, "Cargo.lock": False},
        )
        result = select_targets.apply_tier(result, "pull_request", changed_lines=64)
        self.assertFalse(result["full"])
        self.assertFalse(result["workspace_full"])
        # local workspace-only（仅增本地成员/path 包，full=False、workspace_full=False）
        # 且小行数 → 走快车道 quick（ubuntu 单平台、仅 changed packages）。
        self.assertEqual(result["tier"], "quick")
        self.assertEqual(result["platforms"], ["ubuntu-latest"])
        self.assertTrue(result["small_change"])
        # A3：net/wire 的反向依赖闭包（含 dev-dependencies 边）一并进入 packages；
        # 本地 workspace-only 判定与 quick 档位不受闭包展开影响。
        # #685 后 wxlike-wire 成为 wasm 可用叶子 crate，core 与 client-web 都改为
        # 正向依赖 wire，因此 wire 的反向闭包经 core 传递扩展到 features/* 等包。
        self.assertEqual(
            result["packages"],
            [
                "crates/admin/Cargo.toml",
                "crates/client-native/Cargo.toml",
                "crates/client-web/Cargo.toml",
                "crates/core/Cargo.toml",
                "crates/features/commerce/Cargo.toml",
                "crates/features/identity/Cargo.toml",
                "crates/features/media/Cargo.toml",
                
                "crates/features/relations/Cargo.toml",
                "crates/features/security/Cargo.toml",
                "crates/ffi/Cargo.toml",
                "crates/ledger/Cargo.toml",
                "crates/message/Cargo.toml",
                "crates/net/Cargo.toml",
                "crates/platform/Cargo.toml",
                "crates/push/Cargo.toml",
                "crates/rtc/Cargo.toml",
                "crates/search/Cargo.toml",
                "crates/sqlstore/Cargo.toml",
                "crates/transport-client/Cargo.toml",
                "crates/video/Cargo.toml",
                "crates/wire/Cargo.toml",
                "server/Cargo.toml",
            ],
        )
        self.assertEqual(result["reason"], "local workspace-only change")

    def test_external_dependency_change_keeps_full(self):
        result = select_targets.classify(
            ["Cargo.lock"],
            self.policy,
            {"Cargo.lock": True},
        )
        result = select_targets.apply_tier(result, "pull_request", changed_lines=1)
        self.assertTrue(result["full"])
        self.assertEqual(result["tier"], "full")
        self.assertFalse(result["small_change"])
        self.assertEqual(
            result["platforms"],
            ["ubuntu-latest", "windows-latest", "macos-latest"],
        )


class DocsOnlyClassifierTest(unittest.TestCase):
    def test_pure_documentation_is_docs_only(self):
        for files in (
            ["docs/guide.md"],
            ["README.md", "docs/a.md", "design/ui-v2/a.png"],
        ):
            self.assertTrue(docs_only.docs_only(files), files)

    def test_empty_or_mixed_change_is_not_docs_only(self):
        for files in (
            [],
            ["docs/a.md", "crates/core/src/lib.rs"],
            ["security/advisory-policy/advisories.json"],
            ["tools/source-audit/sourceaudit/release.py"],
            ["tests/security/tests/authorization.rs"],
            ["third_party/reviews/registry.json"],
        ):
            self.assertFalse(docs_only.docs_only(files), files)


class SecurityWorkflowCoverageTest(unittest.TestCase):
    """Security runs on the daily schedule, explicit manual dispatch and release call.

    The heavy static/regression jobs are deliberately off the PR fast lane (no
    pull_request/push trigger); the release workflow calls this workflow through
    ``workflow_call`` so the security gate still blocks publication. A daily
    ``schedule`` (UTC 18:00 = Beijing 02:00, off the release window) keeps the
    offline/online scans and long fuzz running without a human. No workflow-level
    path filter is allowed here: a skipped required context would leave release
    waiting.
    """

    @classmethod
    def setUpClass(cls):
        cls.workflow = yaml.safe_load(
            (ROOT / ".github" / "workflows" / "security.yml").read_text(encoding="utf-8")
        )

    def test_security_runs_on_release_and_manual_dispatch_not_pr(self):
        on = self.workflow.get("on", self.workflow.get(True))
        for event in ("workflow_call", "workflow_dispatch"):
            self.assertIn(event, on, f"security.yml no longer triggers on {event}")
            node = on[event]
            if isinstance(node, dict):
                self.assertNotIn("paths", node, f"security.yml {event} gained a paths filter")
        # 每日定时扫描必须存在，cron 固定 UTC 18:00（= 北京次日 02:00，避开发版窗口）。
        self.assertIn("schedule", on, "security.yml must run on a daily schedule")
        schedule = on["schedule"]
        crons = [item.get("cron") for item in schedule] if isinstance(schedule, list) else []
        self.assertIn("0 18 * * *", crons, "security.yml schedule cron must be 0 18 * * *")
        self.assertNotIn("pull_request", on)
        self.assertNotIn("push", on)

    def test_schedule_path_has_safe_inputs_and_real_scan_jobs(self):
        """Schedule events carry no ``inputs`` context: no job may error on a
        missing input or silently skip the core scans. ``release_review``
        defaults to false on both dispatch and call; ``online`` runs on
        schedule; the blocking release-review stays dispatch-only; gate stays
        fail-closed on the real scan results."""
        on = self.workflow.get("on", self.workflow.get(True))
        for event in ("workflow_dispatch", "workflow_call"):
            node = on[event]
            inputs = node.get("inputs", {}) if isinstance(node, dict) else {}
            release_review = inputs.get("release_review")
            self.assertIsNotNone(release_review, f"{event} must declare release_review input")
            self.assertIs(release_review.get("default"), False, f"{event} release_review must default to false")
        jobs = self.workflow["jobs"]
        online_if = jobs["online"]["if"]
        self.assertIn("schedule", online_if)
        self.assertIn("workflow_dispatch", online_if)
        release_if = jobs["release-review"]["if"]
        self.assertIn("workflow_dispatch", release_if)
        self.assertIn("inputs.release_review", release_if)
        self.assertNotIn("schedule", release_if, "blocking release review must never run on schedule")
        # gate needs the real scan jobs; the script treats any non-success result
        # (including skipped) as failure, so "all skipped => gate green" is impossible.
        self.assertEqual(jobs["gate"]["needs"], ["classify", "static", "regression"])
        gate_script = "\n".join(step.get("run", "") for step in jobs["gate"]["steps"])
        self.assertIn('!= "success"', gate_script)

    def test_docs_only_gate_still_reports(self):
        jobs = self.workflow["jobs"]
        self.assertIn("classify", jobs)
        classify = jobs["classify"]
        script = "\n".join(step.get("run", "") for step in classify["steps"])
        self.assertIn("is_docs_only.py", script)
        for name in ("static", "regression"):
            self.assertIn("classify", jobs[name]["needs"])
            self.assertIn("docs_only", jobs[name]["if"])
        self.assertIn("classify", jobs["gate"]["needs"])
        gate_script = "\n".join(step.get("run", "") for step in jobs["gate"]["steps"])
        self.assertIn("DOCS_ONLY", gate_script)

    def test_ignored_globs_are_still_executed(self):
        steps = self.workflow["jobs"]["static"]["steps"] + self.workflow["jobs"]["regression"]["steps"]
        script = "\n".join(step.get("run", "") for step in steps)
        for needle in ("tools/source-audit/tests", "sourceaudit authz check", "sourceaudit advisories check"):
            self.assertIn(needle, script)
        self.assertIn("tests/security/Cargo.toml", script)


class CiWorkflowTriggerTest(unittest.TestCase):
    """The PR already validated the tree; merging must not rerun it."""

    @classmethod
    def setUpClass(cls):
        cls.workflow = yaml.safe_load(
            (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        )

    def test_main_merge_does_not_rerun_pr_validation(self):
        on = self.workflow.get("on", self.workflow.get(True))
        # A1：pull_request/workflow_dispatch/workflow_call 保留；新增每日一次
        # schedule 全矩阵巡检兜底 main，但 push 仍绝不触发（合并后不重复跑）。
        for event in ("pull_request", "workflow_dispatch", "workflow_call", "schedule"):
            self.assertIn(event, on)
        self.assertNotIn("push", on, "ci.yml must not rerun on the post-merge tree")
        # schedule 必须是每日一次的 UTC 低峰 cron（17 18 * * * = 北京 02:17）。
        schedule = on["schedule"]
        crons = [item.get("cron") for item in schedule] if isinstance(schedule, list) else []
        self.assertEqual(crons, ["17 18 * * *"])
        # pull_request 显式 types 与 GitHub 默认一致，覆盖 required gate 场景。
        pr = on["pull_request"]
        if isinstance(pr, dict):
            self.assertEqual(pr.get("types"), ["opened", "synchronize", "reopened"])


class PrCoarseWorkflowFieldRegressionTest(unittest.TestCase):
    """粗粒度 PR 方案只改 select_targets.py，不得依赖 workflow 新字段。

    本机 token 无 ``workflow`` scope，``.github/workflows/**`` 推不上去；PR 门禁靠
    既有 ``full_tier`` 输出复用基线 workflow 的 ``if``。本测试解析 live workflow
    的 job ``if``，断言引用的 select 输出都在基线输出集合内，且不含 ``pr_tier`` /
    ``desktop_matrix`` 这类“必须改 workflow 才能消费”的新标志，防止以后有人悄悄
    往 workflow 加字段却没在 select_targets 输出（那样分支同样推不上去）。
    """

    BASELINE_SELECT_OUTPUTS = {
        "rust",
        "contract",
        "ui",
        "mobile",
        "desktop",
        "ci",
        "full",
        "full_tier",
        "platforms",
        "packages",
        "workspace_full",
        "reason",
    }

    @classmethod
    def setUpClass(cls):
        cls.workflow = yaml.safe_load(
            (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        )

    def test_live_workflow_ifs_only_reference_existing_select_outputs(self):
        referenced = set()
        for job in self.workflow.get("jobs", {}).values():
            expr = job.get("if")
            if isinstance(expr, str):
                referenced.update(re.findall(r"needs\.select\.outputs\.(\w+)", expr))
        self.assertTrue(referenced, "baseline ci.yml should reference select outputs")
        extra = referenced - self.BASELINE_SELECT_OUTPUTS
        self.assertFalse(
            extra,
            f"workflow if references outputs select_targets does not emit: {sorted(extra)}",
        )
        self.assertNotIn("pr_tier", referenced)
        self.assertNotIn("desktop_matrix", referenced)

    def test_pr_coarse_path_emits_only_existing_outputs(self):
        policy = json.loads((JOBS / "policy" / "paths.json").read_text(encoding="utf-8"))
        tier, platforms = select_targets.tier_for("pull_request")
        self.assertEqual(tier, "full")
        self.assertEqual(platforms, ["ubuntu-latest", "windows-latest"])
        result = select_targets.apply_tier(
            select_targets.classify(["crates/features/media/src/lib.rs"], policy),
            "pull_request",
        )
        self.assertEqual(result["tier"], "full")
        self.assertEqual(str(result["tier"] == "full").lower(), "true")
        # 粗粒度方案不产生精细方案（pr_tier + 动态 desktop_matrix）才有的新输出。
        self.assertNotIn("pr_tier", result)
        self.assertNotIn("desktop_matrix", result)
        # 小改动快车道同样只复用既有 full_tier/platforms 输出，不新增 workflow 字段。
        quick = select_targets.apply_tier(
            select_targets.classify(["crates/features/media/src/lib.rs"], policy),
            "pull_request",
            changed_lines=100,
        )
        self.assertEqual(quick["tier"], "quick")
        self.assertEqual(str(quick["tier"] == "full").lower(), "false")
        self.assertEqual(quick["platforms"], ["ubuntu-latest"])
        self.assertNotIn("pr_tier", quick)
        self.assertNotIn("desktop_matrix", quick)


class AuditWorkflowCoverageTest(unittest.TestCase):
    """Cargo audit is manual/release only, never a per-PR or scheduled tax."""

    @classmethod
    def setUpClass(cls):
        cls.workflow = yaml.safe_load(
            (ROOT / ".github" / "workflows" / "audit.yml").read_text(encoding="utf-8")
        )
        cls.release = yaml.safe_load(
            (ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")
        )

    def test_audit_is_not_pr_or_schedule_triggered_but_is_callable(self):
        on = self.workflow.get("on", self.workflow.get(True))
        self.assertIn("workflow_call", on)
        self.assertIn("workflow_dispatch", on)
        self.assertNotIn("schedule", on, "audit.yml must not run on a timer")
        self.assertNotIn("pull_request", on)
        self.assertNotIn("push", on)

    def test_release_blocks_on_audit_gate(self):
        jobs = self.release["jobs"]
        self.assertIn("audit-gate", jobs)
        self.assertIn("audit-gate", jobs["release"]["needs"])


class GateTest(unittest.TestCase):
    def needs(self, results: dict[str, str]) -> dict:
        required = json.loads((JOBS / "policy" / "required-checks.json").read_text(encoding="utf-8"))["required"]
        return {name: {"result": results.get(name, "success")} for name in required if name != "gate"}

    def run_gate(self, needs: dict, select: dict | None = None) -> subprocess.CompletedProcess:
        env = dict(os.environ, NEEDS_JSON=json.dumps(needs), SELECT_JSON=json.dumps(select or {}))
        env.pop("GITHUB_STEP_SUMMARY", None)
        return subprocess.run([sys.executable, str(JOBS / "build" / "gate.py")], env=env, capture_output=True, text=True)

    def test_all_success_passes(self):
        self.assertEqual(self.run_gate(self.needs({})).returncode, 0)

    def test_path_selected_skips_pass(self):
        # ui 跳过且 select.ui=false → 路径跳过，绿。
        # P2-8：原 flutter 退役台账样例随 flutter 作业删除（台账已清空），此处只保留
        # 仍覆盖存活行为的 ui 路径跳过断言；未放宽任何断言。
        result = self.run_gate(self.needs({"ui": "skipped"}), select={"ui": "false"})
        self.assertEqual(result.returncode, 0, result.stderr)

    # P2-8：原 test_ledgered_retirement_skip_passes 已删除——其主语 android 作业已随
    # apps/mobile 归档而删除，disabled-jobs.json 台账条目同步移除，「声明退役跳过」
    # 这一行为在本仓库已无存活作业可测。

    def test_unexplained_skip_blocks(self):
        # desktop 跳过：既不在台账，select.desktop 又非 false → 未解释跳过，红。
        result = self.run_gate(self.needs({"desktop": "skipped"}), select={"desktop": "true"})
        self.assertEqual(result.returncode, 1)
        self.assertIn("unexplained skips", result.stderr)

    def test_multi_flag_job_path_skip_passes(self):
        # web-v2 受 ui 驱动、desktop-package 受 desktop||ui 驱动：
        # 两者都 false 时是合法路径跳过（曾误判为未解释，回归覆盖）。
        result = self.run_gate(
            self.needs({"web-v2": "skipped", "desktop-package": "skipped"}),
            select={"ui": "false", "desktop": "false"},
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_multi_flag_job_runs_when_any_flag_true(self):
        # desktop-package 受 desktop||ui：ui=true 时本应运行，跳过即未解释 → 红。
        result = self.run_gate(
            self.needs({"desktop-package": "skipped"}),
            select={"ui": "true", "desktop": "false", "full_tier": "true"},
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("unexplained skips", result.stderr)

    def test_docs_only_skips_all_code_jobs_but_gate_passes(self):
        # The required `gate` context must stay green when every code job is
        # path-skipped; otherwise a docs-only PR waits forever at "Expected".
        # 2026-12-19：mobile-android / mobile-ios 已有 job 级 if（mobile || full_tier），
        # docs-only PR 上两者皆 false → 合法路径跳过（不再恒跑整条 Gradle/Kotlin 构建）。
        result = self.run_gate(
            self.needs(
                {name: "skipped" for name in self.needs({}) if name != "select"}
            ),
            select={"full_tier": "false", "mobile": "false"},
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_mobile_android_skipped_while_mobile_selected_is_unexplained(self):
        # select.mobile=true（crates/ffi/** 或 apps/mobile-*/** 改动）时，即使
        # full_tier=false（快车道），mobile-android 的 OR 条件仍为真，必须运行；
        # 被跳过即未解释 → gate 红。
        result = self.run_gate(
            self.needs({"mobile-android": "skipped"}),
            select={"mobile": "true", "full_tier": "false"},
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("unexplained skips", result.stderr)

    def test_mobile_android_skipped_on_full_tier_is_unexplained(self):
        # full_tier=true 的大改动必须运行 mobile-android（if 的 OR 另一臂）；跳过 → 红。
        result = self.run_gate(
            self.needs({"mobile-android": "skipped"}),
            select={"mobile": "false", "full_tier": "true"},
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("unexplained skips", result.stderr)

    def test_mobile_android_skipped_when_neither_flag_is_true_passes(self):
        # mobile=false 且 full_tier=false（docs-only / 纯 CI 元数据）→ 合法路径跳过。
        result = self.run_gate(
            self.needs({"mobile-android": "skipped"}),
            select={"mobile": "false", "full_tier": "false"},
        )
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_deep_job_skipped_on_quick_tier_passes(self):
        # PR 快层不跑镜像/E2E/打包：路径标志为 true，但 full_tier=false。
        # gate 必须把 full_tier 当 AND 门，而不是误报“未解释跳过”。
        result = self.run_gate(
            self.needs({"image": "skipped", "e2e": "skipped", "desktop-package": "skipped"}),
            select={
                "rust": "true",
                "ci": "true",
                "ui": "true",
                "desktop": "true",
                "full_tier": "false",
            },
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("path-selected skips", result.stdout)

    def test_quick_pr_deep_jobs_skipped_are_path_selected(self):
        # 小改动快车道 PR：select 输出 full_tier=false、rust=true、ui/desktop=true
        # （例如小改 ui 文件），所有深作业因 full_tier AND 门跳过；gate 必须判绿，
        # 且 fmt/clippy/test/contract/audit/unwrap/pg-integration 仍为 success。
        deep = {
            "native": "skipped",
            "doc": "skipped",
            "wasm": "skipped",
            "wasm-browser": "skipped",
            "pg-migration": "skipped",
            "coverage": "skipped",
            "image": "skipped",
            "ingest-image": "skipped",
            "e2e": "skipped",
            "performance": "skipped",
            "desktop": "skipped",
            "desktop-package": "skipped",
        }
        result = self.run_gate(
            self.needs(deep),
            select={
                "rust": "true",
                "ci": "true",
                "ui": "true",
                "desktop": "true",
                "contract": "false",
                "full_tier": "false",
                "platforms": '["ubuntu-latest"]',
                "packages": '["crates/features/media/Cargo.toml"]',
            },
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("path-selected skips", result.stdout)
        required = set(
            json.loads((JOBS / "policy" / "required-checks.json").read_text(encoding="utf-8"))["required"]
        )
        for name in deep:
            if name in required:
                self.assertIn(name, result.stdout)

    def test_quick_pr_deep_job_unexpectedly_running_skip_still_red_when_tier_full(self):
        # 对照：full_tier=true 时 e2e/native 等应跑；若 skipped（runner 取消/
        # 依赖失败）必须红，不能被快车道逻辑放宽。
        result = self.run_gate(
            self.needs({"e2e": "skipped", "native": "skipped"}),
            select={
                "rust": "true",
                "ci": "true",
                "full_tier": "true",
                "platforms": '["ubuntu-latest", "windows-latest"]',
            },
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("unexplained skips", result.stderr)

    def test_deep_job_skipped_on_full_tier_is_unexplained(self):
        result = self.run_gate(
            self.needs({"image": "skipped"}),
            select={"rust": "true", "ci": "true", "full_tier": "true"},
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("unexplained skips", result.stderr)

    def test_deep_job_skipped_on_pr_full_tier_without_domain_is_path_selected(self):
        # 粗粒度 PR：full_tier=true 但 desktop/ui 域标志为 false（如 rust-only /
        # ci-only PR）。desktop/desktop-package/web-v2 的 workflow if 因域 AND
        # 不满足而 skip，gate 必须判为路径跳过（绿），不能把 full_tier=true 误当成
        # “所有 job 都该跑”。
        result = self.run_gate(
            self.needs(
                {"desktop": "skipped", "desktop-package": "skipped", "web-v2": "skipped"}
            ),
            select={
                "rust": "true",
                "ci": "true",
                "ui": "false",
                "desktop": "false",
                "full_tier": "true",
            },
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("path-selected skips", result.stdout)

    def test_e2e_skipped_on_pr_full_tier_with_rust_is_unexplained(self):
        # 对照：e2e 条件是 (rust || ci) && full_tier；rust=true + full_tier=true
        # 时本应运行，若被 skip（runner 取消 / 依赖失败）必须红，不能被粗粒度放行。
        result = self.run_gate(
            self.needs({"e2e": "skipped"}),
            select={"rust": "true", "ci": "true", "full_tier": "true"},
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("unexplained skips", result.stderr)

    def test_failure_blocks(self):
        result = self.run_gate(self.needs({"test": "failure"}))
        self.assertEqual(result.returncode, 1)
        self.assertIn("not green", result.stderr)

    def test_abandoned_matrix_leg_blocks(self):
        # 矩阵里有一条被取消时 needs 给的是 `abandoned`，不是 failure/cancelled。
        # 2026-10-26 native (macos-latest) 就是这样让 gate 判绿的。
        result = self.run_gate(self.needs({"native": "abandoned"}))
        self.assertEqual(result.returncode, 1)
        self.assertIn("abandoned", result.stderr)

    def test_missing_required_job_blocks(self):
        needs = self.needs({})
        # 优化 5：原 audit 已拆为 audit-python / audit-rust；移除其一即应被 gate 拦截。
        needs.pop("audit-python")
        self.assertEqual(self.run_gate(needs).returncode, 1)

    def test_unwrap_contract_only_skip_is_not_path_selected(self):
        # R3 回归：unwrap 真实条件 rust||contract。rust=false、contract=true 时
        # 作业本应运行；若此时被跳过（如依赖失败），不是路径跳过 → 必须红。
        # 旧手工表漏了 contract，会把这种跳过静默放行（fail-open）。
        result = self.run_gate(
            self.needs({"unwrap": "skipped"}),
            select={"rust": "false", "contract": "true"},
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("unexplained skips", result.stderr)

    def test_unwrap_both_false_skip_is_path_selected(self):
        # rust 与 contract 都 false → unwrap 合法路径跳过，绿。
        result = self.run_gate(
            self.needs({"unwrap": "skipped"}),
            select={"rust": "false", "contract": "false"},
        )
        self.assertEqual(result.returncode, 0, result.stderr)


class GateMappingParityTest(unittest.TestCase):
    """R3：gate 的选路映射必须与生成工作流的真实 if 条件同源。

    手工镜像两次漂移（web-v2/desktop-package、unwrap）。gate 现在从
    generated/ci.yml 自动提取；本测试同时对账**兜底表**——兜底也不许漂移。
    """

    def _real_flags(self) -> dict[str, set[str]]:
        workflow = yaml.safe_load((JOBS / "generated" / "ci.yml").read_text(encoding="utf-8"))
        real = {}
        for name, job in workflow["jobs"].items():
            expr = job.get("if")
            if isinstance(expr, str):
                found = set(re.findall(r"needs\.select\.outputs\.(\w+)", expr))
                if found:
                    real[name] = found
        return real

    def test_dynamic_mapping_matches_workflow(self):
        real = self._real_flags()
        dynamic = {k: set(v) for k, v in gate.job_select_flags().items()}
        for name, flags in real.items():
            self.assertEqual(dynamic.get(name), flags, f"动态映射与 {name} 真实条件不同源")

    def test_fallback_table_matches_workflow(self):
        real = self._real_flags()
        fallback = {k: set(v) for k, v in gate._FALLBACK_SELECT_FLAGS.items()}
        for name, flags in real.items():
            self.assertEqual(fallback.get(name), flags, f"兜底表与 {name} 真实条件漂移")


class RetirementLedgerTest(unittest.TestCase):
    """if:false 作业必须在 disabled-jobs.json 登记（check_pins 静态强制）。"""

    def _workflow(self, tmp: Path, jobs: dict) -> Path:
        path = tmp / "ci.yml"
        path.write_text(yaml.safe_dump({"permissions": {"contents": "read"}, "jobs": jobs}), encoding="utf-8")
        return path

    def _required(self) -> dict:
        return json.loads((JOBS / "policy" / "required-checks.json").read_text(encoding="utf-8"))

    def test_static_false_helper(self):
        self.assertTrue(check_pins._is_static_false(False))
        self.assertTrue(check_pins._is_static_false("false"))
        self.assertTrue(check_pins._is_static_false("${{ false }}"))
        self.assertFalse(check_pins._is_static_false("needs.select.outputs.mobile == 'true'"))
        self.assertFalse(check_pins._is_static_false(None))

    def test_unledgered_disabled_job_is_violation(self):
        with tempfile.TemporaryDirectory() as tmp:
            # 用一个不在台账里的作业名，if:false → 必须判红。
            path = self._workflow(Path(tmp), {"bogus-retired": {"runs-on": "ubuntu-latest", "if": False, "steps": []}})
            problems = check_pins.check_workflow(path, {}, self._required())
            self.assertTrue(any("disabled-jobs.json" in p for p in problems), problems)

    # P2-8：原 test_ledgered_disabled_job_passes 已删除——它用合成的 flutter if:false
    # 作业验证「台账登记即豁免」，但 flutter 作业与台账条目均已删除，守卫对象不复存在。
    # 反向守卫 test_unledgered_disabled_job_is_violation 与真实产物对账
    # test_composed_workflows_have_no_unledgered_disabled_jobs 继续保留。

    def test_composed_workflows_have_no_unledgered_disabled_jobs(self):
        # 真实产物：ci.yml 与 release.yml 的所有 if:false 作业都已登记。
        pins = json.loads((JOBS / "policy" / "action-pins.json").read_text(encoding="utf-8")).get("actions", {})
        required = self._required()
        for name in ("ci.yml", "release.yml"):
            problems = check_pins.check_workflow(JOBS / "generated" / name, pins, required)
            self.assertFalse(any("disabled-jobs.json" in p for p in problems), (name, problems))


@unittest.skipUnless(device is not None, "G16-03 assets not in this branch")
class DeviceEvidenceTest(unittest.TestCase):
    def test_accepts_complete_evidence_and_rejects_placeholder(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "push.png").write_bytes(b"png")
            matrix = {
                "devices": [{"id": "dev1", "platform": "android", "model": "Pixel", "os_version": "14"}],
                "features": ["push"],
            }
            evidence = {
                "schema_version": 1,
                "build": {"git_sha": "a" * 40, "version": "1.0.0+1", "artifact_sha256": "b" * 64},
                "devices": [
                    {
                        "id": "dev1",
                        "platform": "android",
                        "model": "Pixel",
                        "os_version": "14",
                        "results": [
                            {
                                "feature": "push",
                                "status": "pass",
                                "evidence": "push.png",
                                "observed_at": "2026-10-24T10:00:00Z",
                            }
                        ],
                    }
                ],
            }
            matrix_path = root / "matrix.json"
            evidence_path = root / "evidence.json"
            matrix_path.write_text(json.dumps(matrix), encoding="utf-8")
            evidence_path.write_text(json.dumps(evidence), encoding="utf-8")
            argv = ["--evidence", str(evidence_path), "--matrix", str(matrix_path)]
            self.assertEqual(device.main(argv), 0)

            evidence["devices"][0]["results"][0]["status"] = "fail"
            evidence_path.write_text(json.dumps(evidence), encoding="utf-8")
            self.assertEqual(device.main(argv), 1)

            evidence["devices"][0]["results"][0]["status"] = "pass"
            evidence["devices"][0]["model"] = "TBD"
            evidence_path.write_text(json.dumps(evidence), encoding="utf-8")
            self.assertEqual(device.main(argv), 1)


@unittest.skipUnless((JOBS / "desktop" / "make_update_manifest.py").is_file(), "G16-02 assets not in this branch")
class ManifestMergeTest(unittest.TestCase):
    def test_merge_requires_signatures(self):
        script = JOBS / "desktop" / "make_update_manifest.py"
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "linux.json").write_text(
                json.dumps(
                    {
                        "version": "1.0.0",
                        "pub_date": "2026-10-24T00:00:00Z",
                        "platforms": {"linux-x86_64": {"url": "https://x/a", "size": 1, "sha256": "a" * 64}},
                        "artifacts": [],
                    }
                ),
                encoding="utf-8",
            )
            out = root / "merged.json"
            unsigned = subprocess.run(
                [sys.executable, str(script), "--merge", str(root / "linux.json"), "--require-signature", "--output", str(out)],
                capture_output=True,
                text=True,
            )
            self.assertNotEqual(unsigned.returncode, 0)

            data = json.loads((root / "linux.json").read_text(encoding="utf-8"))
            data["platforms"]["linux-x86_64"]["signature"] = "sig"
            (root / "linux.json").write_text(json.dumps(data), encoding="utf-8")
            signed = subprocess.run(
                [sys.executable, str(script), "--merge", str(root / "linux.json"), "--require-signature", "--output", str(out)],
                capture_output=True,
                text=True,
            )
            self.assertEqual(signed.returncode, 0, signed.stderr)
            self.assertIn("linux-x86_64", json.loads(out.read_text(encoding="utf-8"))["platforms"])


class ReleaseGateScopeTest(unittest.TestCase):
    """支付回调缺口已于 2026-11-17 关闭（第四轮审计 N7，真实进程取证）。

    原 2026-11-05 所有者裁决"只有支付重放缺口阻塞发布"已随缺口关闭而失效：
    现在没有任何 open 且 blocks_release 的缺口。关闭不等于抹掉登记——
    PAYMENT-CALLBACK-REPLAY 仍以 closed 状态留在台账里，证据可追溯。
    """

    def test_no_open_release_blocking_gap(self):
        data = json.loads((JOBS / "policy" / "known-gaps.json").read_text(encoding="utf-8"))
        blocking = [g["id"] for g in data["gaps"] if g.get("status") == "open" and g.get("blocks_release")]
        self.assertEqual(blocking, [], "支付回调缺口关闭后不应再有 open 的发布阻塞缺口")

    def test_payment_callback_gap_closed_with_evidence(self):
        data = json.loads((JOBS / "policy" / "known-gaps.json").read_text(encoding="utf-8"))
        gap = next(g for g in data["gaps"] if g["id"] == "PAYMENT-CALLBACK-REPLAY")
        self.assertEqual(gap["status"], "closed")
        self.assertFalse(gap["blocks_release"])
        self.assertIn("commerce_mount", gap["evidence"])

    def test_downgraded_gaps_are_still_tracked(self):
        """Flipping blocks_release/status must not erase the gap registry."""
        data = json.loads((JOBS / "policy" / "known-gaps.json").read_text(encoding="utf-8"))
        for gap in data["gaps"]:
            self.assertIn(gap["status"], ("open", "closed"), gap["id"])
            self.assertTrue(gap.get("owner"), gap["id"])
            self.assertTrue(gap.get("task"), gap["id"])
            self.assertTrue(gap.get("evidence"), gap["id"])

    def _fixtures(self, root: Path) -> list[str]:
        (root / "sbom.spdx.json").write_text('{"spdxVersion": "SPDX-2.3"}', encoding="utf-8")
        (root / "desktop.json").write_text(
            json.dumps(
                {
                    "version": "1.0.0",
                    "platforms": {
                        name: {
                            "url": f"https://x/{name}",
                            "sha256": "c" * 64,
                            "size": 1024,
                            "signature": "sig",
                        }
                        for name in ("linux-x86_64", "windows-x86_64", "darwin-aarch64")
                    },
                }
            ),
            encoding="utf-8",
        )
        for name in ("android-release.json", "ios-release.json"):
            (root / name).write_text(json.dumps({"sha256": "a" * 64, "artifact": name}), encoding="utf-8")
        (root / "gaps.json").write_text(
            json.dumps({"total": 7, "open_blocking": [], "gaps": []}), encoding="utf-8"
        )
        return [
            "--version", "1.0.0",
            "--commit", "0" * 40,
            "--image", "ghcr.io/x/server",
            "--image-digest", "sha256:" + "b" * 64,
            "--sbom", str(root / "sbom.spdx.json"),
            "--desktop-manifest", str(root / "desktop.json"),
            "--android-evidence", str(root / "android-release.json"),
            "--ios-evidence", str(root / "ios-release.json"),
            "--gaps-json", str(root / "gaps.json"),
            "--ci-run-id", "12345",
            "--published",
        ]

    def _run(self, args: list[str]) -> subprocess.CompletedProcess:
        script = JOBS / "release" / "make_release_manifest.py"
        return subprocess.run([sys.executable, str(script), *args], capture_output=True, text=True)

    def test_clean_gate_no_longer_demands_device_evidence(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = self._run([*self._fixtures(Path(tmp)), "--require-clean", "--output", str(Path(tmp) / "out.json")])
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            payload = json.loads((Path(tmp) / "out.json").read_text(encoding="utf-8"))
            self.assertEqual(payload["problems"], [])
            self.assertTrue(payload["published"])

    def test_open_payment_gap_still_blocks_publication(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = self._fixtures(root)
            gaps = json.loads((root / "gaps.json").read_text(encoding="utf-8"))
            gaps["open_blocking"] = [{"id": "PAYMENT-CALLBACK-REPLAY"}]
            (root / "gaps.json").write_text(json.dumps(gaps), encoding="utf-8")
            result = self._run([*args, "--require-clean", "--output", str(root / "out.json")])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("PAYMENT-CALLBACK-REPLAY", result.stdout)

    def test_device_evidence_can_still_be_demanded(self):
        with tempfile.TemporaryDirectory() as tmp:
            result = self._run(
                [*self._fixtures(Path(tmp)), "--require-clean", "--require-device-evidence",
                 "--output", str(Path(tmp) / "out.json")]
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("real-device evidence is missing", result.stdout)

    def test_retired_mobile_targets_do_not_block_desktop_publication(self):
        # R1/P2-8：Flutter 移动发布作业（android-release/ios-release）已删除并归档，
        # mobile-support.json 仍为 unsupported → 缺移动端证据不得阻塞桌面+服务端发布
        # （此前 --require-clean 无条件必填，真实发布必失败）。
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = self._fixtures(root)
            # 去掉移动端证据参数。
            stripped = []
            skip_next = False
            for a in args:
                if skip_next:
                    skip_next = False
                    continue
                if a in ("--android-evidence", "--ios-evidence"):
                    skip_next = True
                    continue
                stripped.append(a)
            result = self._run([*stripped, "--require-clean", "--output", str(root / "out.json")])
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            payload = json.loads((root / "out.json").read_text(encoding="utf-8"))
            self.assertTrue(payload["published"])
            # P2-8：retired_targets 现由 disabled-jobs.json 台账派生；Flutter 作业与台账
            # 条目均已删除，故退役集合为空。桌面发布不依赖它，上面的 rc=0/published 断言
            # 继续守卫存活行为（缺移动证据不阻塞）。

    def test_retired_target_evidence_still_validated_when_present(self):
        # 退役豁免的是"缺席必填"，不是校验本身：给了 debug-key 证据照样红。
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = self._fixtures(root)
            (root / "android-release.json").write_text(json.dumps({"debug_key": True}), encoding="utf-8")
            result = self._run([*args, "--require-clean", "--output", str(root / "out.json")])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("debug-key", result.stdout)

    # P2-8：原 test_ledger_lists_exactly_the_retired_release_jobs 已删除——它断言
    # disabled-jobs.json 的 release.yml 条目恰为 android-release/ios-release；这两个作业
    # 与台账条目已随 Flutter 归档整体删除，守卫对象不复存在。台账「只减不增」，
    # check_pins 与 test_composed_workflows_have_no_unledgered_disabled_jobs 继续守台账一致性。

    def test_manifest_binds_each_supported_artifact_to_tests_and_signature(self):
        # M-45：supported_targets 才是可发布的真相；每个条目都要有
        # 内容哈希、签名指纹和产生它的 CI run，而不是只有一句 "signed"。
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            result = self._run([*self._fixtures(root), "--require-clean", "--output", str(root / "out.json")])
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            payload = json.loads((root / "out.json").read_text(encoding="utf-8"))

            self.assertEqual(payload["schema_version"], 2)
            self.assertEqual(
                payload["supported_targets"],
                ["darwin-aarch64", "linux-x86_64", "windows-x86_64"],
            )
            self.assertNotIn("android", payload["supported_targets"])
            self.assertNotIn("ios", payload["supported_targets"])
            records = {item["target"]: item for item in payload["artifact_evidence"]}
            self.assertEqual(set(records), set(payload["supported_targets"]))
            for target, record in records.items():
                self.assertEqual(record["kind"], "desktop", target)
                self.assertRegex(record["artifact"]["sha256"], r"^[0-9a-f]{64}$")
                self.assertEqual(record["signature"]["kind"], "minisign")
                self.assertTrue(record["signature"]["present"])
                self.assertRegex(record["signature"]["sha256"], r"^[0-9a-f]{64}$")
                self.assertEqual(record["test_evidence"]["ci_run_id"], "12345")
                self.assertEqual(record["test_evidence"]["commit"], "0" * 40)
                self.assertEqual(
                    record["test_evidence"]["required_checks"], ["ci-gate", "security-gate"]
                )

    def test_manifest_rejects_a_publish_without_a_ci_run_id(self):
        # 只写 artifact sha 不够：没有产生/测试它的 CI run 就没有证据链。
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = self._fixtures(root)
            stripped = []
            skip_next = False
            for item in args:
                if skip_next:
                    skip_next = False
                    continue
                if item == "--ci-run-id":
                    skip_next = True
                    continue
                stripped.append(item)
            # 显式清空：CI 自身有 GITHUB_RUN_ID，省略参数会落回环境默认值。
            result = self._run(
                [*stripped, "--ci-run-id", "", "--require-clean", "--output", str(root / "out.json")]
            )
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("test evidence is missing", result.stdout)

    def test_unsigned_or_unhashed_desktop_platform_is_not_supported(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = self._fixtures(root)
            desktop = json.loads((root / "desktop.json").read_text(encoding="utf-8"))
            desktop["platforms"]["linux-x86_64"].pop("signature")
            desktop["platforms"]["linux-x86_64"].pop("sha256")
            (root / "desktop.json").write_text(json.dumps(desktop), encoding="utf-8")
            result = self._run([*args, "--require-clean", "--output", str(root / "out.json")])
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("linux-x86_64 is unsigned", result.stdout)
            payload = json.loads((root / "out.json").read_text(encoding="utf-8"))
            self.assertNotIn("linux-x86_64", payload["supported_targets"])

    def test_supported_mobile_needs_a_pinned_signer_certificate(self):
        # 把“支持 Android”显式写进策略后，只有 artifact hash 的证据仍然不够：
        # 必须带签名证书 SHA-256，否则 supported_targets 里不能出现它。
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            policy = root / "mobile-support.json"
            policy.write_text(
                json.dumps({"supported": True, "release_targets": ["android"]}),
                encoding="utf-8",
            )
            ledger = json.loads((JOBS / "policy" / "disabled-jobs.json").read_text(encoding="utf-8"))
            ledger["disabled"] = [entry for entry in ledger["disabled"] if entry["job"] != "android-release"]
            ledger_path = root / "disabled-jobs.json"
            ledger_path.write_text(json.dumps(ledger), encoding="utf-8")
            args = self._fixtures(root)
            no_cert = self._run(
                [*args, "--mobile-support", str(policy), "--disabled-jobs", str(ledger_path),
                 "--require-clean", "--output", str(root / "out.json")]
            )
            self.assertNotEqual(no_cert.returncode, 0)
            self.assertIn("no signer-certificate SHA-256", no_cert.stdout)

            evidence = json.loads((root / "android-release.json").read_text(encoding="utf-8"))
            evidence["signer_sha256"] = "d" * 64
            (root / "android-release.json").write_text(json.dumps(evidence), encoding="utf-8")
            with_cert = self._run(
                [*args, "--mobile-support", str(policy), "--disabled-jobs", str(ledger_path),
                 "--require-clean", "--output", str(root / "out.json")]
            )
            self.assertEqual(with_cert.returncode, 0, with_cert.stdout + with_cert.stderr)
            payload = json.loads((root / "out.json").read_text(encoding="utf-8"))
            self.assertIn("android", payload["supported_targets"])
            android = next(item for item in payload["artifact_evidence"] if item["target"] == "android")
            self.assertEqual(android["kind"], "android-apk")
            self.assertEqual(android["signature"]["fingerprint_sha256"], "d" * 64)

    def test_ipa_parser_reads_team_and_certificate_fingerprint(self):
        if ipa_gate is None:
            self.skipTest("check_ipa.py absent")
        details = (
            "Authority=Apple Distribution: Wxlike Ltd (ABCDE12345)\n"
            "Authority=Apple Worldwide Developer Relations Certification Authority\n"
            "TeamIdentifier=ABCDE12345\n"
        )
        self.assertEqual(ipa_gate.parse_team_id(details), "ABCDE12345")
        self.assertEqual(
            ipa_gate.parse_cert_fingerprint(
                "SHA256 Fingerprint=AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:"
                "AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99\n"
            ),
            "aabbccddeeff00112233445566778899aabbccddeeff00112233445566778899",
        )


class ContractStructureTest(unittest.TestCase):
    def test_seed_and_contracts_parse(self):
        result = subprocess.run(
            [sys.executable, str(JOBS / "contract" / "check_contracts.py")],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("seed rows=331", result.stdout)


class ComposeTest(unittest.TestCase):
    def test_composed_workflows_are_current_and_policy_clean(self):
        result = subprocess.run(
            [sys.executable, str(JOBS / "compose.py"), "--check"],
            cwd=ROOT,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


@unittest.skipUnless((ROOT / "deploy" / "production" / "check-log-redaction.py").is_file(), "G16-05 assets not in this branch")
class RedactionTest(unittest.TestCase):
    def test_self_test(self):
        result = subprocess.run(
            [sys.executable, str(ROOT / "deploy" / "production" / "check-log-redaction.py"), "--self-test"],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


@unittest.skipUnless(apk_gate is not None, "check_apk.py not in this branch")
class NativeLibGateTest(unittest.TestCase):
    """#292：release 产物里少一个 libwxlike_ffi.so 就必须判红（**能红**才算门禁）。

    这些用例不依赖 Android SDK：打包面在 aapt/apksigner 之前跑，所以门禁在
    任何机器上都是同一条判据。
    """

    ABI_DIRS = ["lib/arm64-v8a", "lib/armeabi-v7a", "lib/x86_64"]

    def zip_artifact(self, path: Path, prefixes: list[str], *, ffi: list[str] | None = None, bundle: bool = False) -> Path:
        """Write a >1MB archive shaped like a Flutter APK/AAB.

        `prefixes` 是能跑的 ABI 目录；`ffi` 决定其中哪几个真的打进了
        `libwxlike_ffi.so`（默认全打）。AAB 把它们嵌在 `base/` 下。
        """
        with_ffi = set(prefixes if ffi is None else ffi)
        with zipfile.ZipFile(path, "w", zipfile.ZIP_STORED) as archive:
            for prefix in prefixes:
                head = f"base/{prefix}" if bundle else prefix
                archive.writestr(f"{head}/libapp.so", b"\x7fELF")
                archive.writestr(f"{head}/libflutter.so", b"\x7fELF")
                if prefix in with_ffi:
                    archive.writestr(f"{head}/libwxlike_ffi.so", b"\x7fELF")
            # check_apk 用体积挡"根本没打出来"的产物，fixture 得过这条线。
            archive.writestr("assets/pad.bin", bytes(1_200_000))
        return path

    def run_gate(self, apk: Path, output: Path, aab: Path | None = None) -> subprocess.CompletedProcess:
        argv = [
            sys.executable,
            str(JOBS / "mobile" / "check_apk.py"),
            "--apk", str(apk),
            "--expected-version", "1.0.0+1",
            "--require-native-lib", "libwxlike_ffi.so",
            "--output", str(output),
        ]
        if aab is not None:
            argv += ["--aab", str(aab)]
        return subprocess.run(argv, cwd=ROOT, capture_output=True, text=True)

    def test_signer_fingerprint_labels_are_read_for_both_apksigner_formats(self):
        legacy = "Signer #1 certificate SHA-256 digest: ABCD"
        modern = "V2 Signer: certificate SHA-256 digest: ABCD"
        self.assertEqual(apk_gate.SIGNER_SHA256_RE.search(legacy).group(1), "ABCD")
        self.assertEqual(apk_gate.SIGNER_SHA256_RE.search(modern).group(1), "ABCD")

    def test_apk_without_the_native_lib_is_red(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            apk = self.zip_artifact(root / "app-release.apk", self.ABI_DIRS, ffi=[])
            result = self.run_gate(apk, root / "evidence.json")
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("libwxlike_ffi.so is missing", result.stderr)
            self.assertIn("the native cross-compile step did not run", result.stderr)
            self.assertFalse((root / "evidence.json").exists(), "a red gate must not emit evidence")

    def test_one_missing_abi_is_enough_to_be_red(self):
        # 只补一个 ABI 也不行：每一个能跑的 ABI 都得带上这颗 .so。
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            apk = self.zip_artifact(root / "app-release.apk", self.ABI_DIRS, ffi=["lib/arm64-v8a"])
            result = self.run_gate(apk, root / "evidence.json")
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            # 精确到"缺的就是这两个"，而不是消息里恰好出现过这两个目录名。
            self.assertIn("is missing for ['lib/armeabi-v7a', 'lib/x86_64']", result.stderr)

    def test_aab_without_the_native_lib_is_red(self):
        # APK 绿不代表 AAB 绿：上架走的是 AAB，它把库放在 base/lib/<abi>/。
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            apk = self.zip_artifact(root / "app-release.apk", self.ABI_DIRS)
            aab = self.zip_artifact(root / "app-release.aab", self.ABI_DIRS, ffi=[], bundle=True)
            result = self.run_gate(apk, root / "evidence.json", aab=aab)
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("app-release.aab", result.stderr)
            self.assertIn("libwxlike_ffi.so is missing", result.stderr)

    def test_complete_artifacts_clear_the_packaging_gate(self):
        # 正向对照：库齐了就得放行，否则上面三条红的是脚本自己坏了。
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            apk = self.zip_artifact(root / "app-release.apk", self.ABI_DIRS)
            aab = self.zip_artifact(root / "app-release.aab", self.ABI_DIRS, bundle=True)
            with zipfile.ZipFile(apk) as archive:
                entries = set(archive.namelist())
            self.assertEqual(apk_gate.require_native_libs(apk, entries, ["libwxlike_ffi.so"]), sorted(self.ABI_DIRS))
            with zipfile.ZipFile(aab) as archive:
                bundle_entries = set(archive.namelist())
            self.assertEqual(
                apk_gate.require_native_libs(aab, bundle_entries, ["libwxlike_ffi.so"]),
                sorted(f"base/{d}" for d in self.ABI_DIRS),
            )

    def test_abis_without_a_dart_snapshot_are_not_required(self):
        # 插件 AAR 会把自家 .so 铺满所有 ABI 目录，但没 libapp.so 的目录跑不起来，
        # 不该拿它们来要求 ffi 库——与 #292 之前 CI 修复的口径保持一致。
        entries = {
            "lib/arm64-v8a/libapp.so",
            "lib/arm64-v8a/libwxlike_ffi.so",
            "lib/armeabi-v7a/libplugin.so",
            "lib/x86_64/libplugin.so",
        }
        self.assertEqual(apk_gate.runtime_lib_dirs(entries), ["lib/arm64-v8a"])
        apk_gate.require_native_libs(Path("fixture.apk"), entries, ["libwxlike_ffi.so"])


class MergedManifestScopeTest(unittest.TestCase):
    """android 作业里"合并清单必须带 INTERNET"这条，搜索范围必须锁在 app 模块内。

    真事：#303 上这条红过，而 APK 是 65.8MB 正常构建、权限也没丢。原因是步骤写成
    `find apps/mobile/build -name AndroidManifest.xml -path "*release*" | head -1`——
    每个 library 模块（jni、jni_flutter…）在 `build/<plugin>/intermediates/**/release/`
    下也各生成一份合并清单，而它们的清单里本来就没有 INTERNET。本机一次真实构建里
    这样的候选有 8 个、其中 4 个没有 INTERNET ⇒ `head -1` 撞上谁全凭目录顺序，
    相当于这条门禁有一半概率**假红**（也有同样概率只是运气好）。

    P2-8：产生该问题的 Flutter `android` 作业已随 apps/mobile 整体归档到
    archive/flutter-mobile 而删除；本测试保留，继续静态扫描现存所有
    ci/jobs/*/job.yml 片段，防止再出现未锁定 app 模块的 AndroidManifest 搜索。
    """

    FINDS_MANIFEST = re.compile(
        r"find\s+(?P<dir>\S+)[^|\n]*-name\s+[\"']?AndroidManifest\.xml"
    )

    def test_manifest_lookups_are_scoped_to_the_app_module(self):
        offenders = []
        for fragment in sorted(JOBS.glob("*/job.yml")):
            for number, line in enumerate(
                fragment.read_text(encoding="utf-8").splitlines(), 1
            ):
                if line.lstrip().startswith("#"):
                    # 注释行里可能写着反面教材（本仓就有一条写着旧命令长什么样），
                    # 这条测试管的是会执行的那一行。
                    continue
                match = self.FINDS_MANIFEST.search(line)
                if not match:
                    continue
                normalized = match.group("dir").replace("\\", "/")
                if "build/app" not in normalized:
                    offenders.append(f"{fragment.relative_to(JOBS)}:{number}: {normalized}")
        self.assertEqual(
            offenders,
            [],
            "上面这些 find 在搜 AndroidManifest.xml 但没有限定 app 模块；"
            "library 模块的合并清单里没有 INTERNET，会把门禁变成掷硬币。",
        )


class SupplyChainLintScopeTest(unittest.TestCase):
    """`cargo deny` 只准跑三项：advisories / bans / sources。

    许可证这道闸已按 G00 决定删除（本项目只做内部研究、不对外分发）。
    这里把它钉住：谁把裸命令 `cargo deny check` 写回任何作业或生效 workflow，
    licenses 就跟着回来了——而 `deny.toml` 现在**故意**是空名单，裸命令会一次
    报 500+ 条 `rejected`。那不是回归，是这道闸已删的证据，所以裸命令不能出现在
    会被执行的地方。
    """

    # `cargo deny check` 与 `cargo-deny check` 两种写法都要抓到；`cargo check` 是
    # 构建命令，绝不能顺手匹配上——那会让这条测试天天红。
    DENY = re.compile(r"cargo[\s-]+deny[\s-]+check(?P<rest>.*)$")

    def _scan(self, path: Path) -> list[str]:
        bad = []
        for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            if line.lstrip().startswith("#"):
                continue
            match = self.DENY.search(line)
            if not match:
                continue
            lints = match.group("rest").strip().strip('"').split()
            if lints != ["advisories", "bans", "sources"]:
                bad.append(f"{path.relative_to(ROOT)}:{number}: {line.strip()}")
        return bad

    def test_cargo_deny_never_runs_the_license_lint(self):
        targets = sorted(JOBS.glob("*/job.yml"))
        targets += sorted((ROOT / "ci" / "jobs" / "generated").glob("*.yml"))
        targets += sorted((ROOT / ".github" / "workflows").glob("*.yml"))
        offenders: list[str] = []
        for path in targets:
            offenders.extend(self._scan(path))
        self.assertEqual(
            offenders,
            [],
            "上面这些行调用 cargo deny 时没有显式列出 advisories bans sources；"
            "裸跑或带 licenses 会把已删除的许可证闸带回合并阻塞。",
        )


class ContractGuardWiringTest(unittest.TestCase):
    """P2-8 / issue #544：D1/D2 契约守卫与 scripts/tests 必须真正接进 CI。

    守卫脚本本地可跑不等于 CI 强制；``compose.py --check`` 只校验片段与生成物
    逐字节一致，并不知道“该接的守卫”是否在场。这里静态钉住接线点，防止后续
    重构误删步骤而 CI 仍绿。
    """

    def _job_run_script(self, fragment: str, job: str) -> str:
        data = yaml.safe_load((JOBS / fragment).read_text(encoding="utf-8"))
        body = data.get("jobs", data).get(job, {})
        return "\n".join(step.get("run", "") for step in body.get("steps", []))

    def test_contract_job_runs_authority_and_ffi_surface_guards(self):
        script = self._job_run_script("contract/job.yml", "contract")
        self.assertIn("python3 scripts/check-contract-authority.py", script)
        self.assertIn("python3 scripts/check-ffi-surface.py", script)
        # 守卫本体必须随仓存在（纯 stdlib，CI 无需额外依赖）。
        self.assertTrue((ROOT / "scripts" / "check-contract-authority.py").is_file())
        self.assertTrue((ROOT / "scripts" / "check-ffi-surface.py").is_file())

    def test_audit_job_runs_scripts_unit_tests(self):
        # 优化 5：scripts/tests 纯 Python 单测随 audit-python 快守卫运行。
        script = self._job_run_script("audit/job.yml", "audit-python")
        self.assertIn("python3 -m unittest discover -s scripts/tests", script)
        self.assertTrue((ROOT / "scripts" / "tests").is_dir())

    def test_composed_and_live_workflows_carry_the_wiring(self):
        for rel in ("ci/jobs/generated/ci.yml", ".github/workflows/ci.yml"):
            text = (ROOT / rel).read_text(encoding="utf-8")
            self.assertIn("check-contract-authority.py", text, rel)
            self.assertIn("check-ffi-surface.py", text, rel)
            self.assertIn("discover -s scripts/tests", text, rel)


class Adr28AsyncDbGuardTest(unittest.TestCase):
    """ADR-28（issue #326）：`async fn` 里不许持同步连接锁。

    `Db` 是 `Arc<Mutex<Connection>>` + 同步 rusqlite，handler 是 `async fn`：
    `self.db().lock()` + `transaction()` 会把整条 SQL 跑在 tokio worker 上。这条
    守卫是"CI-of-CI"的静态扫描（与 `SupplyChainLintScopeTest` 同款写法），并且
    **自带注入自测**——不证自明不算证据，注入一条违规必须非零、改回必须零。
    """

    GUARD = load("adr28_async_db_guard", ROOT / "scripts" / "adr28_async_db_guard.py")
    GUARD_PATH = ROOT / "scripts" / "adr28_async_db_guard.py"

    CLEAN = """
impl Platform {
    pub fn load(&self, id: &str) -> Result<String> {
        let c = self.db().lock();
        Ok(c.query_row("SELECT name FROM users WHERE id = ?1", [], |r| r.get(0))?)
    }
}

async fn ok_handler(State(platform): State<PlatformState>) -> Result<()> {
    let id = "u1".to_string();
    offload(&platform, move |p| p.load(&id)).await
}
"""

    VIOLATION = """
async fn bad_handler(platform: &PlatformState) -> Result<()> {
    let c = platform.db().lock();
    Ok(())
}
"""

    VIOLATION_TX = """
async fn bad_tx(&self) -> Result<()> {
    let mut c = self.conn.lock().unwrap();
    let tx = c.transaction()?;
    tx.commit()?;
    Ok(())
}
"""

    def _fixture(self, body: str) -> Path:
        root = Path(tempfile.mkdtemp(prefix="adr28-"))
        target = root / "crates" / "platform" / "src"
        target.mkdir(parents=True)
        (target / "demo.rs").write_text(body, encoding="utf-8")
        return root

    def _run(self, root: Path) -> subprocess.CompletedProcess:
        # 用 sys.executable + 参数表，退出码直接来自进程，不经管道（Windows 上
        # `cmd | tail; echo $?` 拿到的是管道的码，这里刻意避开）。
        return subprocess.run(
            [sys.executable, str(self.GUARD_PATH), "--root", str(root)],
            capture_output=True,
            text=True,
        )

    def test_production_code_is_clean_now(self):
        offenders = self.GUARD.scan(ROOT)
        self.assertEqual(offenders, [], "async 上下文里持同步连接锁的点位（ADR-28）")

    def test_injected_db_lock_must_go_red_then_green(self):
        root = self._fixture(self.VIOLATION)
        red = self._run(root)
        self.assertNotEqual(red.returncode, 0, "注入的 db().lock() 竟然没报错")
        self.assertIn("db().lock()", red.stderr)
        # 改回原样（整段搬进 offload）→ 必须回零
        (root / "crates" / "platform" / "src" / "demo.rs").write_text(
            self.CLEAN, encoding="utf-8"
        )
        green = self._run(root)
        self.assertEqual(green.returncode, 0, green.stderr)

    def test_lock_followed_by_transaction_must_go_red(self):
        root = self._fixture(self.VIOLATION_TX)
        red = self._run(root)
        self.assertNotEqual(red.returncode, 0)
        self.assertIn("transaction()", red.stderr)

    def test_todo_marker_waives_but_stale_marker_fails(self):
        waived = "async fn h(&self) -> Result<()> {\n    // TODO(ADR-28): 待办\n    let c = self.db().lock();\n    Ok(())\n}\n"
        self.assertEqual(self._run(self._fixture(waived)).returncode, 0)
        stale = "async fn h(&self) -> Result<()> {\n    // TODO(ADR-28): 已经改造完了\n    Ok(())\n}\n"
        red = self._run(self._fixture(stale))
        self.assertNotEqual(red.returncode, 0)
        self.assertIn("已无违规", red.stderr)

    # 规则 3 的同步方法种子只从 crates/platform/src（/platform/src/）收集；
    # #684 3B-2f 后关系域 HTTP 强制文件迁到 server relations_mount，故夹具拆成
    # 两份：platform 侧持锁 impl 作种子，server 侧强制 handler 接受规则 3 检查。
    SEED_SYNC_LOAD = (
        "impl Platform {\n    pub fn load(&self, id: &str) -> Result<String> {\n"
        "        let c = self.db().lock();\n        Ok(String::new())\n    }\n}\n"
    )

    def _enforced_relations_handler(self, root: Path, handler: str) -> Path:
        # 规则 3 只对 ENFORCED_FILES 生效，fixture 的相对路径必须落在名单里。
        target = root / "server" / "src" / "relations_mount" / "http" / "friends.rs"
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(handler, encoding="utf-8")
        return target

    def test_sync_call_in_async_handler_needs_offload(self):
        # 本卡样板文件里，handler 直接调同步查库方法 = 违规；包进 offload = 通过。
        bare_handler = (
            "async fn h(platform: &PlatformState) -> Result<()> {\n"
            "    platform.load(\"u1\")?;\n    Ok(())\n}\n"
        )
        root = self._fixture(self.SEED_SYNC_LOAD)
        self._enforced_relations_handler(root, bare_handler)
        red = self._run(root)
        self.assertNotEqual(red.returncode, 0, "同步查库调用没被规则 3 抓到")
        self.assertIn("offload", red.stderr)

    def test_offload_api_is_recognized_as_blocking_entry(self):
        # offload_api 是 offload 的 ApiError 版本；群管理读/二维码登录都用它。
        wrapped_handler = (
            "async fn h(platform: &PlatformState) -> Result<()> {\n"
            "    let id = \"u1\".to_string();\n"
            "    offload_api(&platform, move |p| p.load(&id)).await?;\n    Ok(())\n}\n"
        )
        root = self._fixture(self.SEED_SYNC_LOAD)
        self._enforced_relations_handler(root, wrapped_handler)
        green = self._run(root)
        self.assertEqual(green.returncode, 0, green.stderr)

    # --- adminx 纳入守卫（第四轮审计 N1）+ 内存锁替身的类型级豁免 ---

    def _admin_fixture(self, body: str) -> Path:
        root = Path(tempfile.mkdtemp(prefix="adr28-admin-"))
        target = root / "crates" / "admin" / "src" / "identity"
        target.mkdir(parents=True)
        (target / "model.rs").write_text(body, encoding="utf-8")
        return root

    def test_admin_indirect_lock_in_async_handler_goes_red(self):
        # N1 的形状：async handler 经同步方法间接持 store 锁。admin 整 crate
        # 强制（ENFORCED_ROOTS），种子来自 admin 自己的持锁方法。
        body = (
            "impl IdentityService {\n"
            "    pub fn create_case(&self) -> Result<()> {\n"
            "        self.store.lock().execute(\"INSERT\", [])?;\n        Ok(())\n    }\n}\n"
            "async fn h(state: &State) -> Result<()> {\n"
            "    state.create_case()?;\n    Ok(())\n}\n"
        )
        red = self._run(self._admin_fixture(body))
        self.assertNotEqual(red.returncode, 0, "admin 的间接持锁没被抓到")
        self.assertIn("offload", red.stderr)
        # 包进 offload → 回绿
        fixed = body.replace(
            "    state.create_case()?;",
            "    offload(|| state.create_case()).await?;",
        )
        green = self._run(self._admin_fixture(fixed))
        self.assertEqual(green.returncode, 0, green.stderr)

    def test_fixture_memory_lock_is_waived_but_db_lock_is_not(self):
        # 登记过的替身类型（FixturePort）里的内存锁不算违规……
        waived = (
            "impl FixturePort {\n"
            "    fn record(&self) -> Result<()> {\n"
            "        self.calls.lock().unwrap().push(1);\n        Ok(())\n    }\n}\n"
            "#[async_trait]\nimpl PlatformPort for FixturePort {\n"
            "    async fn suspend_user(&self) -> Result<()> {\n"
            "        self.record()\n    }\n}\n"
        )
        self.assertEqual(self._run(self._admin_fixture(waived)).returncode, 0)
        # ……但 async 体里直接持连接锁（db().lock()）不享受豁免，照样判红。
        db_lock = waived.replace(
            "        self.record()\n",
            "        let c = self.db().lock();\n        Ok(())\n",
        )
        red = self._run(self._admin_fixture(db_lock))
        self.assertNotEqual(red.returncode, 0, "替身 async 体里的连接锁竟然被豁免了")
        self.assertIn("db().lock()", red.stderr)

    def test_unregistered_type_memory_lock_still_red(self):
        # 没登记的类型不享受豁免：同名 record 在别的 impl 里照样判红。
        body = (
            "impl SomeService {\n"
            "    fn record(&self) -> Result<()> {\n"
            "        self.store.lock().execute(\"INSERT\", [])?;\n        Ok(())\n    }\n}\n"
            "async fn h(state: &State) -> Result<()> {\n"
            "    state.record()?;\n    Ok(())\n}\n"
        )
        red = self._run(self._admin_fixture(body))
        self.assertNotEqual(red.returncode, 0)


class OldUiRetirementTest(unittest.TestCase):
    """F3：旧 UI 退役台账必须与命令注册表/宿主配置同源（第三轮审计 2026-11-17）。

    62 个旧命令曾无退役登记；README 的清单若与 generate_handler 漂移，
    退役时就会漏删或误删。这里把「文档 ↔ 代码」钉成机器检查。
    """

    def _registered(self) -> list[str]:
        lib = (ROOT / "ui" / "src-tauri" / "src" / "lib.rs").read_text(encoding="utf-8")
        start = lib.find("generate_handler![")
        self.assertGreaterEqual(start, 0, "generate_handler 注册表不见了")
        open_bracket = lib.index("[", start)
        # 平衡括号提取宏体：属性（如 #[cfg(...)]）自身也含 []，不能用非贪婪正则
        # 匹配到第一个 ]，否则会在第一个 cfg 属性处截断、把注释/属性误当成命令名。
        depth = 0
        end = -1
        for i in range(open_bracket, len(lib)):
            if lib[i] == "[":
                depth += 1
            elif lib[i] == "]":
                depth -= 1
                if depth == 0:
                    end = i
                    break
        self.assertGreater(end, open_bracket, "generate_handler 注册表括号不匹配")
        body = lib[open_bracket + 1 : end]
        # 去掉行/块注释与 #[...] 属性，只保留命令路径，再按逗号切分。
        body = re.sub(r"//[^\n]*", "", body)
        body = re.sub(r"/\*.*?\*/", "", body, flags=re.S)
        body = re.sub(r"#\[[^\]]*\]", "", body, flags=re.S)
        names = []
        for chunk in body.split(","):
            chunk = chunk.strip()
            if chunk:
                names.append(chunk.split("::")[-1].strip())
        return names

    def _readme(self) -> str:
        return (ROOT / "ui" / "README.md").read_text(encoding="utf-8")

    def test_gap_is_registered_and_not_release_blocking(self):
        data = json.loads((JOBS / "policy" / "known-gaps.json").read_text(encoding="utf-8"))
        gap = next(g for g in data["gaps"] if g["id"] == "OLD-UI-RETIREMENT")
        # Closed 2026-12-26 after desktop-web reached parity; stays registered with evidence.
        self.assertEqual(gap["status"], "closed")
        self.assertFalse(gap["blocks_release"])
        self.assertTrue(gap["owner"])
        self.assertTrue(gap["close_when"])
        for surface in ("SecretChatModal", "CallPanelModal", "HistoryModal", "ChannelsPanel", "SessionManagerModal", "livekit-client"):
            self.assertIn(surface, gap["evidence"])

    def test_old_ui_gap_evidence_matches_desktop_dependency_lock(self):
        """旧 UI 台账不能继续引用已不存在的 Tauri 2.12.7 / glib 0.18.5 告警。"""
        data = json.loads((JOBS / "policy" / "known-gaps.json").read_text(encoding="utf-8"))
        gap = next(g for g in data["gaps"] if g["id"] == "OLD-UI-RETIREMENT")
        evidence = gap["evidence"]
        self.assertIn("tauri 2.13.1", evidence)
        self.assertIn("glib 0.22.11", evidence)
        self.assertNotIn("tauri 2.12.7 pins", evidence)
        self.assertNotIn("glib 0.18.5 VariantStrIter", evidence)
        manifest = (ROOT / "ui" / "src-tauri" / "Cargo.toml").read_text(encoding="utf-8")
        lock = (ROOT / "ui" / "src-tauri" / "Cargo.lock").read_text(encoding="utf-8")
        self.assertIn('tauri = { version = "2.13.1"', manifest)
        for pkg, version in (("tauri", "2.13.1"), ("gtk", "0.19.0"), ("glib", "0.22.11")):
            self.assertRegex(
                lock,
                rf'\[\[package\]\]\nname = "{re.escape(pkg)}"\nversion = "{re.escape(version)}"',
            )
        advisories = json.loads(
            (ROOT / "security" / "advisory-policy" / "advisories.json").read_text(encoding="utf-8")
        )
        advisory = next(a for a in advisories["advisories"] if a["id"] == "RUSTSEC-2024-0429")
        self.assertIn("glib 0.22.11", advisory["note"])
        self.assertNotIn("0.18.5 在受影响区间", advisory["note"])

    def _readme_listed(self) -> set[str]:
        """README「命令面盘点」两条清单 bullet 里列出的命令名。

        只取盘点段（到「注意：」为止），不扫全文——正文里提到的
        `core_bridge`/`render_event_with` 等不是命令清单的一部分。
        """
        text = self._readme()
        section = text.split("## 命令面", 1)[1].split("## 发布门禁", 1)[0]
        listed = set(re.findall(r"`([a-z_][a-z_0-9]*)`", section))
        listed.discard("lib.rs")
        return listed

    def test_readme_command_lists_match_registry(self):
        cmds = set(self._registered())
        # 正向：注册表里的每个命令都必须被文档覆盖（原有检查）。
        missing = cmds - self._readme_listed()
        self.assertFalse(missing, f"注册表命令未出现在 ui/README.md: {sorted(missing)}")

    def test_readme_lists_no_phantom_commands(self):
        """反向（第四轮审计 F3 残留）：文档多写一个已删/不存在的命令也要红。

        原对账只查「注册表→文档」，README 留着幽灵命令不会红——退役时
        照文档删命令就会删错。双向钉死后，清单与注册表必须逐字相等。
        """
        cmds = set(self._registered())
        phantom = self._readme_listed() - cmds
        self.assertFalse(phantom, f"ui/README.md 列了注册表里不存在的命令: {sorted(phantom)}")

    def test_default_host_still_points_to_desktop_web(self):
        conf = json.loads((ROOT / "ui" / "src-tauri" / "tauri.conf.json").read_text(encoding="utf-8"))
        self.assertIn("desktop-web", conf["build"]["frontendDist"])
        self.assertFalse(
            (ROOT / "ui" / "src-tauri" / "tauri.conf.old-ui.json").exists(),
            "旧 UI 宿主配置必须退役",
        )
        self.assertFalse(
            (ROOT / "scripts" / "build-old-ui.sh").exists(),
            "旧 UI 构建脚本必须退役",
        )

    def test_old_ui_archive_is_gone(self):
        """C-02：旧 UI 源码/产物/构建脚本不得再留在树里，避免被误打包。"""
        self.assertFalse((ROOT / "ui" / "src").exists(), "ui/src 必须删除")
        self.assertFalse((ROOT / "ui" / "dist").exists(), "ui/dist 必须删除")
        self.assertFalse((ROOT / "ui" / "dist-web").exists(), "ui/dist-web 必须删除")
        self.assertFalse((ROOT / "scripts" / "build-web.sh").exists(), "旧网页构建脚本必须删除")

    # 零 raw IPC：窗口控制与 mac_* 偏好已全部收进 core_dispatch 的 platform.* action
    # （platform.window.control / platform.mac.*），宿主壳只注册 core bridge 三个命令。
    # 此后新增任何 raw IPC 都会让本测试失败，必须改走 core_dispatch 的契约 action。
    NATIVE_PLATFORM_COMMANDS = set()

    def test_only_core_bridge_is_registered(self):
        registered = self._registered()
        core_bridge = ["core_dispatch", "core_subscribe", "core_capabilities"]
        # 核心桥之外，只允许上面显式登记的宿主层原生平台命令；精确集合相等，
        # 既不放过未登记的新 raw IPC，也不让例外集合静默膨胀。
        self.assertEqual(
            sorted(registered),
            sorted(core_bridge + list(self.NATIVE_PLATFORM_COMMANDS)),
        )

image_scan_exceptions = load_optional(
    "image_scan_exceptions", JOBS / "server" / "image_scan_exceptions.py"
)


class ImageScanExceptionPolicyTest(unittest.TestCase):
    """The image gate may only waive CVE+package+version tuples, and only until expiry."""

    def _ledger(self, tmp: Path, **overrides) -> Path:
        entry = {
            "cve": "CVE-2026-00001",
            "severity": "HIGH",
            "packages": [{"name": "bsdutils", "installed_version": "1:2.41.5-0+deb13u1"}],
            "trivy_status": "affected",
            "fixed_version": None,
            "expires_at": "2027-01-14",
            "owner": "G16",
            "why_unfixable": "no upstream fix",
        }
        entry.update(overrides)
        path = tmp / "ledger.json"
        path.write_text(json.dumps({"exceptions": [entry]}), encoding="utf-8")
        return path

    def test_epoch_is_stripped_from_the_purl_version(self):
        with tempfile.TemporaryDirectory() as raw:
            tmp = Path(raw)
            out = tmp / "ignore.yaml"
            rc = image_scan_exceptions.main(
                [str(self._ledger(tmp)), "--out", str(out), "--today", "2026-12-14"]
            )
            self.assertEqual(rc, 0)
            text = out.read_text(encoding="utf-8")
            self.assertIn('"pkg:deb/debian/bsdutils@2.41.5-0+deb13u1"', text)
            self.assertNotIn("1:2.41.5", text)

    def test_expired_entry_fails_closed(self):
        with tempfile.TemporaryDirectory() as raw:
            tmp = Path(raw)
            rc = image_scan_exceptions.main(
                [
                    str(self._ledger(tmp, expires_at="2026-01-01")),
                    "--out",
                    str(tmp / "ignore.yaml"),
                    "--today",
                    "2026-12-14",
                ]
            )
            self.assertEqual(rc, 1, "an expired waiver must not keep the gate green")

    def test_entry_with_an_available_fix_is_rejected(self):
        with tempfile.TemporaryDirectory() as raw:
            tmp = Path(raw)
            rc = image_scan_exceptions.main(
                [
                    str(self._ledger(tmp, fixed_version="2.41.5-0+deb13u2")),
                    "--out",
                    str(tmp / "ignore.yaml"),
                    "--today",
                    "2026-12-14",
                ]
            )
            self.assertEqual(rc, 1, "a patchable CVE must be fixed, not waived")

    def test_missing_ledger_leaves_the_scan_blocking(self):
        with tempfile.TemporaryDirectory() as raw:
            tmp = Path(raw)
            out = tmp / "ignore.yaml"
            rc = image_scan_exceptions.main(
                [str(tmp / "absent.json"), "--out", str(out), "--today", "2026-12-14"]
            )
            self.assertEqual(rc, 0)
            self.assertEqual(out.read_text(encoding="utf-8").strip(), "vulnerabilities: []")


if __name__ == "__main__":
    unittest.main()
