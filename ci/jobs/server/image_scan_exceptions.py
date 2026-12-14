#!/usr/bin/env python3
"""Materialize the image-vulnerability exception ledger into a Trivy ignore file.

The ledger at ``docs/security/image-vuln-exceptions.json`` is the single source of
truth for "we know about this CVE, it has no upstream fix, and we accept it until
<date>". This script turns it into the ``.trivyignore.yaml`` format Trivy reads:

* only ``CVE + package (+ installed version)`` tuples from the ledger are waived,
  never a whole severity band and never a bare CVE number without a package;
* every waived finding carries the ledger's ``expires_at`` so Trivy itself stops
  honouring the waiver on that date and the finding comes back as a real failure;
* an entry whose ``expires_at`` has already passed fails this step outright, so an
  expired ledger cannot silently keep a red build green.

A missing ledger means "no waivers": the scan stays fully blocking.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from datetime import date, datetime
from pathlib import Path

SEVERITIES = ("CRITICAL", "HIGH")


def die(message: str) -> int:
    print(f"::error::{message}", file=sys.stderr)
    return 1


def parse_day(value: object, where: str) -> date:
    if not isinstance(value, str) or not value.strip():
        raise ValueError(f"{where}: expires_at missing")
    try:
        return datetime.strptime(value.strip(), "%Y-%m-%d").date()
    except ValueError as exc:
        raise ValueError(f"{where}: expires_at {value!r} is not yyyy-mm-dd") from exc


def purl(package: dict, where: str) -> str:
    name = package.get("name")
    version = package.get("installed_version")
    if not isinstance(name, str) or not name:
        raise ValueError(f"{where}: package without name")
    if not isinstance(version, str) or not version:
        raise ValueError(f"{where}: package {name} without installed_version")
    # Debian epoch (``1:2.41.5-...``) never lives in the purl version segment: Trivy
    # normalises it into the ``epoch`` qualifier, so keeping ``1:`` here makes the
    # waiver silently miss every epoch-carrying package (verified against
    # trivy 0.70.0: bsdutils/login findings stayed unfiltered until stripped).
    version = re.sub(r"^\d+:", "", version)
    return f"pkg:deb/debian/{name}@{version}"


def load_entries(ledger: Path, today: date) -> tuple[list[dict], list[str]]:
    document = json.loads(ledger.read_text(encoding="utf-8"))
    entries = document.get("exceptions")
    if not isinstance(entries, list) or not entries:
        raise ValueError("ledger has no 'exceptions' array")
    materialized: list[dict] = []
    expired: list[str] = []
    for index, entry in enumerate(entries):
        where = f"exceptions[{index}]"
        cve = entry.get("cve")
        if not isinstance(cve, str) or not cve.startswith("CVE-"):
            raise ValueError(f"{where}: cve must be a CVE id")
        severity = entry.get("severity")
        if severity not in SEVERITIES:
            raise ValueError(f"{where}: severity {severity!r} is outside the gated set")
        packages = entry.get("packages")
        if not isinstance(packages, list) or not packages:
            raise ValueError(f"{where}: packages must be a non-empty array")
        expires = parse_day(entry.get("expires_at"), where)
        if expires < today:
            expired.append(f"{cve} expired at {expires.isoformat()}")
            continue
        fixed = entry.get("fixed_version")
        if fixed:
            # A fix exists upstream: waiving it would hide a real upgrade we can take.
            raise ValueError(f"{where}: {cve} has fixed_version {fixed!r}; patch the image instead of waiving it")
        statement = f"{entry.get('why_unfixable') or 'no upstream fix'} (owner {entry.get('owner') or 'unassigned'})"
        materialized.append(
            {
                "id": cve,
                "purls": [purl(package, f"{where}.{package.get('name')}") for package in packages],
                "expired_at": expires.isoformat(),
                "statement": statement,
            }
        )
    return materialized, expired


def quote(value: str) -> str:
    return '"' + value.replace('"', "'") + '"'


def render_yaml(entries: list[dict]) -> str:
    if not entries:
        return "vulnerabilities: []\n"
    lines = ["vulnerabilities:"]
    for entry in entries:
        lines.append(f"  - id: {entry['id']}")
        lines.append("    purls:")
        for item in entry["purls"]:
            lines.append(f"      - {quote(item)}")
        lines.append(f"    expired_at: {entry['expired_at']}")
        lines.append(f"    statement: {quote(entry['statement'])}")
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ledger", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--today", default=date.today().isoformat())
    args = parser.parse_args(argv)
    today = parse_day(args.today, "--today")

    if not args.ledger.is_file():
        args.out.write_text("vulnerabilities: []\n", encoding="utf-8")
        print(f"no ledger at {args.ledger}; scan stays fully blocking")
        return 0
    try:
        entries, expired = load_entries(args.ledger, today)
    except ValueError as exc:
        return die(f"exception ledger invalid: {exc}")
    if expired:
        return die(
            "exception ledger has expired entries, renew or delete them: " + "; ".join(expired)
        )
    args.out.write_text(render_yaml(entries), encoding="utf-8")
    waived = sum(len(entry["purls"]) for entry in entries)
    print(f"materialized {len(entries)} CVE(s) / {waived} package finding(s) into {args.out}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
