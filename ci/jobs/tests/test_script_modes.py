"""M-40：shell 脚本的可执行位必须有 CI 守卫。"""

from __future__ import annotations

import importlib.util
import pathlib
import subprocess
import tempfile
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "ci/jobs/contract/check_script_modes.py"


def load():
    spec = importlib.util.spec_from_file_location("check_script_modes", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class ScriptModesTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.repo = pathlib.Path(self.tmp.name)
        subprocess.run(["git", "init", "-q"], cwd=self.repo, check=True)
        subprocess.run(["git", "config", "user.email", "ci@example.invalid"], cwd=self.repo, check=True)
        subprocess.run(["git", "config", "user.name", "ci"], cwd=self.repo, check=True)
        self.script = self.repo / "run.sh"
        self.script.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        subprocess.run(["git", "add", "."], cwd=self.repo, check=True)
        subprocess.run(["git", "commit", "-qm", "seed"], cwd=self.repo, check=True)

    def tearDown(self):
        self.tmp.cleanup()

    def test_plain_mode_is_rejected(self):
        module = load()
        self.assertEqual(module.check(self.repo), 1)

    def test_executable_mode_passes(self):
        subprocess.run(["git", "update-index", "--chmod=+x", "run.sh"], cwd=self.repo, check=True)
        subprocess.run(["git", "commit", "-qm", "exec"], cwd=self.repo, check=True)
        module = load()
        self.assertEqual(module.check(self.repo), 0)


if __name__ == "__main__":
    unittest.main()
