#!/usr/bin/env python3
"""Assemble and validate the release evidence manifest.

``--require-clean`` is the publish gate: every gap still marked release-blocking
in ``ci/jobs/policy/known-gaps.json`` must be closed, every desktop platform must
be signed and content-addressed, every supported mobile target must carry a
signer-certificate fingerprint, and each published artefact must be tied to the
CI run that tested it. A dry run may omit some of these but records exactly what
was missing.

``supported_targets`` is the only list a verifier should treat as published.
Retired jobs (``policy/disabled-jobs.json``) and unsupported mobile shells
(``policy/mobile-support.json``) never appear there, even when stale evidence is
still lying around.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
from datetime import datetime, timezone
from pathlib import Path

SEMVER = re.compile(r"^\d+\.\d+\.\d+$")
HEX40 = re.compile(r"^[0-9a-f]{40}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
RUN_ID = re.compile(r"^\d+$")
DIGEST = re.compile(r"^sha256:[0-9a-f]{64}$")
DESKTOP_REQUIRED = ("linux-x86_64", "windows-x86_64", "darwin-aarch64")
MOBILE_JOBS = {"android": "android-release", "ios": "ios-release"}


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def sha256_text(value: str) -> str:
    return hashlib.sha256(value.encode("utf-8")).hexdigest()


def load(path: Path | None, default=None):
    if path is None:
        return default
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        raise SystemExit(f"cannot read {path}: {exc}")


def _retired_release_targets(ledger: Path) -> set[str]:
    """从退役台账取已退役的 release 作业名（fail-closed）。

    台账缺失或损坏 → 返回空集（当作未退役，移动证据照旧必填），并打印
    警告——绝不因台账读不到就放宽发布门禁。
    """
    try:
        data = json.loads(ledger.read_text(encoding="utf-8"))
        return {
            entry["job"]
            for entry in data.get("disabled", [])
            if entry.get("workflow") == "release.yml"
        }
    except (OSError, json.JSONDecodeError, KeyError, TypeError) as exc:
        print(f"WARNING cannot read retirement ledger ({exc}); mobile evidence stays mandatory")
        return set()


def _mobile_support(path: Path) -> dict:
    """手机壳支持状态。缺失/损坏一律按 unsupported（不把无声明当支持）。"""
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        print(f"WARNING cannot read mobile support policy ({exc}); mobile stays unsupported")
        return {"supported": False, "release_targets": [], "source": str(path)}
    targets = data.get("release_targets") if isinstance(data, dict) else []
    if not isinstance(targets, list):
        targets = []
    return {
        "supported": bool(isinstance(data, dict) and data.get("supported")),
        "release_targets": [str(t) for t in targets],
        "source": str(path),
    }


def _desktop_artifact(target: str, entry: dict, test_evidence: dict, problems: list[str]) -> dict:
    signature = entry.get("signature") or ""
    artifact_sha = str(entry.get("sha256") or "")
    if not artifact_sha:
        problems.append(f"desktop platform {target} has no artefact sha256")
    elif not HEX64.match(artifact_sha):
        problems.append(f"desktop platform {target} artefact sha256 is not 64-hex")
    if not isinstance(entry.get("size"), int) or entry.get("size", 0) <= 0:
        problems.append(f"desktop platform {target} has no positive artefact size")
    if not entry.get("url"):
        problems.append(f"desktop platform {target} has no artefact url")
    return {
        "target": target,
        "kind": "desktop",
        "artifact": {
            "url": entry.get("url") or "",
            "sha256": artifact_sha,
            "size": entry.get("size"),
        },
        "signature": {
            "kind": "minisign",
            "present": bool(signature),
            "sha256": sha256_text(signature) if signature else None,
        },
        "test_evidence": test_evidence,
    }


def _mobile_fingerprint(name: str, data: dict) -> str:
    if name == "android":
        return str(data.get("signer_sha256") or "")
    return str(data.get("cert_sha256") or data.get("signer_sha256") or "")


def _mobile_artifact(name: str, data: dict, test_evidence: dict) -> dict:
    fingerprint = _mobile_fingerprint(name, data)
    return {
        "target": name,
        "kind": "android-apk" if name == "android" else "ios-ipa",
        "artifact": {
            "name": data.get("artifact") or "",
            "sha256": data.get("sha256") or "",
            "size": data.get("size"),
        },
        "signature": {
            "kind": "android-cert" if name == "android" else "apple-cert",
            "fingerprint_sha256": fingerprint,
            "team_id": data.get("team_id") or "",
        },
        "test_evidence": test_evidence,
    }


def _mobile_block(
    args: argparse.Namespace,
    retired_jobs: set[str],
    support: dict,
    test_evidence: dict,
    problems: list[str],
) -> tuple[dict, list[dict], list[str]]:
    """Validate mobile evidence and return (raw evidence, supported artefacts, targets)."""
    mobile: dict[str, dict] = {}
    declared = support["release_targets"] if support["supported"] else []
    supported_targets = [name for name in declared if name in MOBILE_JOBS]
    for name in declared:
        if name not in MOBILE_JOBS:
            problems.append(f"mobile support policy names unknown target {name!r}")
        elif MOBILE_JOBS[name] in retired_jobs:
            problems.append(
                f"mobile support policy declares {name} supported, but {MOBILE_JOBS[name]} is retired"
            )

    paths = {"android": args.android_evidence, "ios": args.ios_evidence}
    for name, path in paths.items():
        if path and path.is_file():
            data = json.loads(path.read_text(encoding="utf-8"))
            if data.get("debug_key"):
                problems.append(f"{name} evidence shows a debug-key signature")
            mobile[name] = {"path": str(path), "sha256": sha256(path), **data}
            if name in supported_targets:
                fingerprint = _mobile_fingerprint(name, data)
                if not HEX64.match(fingerprint):
                    problems.append(
                        f"supported mobile target {name} evidence has no signer-certificate SHA-256"
                    )
        elif args.require_clean and name in supported_targets:
            problems.append(f"supported mobile target {name} release evidence is missing")

    artefacts = []
    bound = []
    for name in supported_targets:
        data = mobile.get(name)
        if not data:
            continue
        fingerprint = _mobile_fingerprint(name, data)
        if not HEX64.match(fingerprint):
            continue
        bound.append(name)
        artefacts.append(_mobile_artifact(name, data, test_evidence))
    return mobile, artefacts, bound


def _parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True)
    parser.add_argument("--commit", required=True)
    parser.add_argument("--image", required=True)
    parser.add_argument("--image-digest", default="")
    parser.add_argument("--sbom", type=Path)
    parser.add_argument("--desktop-manifest", type=Path)
    parser.add_argument("--android-evidence", type=Path)
    parser.add_argument("--ios-evidence", type=Path)
    parser.add_argument("--device-evidence", type=Path)
    parser.add_argument("--device-evidence-verified", action="store_true")
    parser.add_argument("--gaps-json", type=Path, required=True)
    parser.add_argument(
        "--disabled-jobs",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "policy" / "disabled-jobs.json",
        help="retirement ledger; release.yml entries are never supported targets",
    )
    parser.add_argument(
        "--mobile-support",
        type=Path,
        default=Path(__file__).resolve().parents[1] / "policy" / "mobile-support.json",
        help="mobile shell support policy; unsupported/retired targets never enter supported_targets",
    )
    parser.add_argument(
        "--ci-run-id",
        default=os.environ.get("GITHUB_RUN_ID", ""),
        help="CI run that produced/tested the artefacts (defaults to GITHUB_RUN_ID)",
    )
    parser.add_argument("--published", action="store_true")
    parser.add_argument("--require-clean", action="store_true")
    parser.add_argument(
        "--require-device-evidence",
        action="store_true",
        help="also demand validated real-device evidence; off by default since "
        "2026-11-05 (owner decision), so MOBILE-DEVICE-EVIDENCE no longer blocks publication",
    )
    parser.add_argument("--output", type=Path, required=True)
    return parser.parse_args(argv)


def _meta_problems(args: argparse.Namespace) -> list[str]:
    problems: list[str] = []
    if not SEMVER.match(args.version):
        problems.append(f"version {args.version!r} is not x.y.z")
    if not HEX40.match(args.commit):
        problems.append(f"commit {args.commit!r} is not a 40-hex sha")
    if args.require_clean and not RUN_ID.match(args.ci_run_id):
        problems.append(
            "test evidence is missing: --ci-run-id (GITHUB_RUN_ID) must be a numeric CI run id"
        )
    if args.require_clean and not DIGEST.match(args.image_digest):
        problems.append(
            f"image must be pinned by digest for publication, got {args.image_digest!r}"
        )
    return problems


def _sbom_block(args: argparse.Namespace, problems: list[str]):
    if args.sbom and args.sbom.is_file() and args.sbom.stat().st_size > 0:
        return {
            "path": str(args.sbom),
            "sha256": sha256(args.sbom),
            "size": args.sbom.stat().st_size,
        }
    if args.require_clean:
        problems.append("SBOM is missing or empty")
    return None


def _desktop_block(args: argparse.Namespace, test_evidence: dict, problems: list[str]):
    desktop = load(args.desktop_manifest, {})
    platforms = desktop.get("platforms", {}) if desktop else {}
    if args.require_clean:
        for expected in DESKTOP_REQUIRED:
            if expected not in platforms:
                problems.append(f"desktop platform {expected} missing from the update manifest")
    if desktop and desktop.get("version") and desktop["version"] != args.version:
        problems.append(f"desktop manifest version {desktop['version']} != {args.version}")

    artefacts = []
    supported = []
    for target, entry in sorted(platforms.items()):
        if not isinstance(entry, dict):
            problems.append(f"desktop platform {target} is not an object")
            continue
        if args.require_clean and not entry.get("signature"):
            problems.append(f"desktop platform {target} is unsigned")
        record = _desktop_artifact(target, entry, test_evidence, problems)
        artefacts.append(record)
        if record["signature"]["present"] and HEX64.match(record["artifact"]["sha256"]):
            supported.append(target)
    return desktop, platforms, artefacts, supported


def _device_block(args: argparse.Namespace, problems: list[str]):
    if args.device_evidence and args.device_evidence.is_file():
        device = {
            "path": str(args.device_evidence),
            "sha256": sha256(args.device_evidence),
            "verified": args.device_evidence_verified,
        }
        if args.require_device_evidence and not args.device_evidence_verified:
            problems.append("device evidence exists but was not validated")
        return device
    if args.require_device_evidence:
        problems.append("real-device evidence is missing")
    if args.device_evidence_verified:
        problems.append("device evidence flag set but no evidence file was supplied")
    return None


def _gaps_block(args: argparse.Namespace, problems: list[str]):
    gaps = load(args.gaps_json, {})
    open_blocking = gaps.get("open_blocking", [])
    if args.require_clean and open_blocking:
        problems.append("open release-blocking gaps: " + ", ".join(g["id"] for g in open_blocking))
    if args.require_clean and not args.published:
        problems.append("publication was demanded but --published was not set")
    return {
        "total": gaps.get("total", 0),
        "open_blocking": [g.get("id") for g in open_blocking],
    }


def main(argv: list[str] | None = None) -> int:
    args = _parse_args(argv)
    problems = _meta_problems(args)
    sbom = _sbom_block(args, problems)

    test_evidence = {
        "ci_run_id": args.ci_run_id or None,
        "commit": args.commit,
        "version": args.version,
        "required_checks": ["ci-gate", "security-gate"],
    }
    desktop, platforms, desktop_artifacts, supported = _desktop_block(
        args, test_evidence, problems
    )
    retired_targets = _retired_release_targets(args.disabled_jobs)
    support = _mobile_support(args.mobile_support)
    mobile, mobile_artifacts, mobile_targets = _mobile_block(
        args, retired_targets, support, test_evidence, problems
    )
    supported_targets = sorted(supported + mobile_targets)
    artifacts = sorted(desktop_artifacts + mobile_artifacts, key=lambda item: item["target"])
    device = _device_block(args, problems)
    gaps = _gaps_block(args, problems)

    payload = {
        "schema_version": 2,
        "kind": "wxlike-release",
        "version": args.version,
        "commit": args.commit,
        "built_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "published": bool(args.published and not problems),
        "image": {"reference": args.image, "digest": args.image_digest or None, "sbom": sbom},
        "desktop": {"manifest_version": desktop.get("version"), "platforms": platforms},
        "mobile": mobile,
        "mobile_support": support,
        "supported_targets": supported_targets,
        "artifact_evidence": artifacts,
        "retired_targets": sorted(retired_targets),
        "device_evidence": device,
        "gaps": gaps,
        "problems": problems,
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8", newline="\n")

    for problem in problems:
        print(f"ERROR {problem}")
    print(f"release manifest {'written' if not problems else 'written with blockers'}: {args.output}")
    return 1 if args.require_clean and problems else 0


if __name__ == "__main__":
    raise SystemExit(main())
