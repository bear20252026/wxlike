#!/usr/bin/env python3
"""依赖锁扫描面：登记的锁必须存在，发现的锁必须登记。"""

from __future__ import annotations

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
sys.path.insert(0, str(Path(__file__).resolve().parent))

from fixture import FakeRepo  # noqa: E402
from sourceaudit import inventory  # noqa: E402
from sourceaudit.util import DataError  # noqa: E402


class LockInventoryTest(unittest.TestCase):
    def setUp(self) -> None:
        self.repo = FakeRepo()

    def tearDown(self) -> None:
        self.repo.cleanup()

    def test_minimal_repo_covers_registered_locks(self) -> None:
        inventory.validate(self.repo.root)
        self.assertIn("packages/mini-sdk/package-lock.json", inventory.registered_locks())

    def test_new_product_lock_must_be_registered(self) -> None:
        self.repo.write_json("packages/new-sdk/package-lock.json", {"packages": {}})
        with self.assertRaises(DataError) as caught:
            inventory.validate(self.repo.root)
        self.assertIn("packages/new-sdk/package-lock.json", str(caught.exception))

    def test_missing_registered_lock_blocks(self) -> None:
        self.repo.rm("packages/mini-sdk/package-lock.json")
        with self.assertRaises(DataError) as caught:
            inventory.validate(self.repo.root)
        self.assertIn("登记的锁文件不存在：packages/mini-sdk/package-lock.json", str(caught.exception))

    def test_independent_security_workspace_is_exempt(self) -> None:
        path = self.repo.root / "tests/security/Cargo.lock"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("version = 3\n", encoding="utf-8")
        self.assertNotIn("tests/security/Cargo.lock", inventory.discover_locks(self.repo.root))
        inventory.validate(self.repo.root)

    def test_node_modules_and_target_are_pruned(self) -> None:
        for rel in (
            "apps/desktop-web/node_modules/foo/package-lock.json",
            "target/package-lock.json",
        ):
            self.repo.write_json(rel, {"packages": {}})
        self.assertNotIn(
            "apps/desktop-web/node_modules/foo/package-lock.json",
            inventory.discover_locks(self.repo.root),
        )
        self.assertNotIn("target/package-lock.json", inventory.discover_locks(self.repo.root))

    def test_no_dart_lock_is_registered(self) -> None:
        """Dart/Flutter 已彻底删除：扫描面不再登记任何 pubspec.lock。"""
        registered = inventory.registered_locks()
        self.assertFalse(any(path.endswith("pubspec.lock") for path in registered))
        inventory.validate(self.repo.root)


if __name__ == "__main__":
    unittest.main()
