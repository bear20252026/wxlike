import importlib.util
import pathlib
import tempfile
import unittest
from pathlib import Path

ROOT = pathlib.Path(__file__).resolve().parents[3]
SCRIPT = ROOT / "ci/jobs/contract/check_release_evidence.py"


def load():
    spec = importlib.util.spec_from_file_location("check_release_evidence", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


check_release_evidence = load().check_release_evidence


class ReleaseEvidenceTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        readme = self.root / "design/ui-v2/README.md"
        readme.parent.mkdir(parents=True)
        readme.write_text("# design\n\nNOT-RELEASE-EVIDENCE\n", encoding="utf-8")

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def test_clean_tree_passes(self) -> None:
        self.assertEqual(check_release_evidence(self.root), [])

    def test_banner_is_required(self) -> None:
        (self.root / "design/ui-v2/README.md").write_text("# design\n", encoding="utf-8")
        errors = check_release_evidence(self.root)
        self.assertTrue(any("NOT-RELEASE-EVIDENCE" in error for error in errors))

    def test_evidence_cannot_cite_prototype(self) -> None:
        evidence = self.root / "security/release-reviews/evidence/proof.md"
        evidence.parent.mkdir(parents=True)
        evidence.write_text("see design/ui-v2/prototype for the real behaviour\n", encoding="utf-8")
        errors = check_release_evidence(self.root)
        self.assertTrue(any("design prototype" in error for error in errors))


if __name__ == "__main__":
    unittest.main()
