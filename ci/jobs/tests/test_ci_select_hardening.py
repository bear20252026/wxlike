#!/usr/bin/env python3
"""CI 选择硬化批次（#639 A1–A4）的新增回归测试。

覆盖：
- A1：schedule 每日巡检的 tier/fallback 行为（cron 与 workflow 断言在
  test_ci.CiWorkflowTriggerTest）；
- A2：paths.json 清理（archive 退役、security 不再静默忽略、schema/ui-tauri
  全矩阵触发、client-core/ffi 走 A3 闭包而非 full trigger）；
- A3：package_manifests 反向依赖闭包、dev-dependencies 边、解析失败 fail-safe；
- A4：gitdiff.changed_files 不再漏掉删除文件。

纯 stdlib + 临时 git 仓库，不编译、不联网。
"""

from __future__ import annotations

import importlib.util
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "ci" / "jobs"


def load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


select_targets = load("harden_select_targets", JOBS / "build" / "select_targets.py")
workspace_impact = load("harden_workspace_impact", JOBS / "build" / "workspace_impact.py")
gitdiff = load("harden_gitdiff", JOBS / "lib" / "gitdiff.py")
paths_lib = load("harden_paths", JOBS / "lib" / "paths.py")


class ScheduleInspectionTest(unittest.TestCase):
    """A1：每日 schedule 全矩阵巡检在 select 侧的行为锁定。"""

    def setUp(self):
        self.policy = json.loads((JOBS / "policy" / "paths.json").read_text(encoding="utf-8"))

    def test_tier_for_schedule_is_full_three_platforms(self):
        # schedule 不属于 pull_request/push，默认 full + 三平台（兜底巡检）。
        tier, platforms = select_targets.tier_for("schedule")
        self.assertEqual(tier, "full")
        self.assertEqual(platforms, select_targets.FULL_PLATFORMS)
        self.assertEqual(
            platforms, ["ubuntu-latest", "windows-latest", "macos-latest"]
        )

    def test_schedule_first_run_fallback_classifies_full(self):
        # select job 在 schedule 事件下 BASE_SHA 为空，shell 走
        # --changed-file unclassified/first-run；该路径未分类 → full 矩阵。
        result = select_targets.classify(["unclassified/first-run"], self.policy)
        self.assertTrue(result["full"])
        self.assertTrue(all(result["targets"].values()))
        applied = select_targets.apply_tier(result, "schedule")
        self.assertEqual(applied["tier"], "full")
        self.assertEqual(
            applied["platforms"],
            ["ubuntu-latest", "windows-latest", "macos-latest"],
        )

    def test_schedule_cli_fallback_emits_full_outputs(self):
        # 端到端：--changed-file 夹具 + --event-name schedule 写出的 GITHUB_OUTPUT
        # 必须是 full=true/full_tier=true/三平台，schedule 巡检不会被快车道收窄。
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "github-output.txt"
            rc = select_targets.main(
                [
                    "--root", str(ROOT),
                    "--changed-file", "unclassified/first-run",
                    "--event-name", "schedule",
                    "--github-output", str(out),
                ]
            )
            self.assertEqual(rc, 0)
            outputs = dict(
                line.split("=", 1)
                for line in out.read_text(encoding="utf-8").splitlines()
                if line
            )
            self.assertEqual(outputs["full"], "true")
            self.assertEqual(outputs["full_tier"], "true")
            self.assertEqual(
                outputs["platforms"],
                '["ubuntu-latest", "windows-latest", "macos-latest"]',
            )


class PathsPolicyHardeningTest(unittest.TestCase):
    """A2：paths.json 语义清理。"""

    def setUp(self):
        self.policy = json.loads((JOBS / "policy" / "paths.json").read_text(encoding="utf-8"))

    def test_archive_flutter_mobile_removed_from_contract_and_mobile(self):
        # 退役路径不再匹配 contract/mobile 目标；它也不在 ignore 中，因此按
        # fail-safe 成为未分类路径 → full 矩阵（保守，不静默跳过）。
        self.assertNotIn("archive/flutter-mobile/**", self.policy["targets"]["contract"])
        self.assertNotIn("archive/flutter-mobile/**", self.policy["targets"]["mobile"])
        self.assertNotIn("archive/flutter-mobile/**", self.policy["ignore"])
        archive = "archive/flutter-mobile/lib/main.dart"
        contract_gs = paths_lib.GlobSet(self.policy["targets"]["contract"])
        mobile_gs = paths_lib.GlobSet(self.policy["targets"]["mobile"])
        self.assertIsNone(contract_gs.match(archive))
        self.assertIsNone(mobile_gs.match(archive))
        # classify 在未分类时升级 full，targets 被整体置 true 是 full 升级的
        # 既有行为；这里锁定 full 与未分类原因，证明它没有被静默忽略。
        result = select_targets.classify([archive], self.policy)
        self.assertTrue(result["full"])
        self.assertIn("unclassified", result["reason"])

    def test_security_paths_are_no_longer_ignored_and_force_full(self):
        # security/** 与 tests/security/** 从 ignore 移除并显式进入 full_matrix_triggers。
        self.assertNotIn("security/**", self.policy["ignore"])
        self.assertNotIn("tests/security/**", self.policy["ignore"])
        self.assertIn("security/**", self.policy["full_matrix_triggers"])
        self.assertIn("tests/security/**", self.policy["full_matrix_triggers"])
        for path in (
            "security/release-reviews/evidence/latest.json",
            "security/advisory-policy/advisories.json",
            "security/threat-model/overview.md",
            "tests/security/tests/authorization.rs",
            "tests/security/Cargo.toml",
        ):
            result = select_targets.classify([path], self.policy)
            self.assertTrue(result["full"], path)
            self.assertTrue(all(result["targets"].values()), path)

    def test_schema_and_tauri_force_full_matrix(self):
        # schema/proposals 影响 pg-migration 等深作业；ui/src-tauri 影响 desktop
        # 作业；quick 档会跳过它们，故显式 full trigger。
        self.assertIn("schema/proposals/**", self.policy["full_matrix_triggers"])
        self.assertIn("ui/src-tauri/**", self.policy["full_matrix_triggers"])
        for path in (
            "schema/proposals/G06/0001_ledger_commerce.sql",
            "ui/src-tauri/src/lib.rs",
            "ui/src-tauri/tauri.conf.json",
        ):
            result = select_targets.classify([path], self.policy)
            self.assertTrue(result["full"], path)

    def test_client_core_and_ffi_covered_by_closure_not_full_trigger(self):
        # A2-④：client-core/ffi 不进 full_matrix_triggers；A3 反向依赖闭包在
        # quick 档覆盖其反向依赖者。这里锁定「不被策略强制 full」。
        self.assertNotIn("crates/client-core/**", self.policy["full_matrix_triggers"])
        self.assertNotIn("crates/ffi/**", self.policy["full_matrix_triggers"])
        core = select_targets.classify(["crates/client-core/src/lib.rs"], self.policy)
        self.assertFalse(core["full"])
        self.assertTrue(core["targets"]["rust"])
        ffi = select_targets.classify(["crates/ffi/src/lib.rs"], self.policy)
        self.assertFalse(ffi["full"])
        self.assertTrue(ffi["targets"]["rust"])
        self.assertTrue(ffi["targets"]["mobile"])

    def test_audit_third_party_design_paths_removed_from_ignore(self):
        # #656：tools/source-audit/**、third_party/**、design/** 从 ignore 移除；
        # 它们不匹配显式 target，按 fail-safe 成为未分类路径 → full（不静默跳过）。
        for glob in ("tools/source-audit/**", "third_party/**", "design/**"):
            self.assertNotIn(glob, self.policy["ignore"])
        for path in (
            "tools/source-audit/sourceaudit/release.py",
            "third_party/reviews/registry.json",
            "design/ui-v2/a.png",
        ):
            result = select_targets.classify([path], self.policy)
            self.assertTrue(result["full"], path)
            self.assertIn("unclassified", result["reason"], path)

    def test_remaining_ignored_globs_still_skip(self):
        # 回归守卫：其余仍在 ignore 的路径（docs/全局 md/LICENSE 等）不产生目标、
        # 不强制 full；本次只移除 #656 指定的三条，不扩大忽略范围。
        for path in (
            "docs/guide.md",
            "README.md",
            "LICENSE",
            ".gitignore",
        ):
            result = select_targets.classify([path], self.policy)
            self.assertFalse(result["full"], path)
            self.assertFalse(any(result["targets"].values()), path)


class ReverseDependencyClosureTest(unittest.TestCase):
    """A3：package_manifests 反向依赖闭包与 fail-safe。"""

    def setUp(self):
        self.policy = json.loads((JOBS / "policy" / "paths.json").read_text(encoding="utf-8"))
        self.graph = workspace_impact.build_reverse_dependency_graph(ROOT)

    def test_graph_records_internal_path_edges(self):
        # ffi 直接 path 依赖 core；server 直接 path 依赖 ffi。
        self.assertIn("crates/ffi/Cargo.toml", self.graph["crates/core/Cargo.toml"])
        self.assertIn("server/Cargo.toml", self.graph["crates/ffi/Cargo.toml"])
        # dev-dependencies 边也必须入图（net dev-depends identity）。
        self.assertIn("crates/net/Cargo.toml", self.graph["crates/features/identity/Cargo.toml"])

    def test_core_change_closure_covers_transitive_reverse_dependents(self):
        result = select_targets.classify(["crates/core/src/lib.rs"], self.policy)
        packages = set(result["packages"])
        self.assertIn("crates/core/Cargo.toml", packages)
        # 直接反向依赖者
        self.assertIn("crates/ffi/Cargo.toml", packages)
        self.assertIn("server/Cargo.toml", packages)
        self.assertIn("crates/net/Cargo.toml", packages)
        # 传递反向依赖者（ffi → server 已在；platform 经 rtc 等链到达）
        self.assertIn("crates/platform/Cargo.toml", packages)

    def test_ffi_change_closure_includes_server_dev_dependency(self):
        # ffi 仅被 server 的 dev-dependencies 引用；闭包必须包含 server，
        # 否则 quick 档只测 ffi 自身会漏掉 server 集成测试。
        result = select_targets.classify(["crates/ffi/src/lib.rs"], self.policy)
        # #684 3B-2f：server 通过 dev-dep 关系挂载进入 platform/net/admin 的测试，
        # platform 又反向经其正常/测试依赖扩散，闭包扩展为整个 server 依赖团。
        self.assertEqual(
            result["packages"],
            [
                "crates/admin/Cargo.toml",
                "crates/features/identity/Cargo.toml",
                # B1A：media 不再依赖 wxlike-sqlstore，故不再经 sqlstore 边进入 server 反向闭包。
                "crates/ffi/Cargo.toml",
                "crates/net/Cargo.toml",
                "crates/platform/Cargo.toml",
                "crates/push/Cargo.toml",
                "crates/rtc/Cargo.toml",
                "crates/sqlstore/Cargo.toml",
                "crates/video/Cargo.toml",
                "server/Cargo.toml",
            ],
        )

    def test_client_core_closure_covers_client_web_native_ffi(self):
        result = select_targets.classify(["crates/client-core/src/lib.rs"], self.policy)
        packages = set(result["packages"])
        self.assertIn("crates/client-core/Cargo.toml", packages)
        self.assertIn("crates/client-native/Cargo.toml", packages)
        self.assertIn("crates/client-web/Cargo.toml", packages)
        self.assertIn("crates/ffi/Cargo.toml", packages)
        self.assertIn("server/Cargo.toml", packages)

    def test_closure_follows_reverse_edges_only(self):
        # translation 正向依赖 vision（translation → vision）；改 translation 时
        # 闭包只沿反向边（谁依赖 translation：ffi、server）扩展，不得把正向
        # 依赖 vision 误纳入。
        closure = workspace_impact.reverse_dependency_closure(
            ["crates/translation/Cargo.toml"], self.graph
        )
        self.assertIn("crates/translation/Cargo.toml", closure)
        self.assertIn("crates/ffi/Cargo.toml", closure)
        self.assertIn("server/Cargo.toml", closure)
        self.assertNotIn("crates/vision/Cargo.toml", closure)

    def test_identity_change_closure_includes_dev_dependent_net(self):
        result = select_targets.classify(
            ["crates/features/identity/src/lib.rs"], self.policy
        )
        self.assertIn("crates/net/Cargo.toml", result["packages"])

    def test_graph_parse_failure_degrades_to_full(self):
        # 根 Cargo.toml 非法 TOML：图解析失败必须 degraded → classify 升级 full，
        # 不能静默只测改动叶包。
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            (repo / "Cargo.toml").write_text("[workspace\nmembers = [", encoding="utf-8")
            pkg = repo / "crates" / "x"
            pkg.mkdir(parents=True)
            (pkg / "Cargo.toml").write_text(
                '[package]\nname = "wxlike-x"\nversion = "0.1.0"\n', encoding="utf-8"
            )
            (pkg / "src").mkdir()
            (pkg / "src" / "lib.rs").write_text("pub fn x() {}\n", encoding="utf-8")
            packages, degraded = select_targets.package_manifests_with_status(
                ["crates/x/src/lib.rs"], repo
            )
            self.assertTrue(degraded)
            self.assertIn("crates/x/Cargo.toml", packages)
            result = select_targets.classify(
                ["crates/x/src/lib.rs"], self.policy, root=repo
            )
            self.assertTrue(result["full"])
            self.assertIn("graph", result["reason"])

    def test_workspace_dependency_path_resolves_from_workspace_root(self):
        # [workspace.dependencies] 的 path 相对 workspace 根，不是成员包目录。
        import tempfile

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for rel, body in {
                "Cargo.toml": (
                    "[workspace]\nmembers = [\"crates/leaf\", \"crates/mid\"]\n"
                    "[workspace.dependencies]\nleaf = { path = \"crates/leaf\" }\n"
                ),
                "crates/leaf/Cargo.toml": "[package]\nname = \"leaf\"\nversion = \"0.1.0\"\n",
                "crates/mid/Cargo.toml": (
                    "[package]\nname = \"mid\"\nversion = \"0.1.0\"\n"
                    "[dependencies]\nleaf = { workspace = true }\n"
                ),
            }.items():
                f = root / rel
                f.parent.mkdir(parents=True, exist_ok=True)
                f.write_text(body, encoding="utf-8")
            reverse = workspace_impact.build_reverse_dependency_graph(root)
            self.assertIn("crates/mid/Cargo.toml", reverse.get("crates/leaf/Cargo.toml", set()))
            self.assertEqual(
                workspace_impact.reverse_dependency_closure(["crates/leaf/Cargo.toml"], reverse),
                ["crates/leaf/Cargo.toml", "crates/mid/Cargo.toml"],
            )

    def test_missing_root_manifest_degrades_to_full(self):
        # 缺少根 Cargo.toml（异常 checkout/夹具）同样 fail-safe 升级 full。
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            pkg = repo / "crates" / "x"
            pkg.mkdir(parents=True)
            (pkg / "Cargo.toml").write_text(
                '[package]\nname = "wxlike-x"\nversion = "0.1.0"\n', encoding="utf-8"
            )
            (pkg / "src").mkdir()
            (pkg / "src" / "lib.rs").write_text("pub fn x() {}\n", encoding="utf-8")
            _, degraded = select_targets.package_manifests_with_status(
                ["crates/x/src/lib.rs"], repo
            )
            self.assertTrue(degraded)
            result = select_targets.classify(
                ["crates/x/src/lib.rs"], self.policy, root=repo
            )
            self.assertTrue(result["full"])

    def test_package_manifests_wrapper_returns_list(self):
        # 向后兼容包装器仍返回 list[str]。
        manifests = select_targets.package_manifests(
            ["crates/features/media/src/lib.rs"], ROOT
        )
        self.assertIsInstance(manifests, list)
        self.assertIn("server/Cargo.toml", manifests)


class DeletedFileDiffTest(unittest.TestCase):
    """A4：删除文件必须进入 changed_files 并参与分类/闭包。"""

    def _git(self, repo: Path, env: dict, *args: str) -> str:
        proc = subprocess.run(
            ["git", "-C", str(repo), *args],
            capture_output=True,
            text=True,
            env=env,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return proc.stdout.strip()

    def test_deleted_file_appears_in_changed_files_and_selects(self):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            env = dict(os.environ)
            env.update({
                "GIT_AUTHOR_NAME": "ci", "GIT_AUTHOR_EMAIL": "ci@example.com",
                "GIT_COMMITTER_NAME": "ci", "GIT_COMMITTER_EMAIL": "ci@example.com",
            })
            self._git(repo, env, "init", "-q")
            (repo / "Cargo.toml").write_text(
                '[workspace]\nresolver = "2"\nmembers = ["crates/features/media"]\n',
                encoding="utf-8",
            )
            pkg = repo / "crates" / "features" / "media"
            (pkg / "src").mkdir(parents=True)
            (pkg / "Cargo.toml").write_text(
                '[package]\nname = "wxlike-media"\nversion = "0.1.0"\n',
                encoding="utf-8",
            )
            source = pkg / "src" / "lib.rs"
            source.write_text("pub fn v() -> i32 { 1 }\n", encoding="utf-8")
            self._git(repo, env, "add", ".")
            self._git(repo, env, "commit", "-q", "-m", "base")
            base = self._git(repo, env, "rev-parse", "HEAD")

            self._git(repo, env, "rm", "-q", str(source))
            self._git(repo, env, "commit", "-q", "-m", "delete")
            head = self._git(repo, env, "rev-parse", "HEAD")

            changed = gitdiff.changed_files(repo, base, head)
            self.assertIn("crates/features/media/src/lib.rs", changed)

            # 删除文件在磁盘上已不存在，但分类仍能经父目录找到 manifest 并进入闭包。
            policy = json.loads(
                (JOBS / "policy" / "paths.json").read_text(encoding="utf-8")
            )
            result = select_targets.classify(changed, policy, root=repo)
            self.assertTrue(result["targets"]["rust"])
            self.assertIn("crates/features/media/Cargo.toml", result["packages"])

            # 删除文件没有新增行：added_lines/added_line_text 正常返回空，不抛异常。
            self.assertEqual(
                gitdiff.added_lines(repo, base, head, "crates/features/media/src/lib.rs"),
                set(),
            )
            self.assertEqual(
                gitdiff.added_line_text(
                    repo, base, head, "crates/features/media/src/lib.rs"
                ),
                {},
            )
            # numstat 仍统计删除行数（added=0/deleted=1）。
            self.assertEqual(select_targets.diff_numstat(repo, base, head), 1)


if __name__ == "__main__":
    unittest.main()
