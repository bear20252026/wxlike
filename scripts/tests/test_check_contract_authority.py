#!/usr/bin/env python3
"""scripts/check-contract-authority.py 的纯 Python 单测（零编译、零第三方依赖）。

运行：
    python3 -m unittest discover -s scripts/tests -p 'test_*.py' -v
    python3 scripts/tests/test_check_contract_authority.py

硬验收覆盖（issue #529 D1）：
- 模拟破坏 registry.yaml 条目（重复 id / 非法 status / 删除后锁策略失配），
  守卫必须失败并列出精确差异；
- 真实仓库根目录全量守卫（含 gen-contract.py --check 漂移子进程）必须全绿。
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
GUARD_PATH = ROOT / "scripts" / "check-contract-authority.py"


def load_guard():
    spec = importlib.util.spec_from_file_location("check_contract_authority", GUARD_PATH)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


guard = load_guard()


def write_file(root: Path, rel: str, content: str) -> Path:
    path = root / rel
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(content, encoding="utf-8")
    return path


VALID_REGISTRY = """\
schema_version: 1
actions:
- id: demo.action.one
  domain: demo
  status: implemented
  params_schema:
    type: object
    additionalProperties: true
  contract_ref: null
  unavailable_reason: null
"""

VALID_ERROR_CODES = json.dumps(
    {
        "schema_version": 1,
        "codes": [
            {
                "code": "VALIDATION",
                "retriable": False,
                "http_status": 400,
                "message_key": "error.validation",
                "rust_variants": ["Validation"],
            }
        ],
    },
    ensure_ascii=False,
)

VALID_LOCK_POLICY = json.dumps(
    {
        "version": 1,
        "allow": ["app.capabilities", "platform.x"],
        "deny": [{"action": "platform.y", "reason": "锁定态拒绝"}],
        "deny_prefixes": [{"prefix": "platform.secrets.", "reason": "锁定态拒绝凭据"}],
    },
    ensure_ascii=False,
)


class RegistryValidationTests(unittest.TestCase):
    def test_duplicate_action_id_must_fail_red(self):
        """破坏样例：registry.yaml 出现重复 action id → 守卫报红并点名 id。"""
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(
                root,
                "contracts/actions/registry.yaml",
                VALID_REGISTRY
                + """- id: demo.action.one
  domain: demo
  status: implemented
  params_schema: {type: object}
  unavailable_reason: null
""",
            )
            errors = guard.check_registry(root)
            self.assertTrue(any("重复 action id" in e and "demo.action.one" in e for e in errors), errors)

    def test_illegal_status_must_fail_red(self):
        """破坏样例：非法 status 枚举 → 守卫报红并列出合法集合。"""
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(
                root,
                "contracts/actions/registry.yaml",
                VALID_REGISTRY.replace("status: implemented", "status: bogus_state"),
            )
            errors = guard.check_registry(root)
            self.assertTrue(any("status 非法" in e and "bogus_state" in e for e in errors), errors)

    def test_valid_implemented_entry_passes(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(root, "contracts/actions/registry.yaml", VALID_REGISTRY)
            self.assertEqual(guard.check_registry(root), [])

    def test_stubbed_requires_reason_message_key(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            broken = VALID_REGISTRY.replace(
                "status: implemented", "status: stubbed"
            ).replace(
                "  unavailable_reason: null",
                "  unavailable_reason: null",
            )
            # stubbed 但没有 message_key
            write_file(root, "contracts/actions/registry.yaml", broken)
            errors = guard.check_registry(root)
            self.assertTrue(any("message_key 必填" in e for e in errors), errors)

            fixed = broken.replace(
                "  unavailable_reason: null",
                "  unavailable_reason:\n    message_key: demo.stub",
            )
            write_file(root, "contracts/actions/registry.yaml", fixed)
            self.assertEqual(guard.check_registry(root), [])

    def test_missing_registry_file_fails(self):
        with tempfile.TemporaryDirectory() as td:
            errors = guard.check_registry(Path(td))
            self.assertTrue(any("缺少唯一机器源" in e for e in errors))


class ErrorCodesTests(unittest.TestCase):
    def test_duplicate_code_and_missing_fields_fail(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            bad = {
                "schema_version": 1,
                "codes": [
                    {"code": "DUP", "retriable": False, "http_status": 400, "message_key": "a"},
                    {"code": "DUP", "retriable": True, "http_status": 999},
                ],
            }
            write_file(root, "contracts/error-codes.json", json.dumps(bad))
            errors = guard.check_error_codes(root)
            self.assertTrue(any("重复 code" in e and "DUP" in e for e in errors), errors)
            self.assertTrue(any("http_status 非法" in e for e in errors), errors)
            self.assertTrue(any("缺少必填字段 message_key" in e for e in errors), errors)

    def test_valid_error_codes_pass(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(root, "contracts/error-codes.json", VALID_ERROR_CODES)
            self.assertEqual(guard.check_error_codes(root), [])


class LockPolicyTests(unittest.TestCase):
    def test_allow_deny_overlap_and_duplicate_fail(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            policy = {
                "version": 1,
                "allow": ["platform.x", "platform.x"],
                "deny": [{"action": "platform.x", "reason": "交集"}],
                "deny_prefixes": [],
            }
            write_file(root, "contracts/lock-policy.json", json.dumps(policy))
            errors = guard.check_lock_policy(root, {"platform.x"})
            self.assertTrue(any("allow 重复" in e for e in errors), errors)
            self.assertTrue(any("allow 与 deny 交集" in e for e in errors), errors)

    def test_unknown_action_after_registry_delete_fails_red(self):
        """破坏样例：registry 条目被删除后，lock-policy 仍引用它 → 守卫报红。"""
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            # registry 只剩 app.capabilities（内置例外），platform.y 已被删除
            write_file(
                root,
                "contracts/actions/registry.yaml",
                VALID_REGISTRY.replace("demo.action.one", "app.capabilities")
                .replace("domain: demo", "domain: app"),
            )
            write_file(root, "contracts/lock-policy.json", VALID_LOCK_POLICY)
            entries, reg_errors = guard.parse_registry(root)
            self.assertEqual(reg_errors, [])
            ids = {e["id"] for e in entries}
            errors = guard.check_lock_policy(root, ids)
            self.assertTrue(any("platform.y" in e and "未在 registry.yaml 登记" in e for e in errors), errors)

    def test_builtin_capabilities_exception_passes(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(root, "contracts/lock-policy.json", VALID_LOCK_POLICY)
            # platform.x / platform.y 都在 registry；app.capabilities 走内置例外
            errors = guard.check_lock_policy(root, {"platform.x", "platform.y"})
            self.assertEqual(errors, [])

    def test_bad_prefix_shape_fails(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            policy = json.loads(VALID_LOCK_POLICY)
            policy["deny_prefixes"] = [{"prefix": "platform.secrets", "reason": "缺尾点"}]
            write_file(root, "contracts/lock-policy.json", json.dumps(policy))
            errors = guard.check_lock_policy(root, {"platform.x", "platform.y"})
            self.assertTrue(any("必须以 '.' 结尾" in e for e in errors), errors)


class LegacyDomainMappingTests(unittest.TestCase):
    def test_unregistered_domain_file_fails_red(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(root, "contracts/domains/calls/contract.json", "{}")
            write_file(root, "contracts/domains/calls/notes.txt", "unregistered")
            errors = guard.check_domain_mapping(root)
            self.assertTrue(
                any("未在守卫 DOMAIN_RULES 显式登记" in e and "notes.txt" in e for e in errors),
                errors,
            )

    def test_stale_rule_without_matching_file_fails(self):
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(root, "contracts/domains/calls/contract.json", "{}")
            errors = guard.check_domain_mapping(root)
            self.assertTrue(any("DOMAIN_RULES 规则无匹配文件" in e for e in errors), errors)

    def test_legacy_actions_yaml_authority_status_enum_fails_red(self):
        """破坏样例：旧 actions.yaml 重声明 registry 权威状态 → 守卫报红。"""
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(
                root,
                "contracts/domains/commerce/actions.yaml",
                "actions:\n  balance.get:\n    status: implemented\n    params: {}\n",
            )
            errors = guard.check_domain_mapping(root)
            self.assertTrue(any("权威状态" in e and "implemented" in e for e in errors), errors)

    def test_legacy_uppercase_annotation_status_not_flagged(self):
        """旧文件 gaps 段的大写注解状态（非 registry 枚举）不得误报。"""
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(
                root,
                "contracts/domains/discovery/actions.yaml",
                "actions:\n  contact.create:\n    status: NOT_IMPLEMENTED_IN_G07_BRANCH\n",
            )
            errors = guard.check_domain_mapping(root)
            self.assertFalse(any("权威状态" in e for e in errors), errors)


class ReadmeAuthorityTests(unittest.TestCase):
    def test_missing_readme_fails(self):
        with tempfile.TemporaryDirectory() as td:
            errors = guard.check_readme_authority(Path(td))
            self.assertTrue(any("缺少 contracts/README.md" in e for e in errors))

    def test_real_readme_covers_all_tokens(self):
        errors = guard.check_readme_authority(ROOT)
        self.assertEqual(errors, [])


class EndToEndTests(unittest.TestCase):
    def test_real_repo_full_guard_green(self):
        """真实仓库根目录：含 gen-contract.py --check 漂移子进程，必须 exit 0。"""
        rc = guard.main(["--root", str(ROOT)])
        self.assertEqual(rc, 0)

    def test_main_break_registry_entry_fails_red(self):
        """端到端模拟破坏 registry 条目：main() 必须返回 1 且 stderr 点名重复 id。"""
        with tempfile.TemporaryDirectory() as td:
            root = Path(td)
            write_file(root, "contracts/actions/registry.yaml", VALID_REGISTRY + VALID_REGISTRY)
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc = guard.main(["--root", str(root), "--skip-generated-drift"])
            self.assertEqual(rc, 1)
            self.assertIn("重复 action id", stderr.getvalue())
            self.assertIn("demo.action.one", stderr.getvalue())


if __name__ == "__main__":
    unittest.main(verbosity=2)
