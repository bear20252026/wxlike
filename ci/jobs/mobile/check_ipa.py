#!/usr/bin/env python3
"""Validate a signed IPA and emit evidence.

The IPA is opened as a zip: the app's Info.plist supplies the version, and
``codesign`` on the extracted app supplies the signing authority, team id and
leaf-certificate fingerprint. A debug, ad-hoc or enterprise-mismatched
signature is rejected for release.

Release builds should pass ``--expected-cert-sha256`` and ``--expected-team-id``
so a valid-but-wrong signing identity cannot silently publish: the fingerprint
is extracted from the same ``codesign`` bundle the installer will trust, not
copied from an out-of-band note.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import plistlib
import re
import shutil
import subprocess
import tempfile
import zipfile
from pathlib import Path

CERT_SHA256_RE = re.compile(r"SHA256 Fingerprint=([0-9A-Fa-f:]+)")
TEAM_ID_RE = re.compile(r"^TeamIdentifier=(.+)$", re.MULTILINE)


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def normalize_fingerprint(value: str) -> str:
    return value.replace(":", "").replace(" ", "").lower()


def parse_team_id(details: str) -> str:
    match = TEAM_ID_RE.search(details)
    return match.group(1).strip() if match else ""


def parse_cert_fingerprint(details: str) -> str:
    match = CERT_SHA256_RE.search(details)
    return normalize_fingerprint(match.group(1)) if match else ""


def cert_fingerprint(app: Path, details: str) -> str:
    """Leaf-certificate SHA-256 from the app's embedded signature.

    ``codesign --extract-certificates`` writes ``<prefix>0`` (leaf), ``<prefix>1``
    (intermediate), ...; hashing the leaf with ``openssl`` keeps the evidence
    independent of the human-readable Authority line.
    """
    found = parse_cert_fingerprint(details)
    if found:
        return found
    openssl = shutil.which("openssl")
    if not openssl:
        return ""
    with tempfile.TemporaryDirectory() as tmp:
        prefix = Path(tmp, "cert")
        extracted = subprocess.run(
            ["codesign", "-d", "--extract-certificates", str(prefix), str(app)],
            capture_output=True,
            text=True,
        )
        leaf = Path(f"{prefix}0")
        if extracted.returncode != 0 or not leaf.is_file():
            return ""
        result = subprocess.run(
            [openssl, "x509", "-inform", "DER", "-in", str(leaf), "-noout", "-fingerprint", "-sha256"],
            capture_output=True,
            text=True,
        )
        if result.returncode != 0:
            return ""
        return parse_cert_fingerprint(result.stdout + result.stderr)


def _inspect_signature(app: Path) -> tuple[str, str, str]:
    """Run codesign once and return (authority, team_id, leaf fingerprint)."""
    codesign = subprocess.run(
        ["codesign", "-dv", "--verbose=4", str(app)],
        capture_output=True,
        text=True,
    )
    details = codesign.stdout + codesign.stderr
    if codesign.returncode != 0:
        raise SystemExit(f"codesign could not read the signature: {details.strip()}")
    if "Authority=Apple Distribution" not in details and "Authority=iPhone Distribution" not in details:
        raise SystemExit(f"IPA is not distribution-signed:\n{details.strip()}")
    authority = next(
        (line.split("=", 1)[1] for line in details.splitlines() if line.startswith("Authority=")),
        "",
    )
    return authority, parse_team_id(details), cert_fingerprint(app, details)


def _pin_identity(args: argparse.Namespace, team_id: str, fingerprint: str) -> None:
    if args.expected_cert_sha256:
        expected = normalize_fingerprint(args.expected_cert_sha256)
        if not fingerprint:
            raise SystemExit("codesign/openssl produced no signing-certificate SHA-256")
        if fingerprint != expected:
            raise SystemExit(
                f"IPA signer fingerprint {fingerprint} does not match expected {expected}"
            )
    if args.expected_team_id:
        expected_team = args.expected_team_id.strip()
        if not team_id:
            raise SystemExit("codesign produced no TeamIdentifier")
        if team_id != expected_team:
            raise SystemExit(f"IPA TeamIdentifier {team_id} does not match expected {expected_team}")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--ipa", type=Path, required=True)
    parser.add_argument("--expected-version", required=True)
    parser.add_argument(
        "--expected-cert-sha256",
        help="expected leaf signing certificate SHA-256; release builds must match this pinned fingerprint",
    )
    parser.add_argument(
        "--expected-team-id",
        help="expected Apple Team ID; release builds must match this pinned identity",
    )
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args(argv)

    if not args.ipa.is_file():
        raise SystemExit(f"IPA missing: {args.ipa}")

    with tempfile.TemporaryDirectory() as tmp:
        with zipfile.ZipFile(args.ipa) as archive:
            infos = [name for name in archive.namelist() if name.startswith("Payload/") and name.endswith(".app/Info.plist")]
            if len(infos) != 1:
                raise SystemExit(f"expected exactly one Payload/*.app/Info.plist, found {infos}")
            info_name = infos[0]
            info = plistlib.loads(archive.read(info_name))
            app_name = info_name.split("/")[1]
            archive.extractall(tmp)

        version = str(info.get("CFBundleShortVersionString", ""))
        build = str(info.get("CFBundleVersion", ""))
        if version != args.expected_version:
            raise SystemExit(f"IPA version {version} does not match expected {args.expected_version}")
        if not build:
            raise SystemExit("IPA has no CFBundleVersion")

        app = Path(tmp, "Payload", app_name)
        authority, team_id, fingerprint = _inspect_signature(app)
        _pin_identity(args, team_id, fingerprint)

        evidence = {
            "artifact": args.ipa.name,
            "sha256": sha256(args.ipa),
            "size": args.ipa.stat().st_size,
            "version": version,
            "build": build,
            "bundle_id": info.get("CFBundleIdentifier", ""),
            "authority": authority,
            "team_id": team_id,
            "signer_sha256": fingerprint,
            "distribution_signed": True,
        }
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(evidence, indent=2) + "\n", encoding="utf-8", newline="\n")
        print(
            f"IPA {args.ipa.name} version={version}+{build} authority={authority} "
            f"team={team_id or '-'} signer_sha256={fingerprint or '-'} sha256={evidence['sha256']}"
        )
        return 0


if __name__ == "__main__":
    raise SystemExit(main())
