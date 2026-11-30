"""Release evidence must not cite the design prototype (M-52).

`design/ui-v2/prototype` is a local-state-only visual mock. Marketing copy in
the mock ("live", "fully interactive", red-packet credit without eligibility)
must never be reused as proof that production transport, E2EE, payments or
membership checks exist. This guard keeps the prototype out of the release
evidence directory and pins the non-evidence banner in its README.
"""

from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVIDENCE_DIR = Path("security/release-reviews/evidence")
DESIGN_README = Path("design/ui-v2/README.md")
MARKER = "NOT-RELEASE-EVIDENCE"
SUFFIXES = {".md", ".json", ".txt", ".yaml", ".yml"}


def check_release_evidence(root: Path = ROOT) -> list[str]:
    errors: list[str] = []
    readme = root / DESIGN_README
    if not readme.exists():
        errors.append(f"{DESIGN_README}: missing")
    elif MARKER not in readme.read_text(encoding="utf-8"):
        errors.append(f"{DESIGN_README}: missing {MARKER} banner")
    evidence = root / EVIDENCE_DIR
    if evidence.exists():
        for path in sorted(evidence.rglob("*")):
            if not path.is_file() or path.suffix.lower() not in SUFFIXES:
                continue
            text = path.read_text(encoding="utf-8", errors="replace")
            if "design/ui-v2" in text or "ui-design-v2-source" in text:
                errors.append(f"{path.relative_to(root)}: release evidence cites the design prototype")
    return errors


def main(argv: list[str] | None = None) -> int:
    root = Path(argv[0]) if argv else ROOT
    errors = check_release_evidence(root)
    for error in errors:
        print(f"ERROR {error}", file=sys.stderr)
    print(f"release evidence check: {len(errors)} error(s)")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
