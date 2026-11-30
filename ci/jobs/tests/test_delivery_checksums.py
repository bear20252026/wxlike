"""M-31：delivery checksum 必须按 Git blob 校验，不能被 CRLF checkout 干扰。"""

from __future__ import annotations

import hashlib
import importlib.util
import json
import pathlib
import subprocess
import sys
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "ci/jobs/contract/check_delivery_checksums.py"


def load():
    spec = importlib.util.spec_from_file_location("check_delivery_checksums", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class DeliveryChecksumsTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = pathlib.Path(self.tmp.name)
        subprocess.run(["git", "init", "-q"], cwd=self.repo, check=True)
        subprocess.run(["git", "config", "user.email", "ci@example.invalid"], cwd=self.repo, check=True)
        subprocess.run(["git", "config", "user.name", "ci"], cwd=self.repo, check=True)
        self.rel = pathlib.Path("docs/full-platform-delivery")
        (self.repo / self.rel).mkdir(parents=True)
        self.entry = self.repo / self.rel / "guide.md"
        self.entry.write_text("line one\r\nline two\r\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.repo, check=True)
        subprocess.run(["git", "commit", "-qm", "seed"], cwd=self.repo, check=True)
        self.manifest = self.repo / self.rel / "checksums.json"
        self.write_manifest({"guide.md": self.blob_digest()})

    def tearDown(self):
        self.tmp.cleanup()

    def blob_digest(self):
        raw = subprocess.run(
            ["git", "cat-file", "blob", "HEAD:docs/full-platform-delivery/guide.md"],
            cwd=self.repo, capture_output=True, check=True,
        ).stdout
        return hashlib.sha256(raw).hexdigest()

    def write_manifest(self, data):
        self.manifest.write_text(json.dumps(data, indent=2) + "\n", encoding="utf-8")

    def run_script(self):
        return subprocess.run(
            [sys.executable, str(SCRIPT), "--repo", str(self.repo), "--manifest", str(self.manifest)],
            capture_output=True, text=True,
        )

    def test_clean_tree_uses_blob_not_checkout(self):
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_worktree_only_change_is_not_drift(self):
        self.entry.write_text("checkout rewrote the newline\r\n", encoding="utf-8")
        result = self.run_script()
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_committed_change_is_drift(self):
        self.entry.write_text("real change\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.repo, check=True)
        subprocess.run(["git", "commit", "-qm", "change"], cwd=self.repo, check=True)
        result = self.run_script()
        self.assertEqual(result.returncode, 1)
        self.assertIn("stale guide.md", result.stdout)

    def test_update_rewrites_manifest_for_committed_blob(self):
        self.entry.write_text("real change\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.repo, check=True)
        subprocess.run(["git", "commit", "-qm", "change"], cwd=self.repo, check=True)
        module = load()
        self.assertEqual(module.update(self.repo, self.manifest, "HEAD"), 0)
        self.assertEqual(json.loads(self.manifest.read_text())["guide.md"], self.blob_digest())
        self.assertEqual(self.run_script().returncode, 0)


if __name__ == "__main__":
    unittest.main()
