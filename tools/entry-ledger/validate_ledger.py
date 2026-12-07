#!/usr/bin/env python3
"""G00-01 入口总账 / 范围冻结校验器（E 段）。

把 ``composition/entries.json``（346 条入口底册）与：

* ``contracts/common/entries.schema.json`` 的冻结字段要求；
* ``composition/platform-matrix.json`` 的能力类 × 平台支持矩阵；
* ``docs/full-platform-delivery/entry_seed.csv`` 的 331 个种子；

做可执行对账。这是 G00-01「入口 ID 唯一、产品入口无未分配项、map 枚举有记录、
unsupported 能力必须有替代路径」的离线门禁；与 ci/jobs/contract/check_contracts.py
的 registry 检查互补（后者在 CI 里跑，本脚本是 G00 冻结动作的独立入口，额外校验
平台矩阵替代路径）。

退出码：0 通过；1 发现冻结违规；2 输入文件缺失/无法解析。
只依赖标准库。

用法：
    python3 tools/entry-ledger/validate_ledger.py [--root REPO] [--json]
"""

from __future__ import annotations

import argparse
import csv
import json
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
ENTRIES = ROOT / "composition" / "entries.json"
MATRIX = ROOT / "composition" / "platform-matrix.json"
SEED_CSV = ROOT / "docs" / "full-platform-delivery" / "entry_seed.csv"

REQUIRED_ENTRY_FIELDS = {
    "entry_id", "scope", "platform_design", "page_id", "component",
    "interaction_kind", "source", "handler_class", "action_id", "action_kind",
    "capabilities", "states", "test_id", "owners", "provenance", "review_status",
}
REQUIRED_STATE_KEYS = {
    "success", "empty_result", "param_error", "unauthorized",
    "timeout_or_offline", "cancel", "write_idempotency_required",
}
REVIEW_STATES = {"owner_confirmed", "requires_domain_review", "requires_ui_review"}
SCOPES = {"product", "showcase"}
PLATFORMS = {"desktop_design", "mobile_design", "showcase"}
ENTRY_ID_RE = re.compile(r"^ENT-(SEED-\d{4}|NH-[A-Z0-9-]+)$")


def load_json(path: Path) -> object:
    return json.loads(path.read_text(encoding="utf-8"))


def validate(root: Path) -> tuple[list[str], list[str], dict]:
    errors: list[str] = []
    notes: list[str] = []
    summary: dict = {"entries": 0, "product": 0, "showcase": 0, "matrix_classes": 0}

    if not ENTRIES.is_file():
        return [f"missing {ENTRIES.relative_to(root)}"], notes, summary
    data = load_json(ENTRIES)
    if not isinstance(data, dict) or not isinstance(data.get("entries"), list):
        return ["entries.json: top-level must be an object with entries[]"], notes, summary
    rows = data["entries"]
    summary["entries"] = len(rows)

    if data.get("contract_version") != "entries-v1":
        errors.append(f"entries.json contract_version={data.get('contract_version')!r}, want entries-v1")
    counts = data.get("counts") or {}
    if counts.get("total") not in (None, len(rows)):
        errors.append(f"counts.total={counts.get('total')} != actual {len(rows)}")

    matrix_classes: set[str] = set()
    matrix_platforms: set[str] = set()
    if MATRIX.is_file():
        matrix = load_json(MATRIX)
        if isinstance(matrix, dict):
            matrix_platforms = set((matrix.get("platforms") or {}).keys())
            classes = matrix.get("classes") or {}
            if isinstance(classes, dict):
                matrix_classes = set(classes.keys())
                summary["matrix_classes"] = len(matrix_classes)
                # 矩阵自身：每个 unsupported 平台必须给替代路径（G00-01 验收硬要求）。
                for cls, spec in classes.items():
                    if not isinstance(spec, dict):
                        errors.append(f"platform-matrix class {cls!r} must be an object")
                        continue
                    for platform, cell in spec.items():
                        if not isinstance(cell, dict):
                            continue
                        if cell.get("supported") is False and not str(cell.get("alternative_path", "")).strip():
                            errors.append(
                                f"platform-matrix {cls}/{platform}: supported=false 但缺 alternative_path"
                            )
    else:
        errors.append(f"missing {MATRIX.relative_to(root)}")

    ids: list[str] = []
    seed_ids_registered: list[str] = []
    for idx, row in enumerate(rows):
        where = f"entries[{idx}]"
        if not isinstance(row, dict):
            errors.append(f"{where}: entry must be an object")
            continue
        missing = REQUIRED_ENTRY_FIELDS - row.keys()
        if missing:
            errors.append(f"{where} ({row.get('entry_id', '?')}): missing {sorted(missing)}")
        eid = str(row.get("entry_id", ""))
        ids.append(eid)
        if not ENTRY_ID_RE.match(eid):
            errors.append(f"{where}: bad entry_id {eid!r}")
        if row.get("scope") not in SCOPES:
            errors.append(f"{eid}: invalid scope {row.get('scope')!r}")
        else:
            summary["product" if row["scope"] == "product" else "showcase"] += 1
        if row.get("platform_design") not in PLATFORMS:
            errors.append(f"{eid}: invalid platform_design {row.get('platform_design')!r}")
        if row.get("review_status") not in REVIEW_STATES:
            errors.append(f"{eid}: invalid review_status {row.get('review_status')!r}")

        owners = row.get("owners") or {}
        if not isinstance(owners, dict) or not owners.get("domain") or not owners.get("ui"):
            errors.append(f"{eid}: owners.domain and owners.ui are required")

        states = row.get("states") or {}
        if not isinstance(states, dict):
            errors.append(f"{eid}: states must be an object")
        else:
            missing_states = REQUIRED_STATE_KEYS - states.keys()
            if missing_states:
                errors.append(f"{eid}: states missing {sorted(missing_states)}")

        action_id = str(row.get("action_id", ""))
        test_id = str(row.get("test_id", ""))
        if row.get("scope") == "product":
            if not action_id or action_id.startswith("TO_"):
                errors.append(f"{eid}: product entry has no frozen action_id ({action_id!r})")
            if not test_id or test_id.startswith("TO_"):
                errors.append(f"{eid}: product entry has no test_id ({test_id!r})")
        elif not test_id or test_id.startswith("TO_"):
            errors.append(f"{eid}: showcase entry has no test_id ({test_id!r})")

        caps = row.get("capabilities") or {}
        cls = caps.get("capability_class") if isinstance(caps, dict) else None
        if cls and matrix_classes and cls not in matrix_classes:
            errors.append(f"{eid}: capability_class {cls!r} not in platform-matrix classes")

        seed_id = row.get("seed_id")
        if seed_id:
            seed_ids_registered.append(str(seed_id))

    dupes = [k for k, n in Counter(ids).items() if k and n > 1]
    if dupes:
        errors.append(f"duplicate entry_id: {dupes[:8]}")

    if SEED_CSV.is_file():
        with SEED_CSV.open(encoding="utf-8", newline="") as fh:
            seed_rows = list(csv.DictReader(fh))
        seed_ids = {r.get("entry_id", "") for r in seed_rows if r.get("entry_id")}
        missing_seeds = sorted(seed_ids - set(seed_ids_registered))
        if missing_seeds:
            errors.append(f"seed ids not registered in entries.json: {missing_seeds[:8]} (+{max(0, len(missing_seeds) - 8)})")
        notes.append(f"seed csv rows={len(seed_rows)}; registered seed_id={len(set(seed_ids_registered))}")
    else:
        errors.append(f"missing {SEED_CSV.relative_to(root)}")

    notes.append(f"entries={len(rows)} product={summary['product']} showcase={summary['showcase']}")
    if matrix_platforms:
        notes.append(f"matrix platforms={sorted(matrix_platforms)} classes={summary['matrix_classes']}")
    return errors, notes, summary


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    errors, notes, summary = validate(args.root)
    if args.json:
        print(json.dumps({"ok": not errors, "errors": errors, "notes": notes, "summary": summary}, ensure_ascii=False, indent=2))
    else:
        for note in notes:
            print(f"NOTE {note}")
        for err in errors:
            print(f"ERROR {err}", file=sys.stderr)
        print(f"entry-ledger: {len(errors)} error(s)")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
