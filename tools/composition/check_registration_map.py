#!/usr/bin/env python3
"""G00-03 组合根注册点清单校验器（E 段）。

校验 ``composition/registration-map.json`` 里登记的每一个真实注册位置：

* 清单本身可解析、字段完整、id 唯一；
* ``file`` 相对仓库根真实存在；
* ``status=present`` 的条目，其 ``anchor`` 必须能在文件文本中找到
  （``anchor_regex=true`` 时按正则匹配）——防止清单与真实注册点漂移；
* ``status=pending-*`` 的条目只要求文件存在（锚点待对应 owner 串行注册）。

退出码：0 全部通过；1 发现漂移/缺字段；2 清单无法读取或解析（脚本自身/环境问题）。

用法：
    python3 tools/composition/check_registration_map.py [--root REPO] [--json]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MAP_PATH = ROOT / "composition" / "registration-map.json"
REQUIRED_FIELDS = {"id", "kind", "owner", "file", "anchor", "status", "insert_hint"}
ALLOWED_KINDS = {
    "workspace-member",
    "rust-module",
    "action-arm",
    "ts-action",
    "server-mount",
    "registry-mount",
}
PRESENT_PREFIX = "present"


def check(root: Path) -> tuple[list[str], list[dict]]:
    errors: list[str] = []
    rows: list[dict] = []

    if not MAP_PATH.is_file():
        return [f"registration map missing: {MAP_PATH.relative_to(root)}"], rows
    try:
        data = json.loads(MAP_PATH.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as exc:
        return [f"registration map unreadable: {exc}"], rows

    points = data.get("registration_points")
    if not isinstance(points, list) or not points:
        return ["registration-map.json: registration_points must be a non-empty list"], rows

    seen_ids: set[str] = set()
    for idx, point in enumerate(points):
        where = f"registration_points[{idx}]"
        if not isinstance(point, dict):
            errors.append(f"{where}: entry must be an object")
            continue
        missing = REQUIRED_FIELDS - point.keys()
        if missing:
            errors.append(f"{where}: missing fields {sorted(missing)}")
            continue
        pid = str(point["id"])
        if pid in seen_ids:
            errors.append(f"{where}: duplicate id {pid!r}")
        seen_ids.add(pid)

        kind = str(point["kind"])
        if kind not in ALLOWED_KINDS:
            errors.append(f"{pid}: unknown kind {kind!r} (allowed: {sorted(ALLOWED_KINDS)})")

        rel_file = str(point["file"])
        file_path = root / rel_file
        if not file_path.exists():
            errors.append(f"{pid}: registered file does not exist: {rel_file}")
            rows.append({"id": pid, "status": "MISSING_FILE", "file": rel_file})
            continue

        status = str(point["status"])
        anchor = str(point["anchor"])
        if status.startswith(PRESENT_PREFIX):
            try:
                text = file_path.read_text(encoding="utf-8", errors="replace")
            except OSError as exc:
                errors.append(f"{pid}: cannot read {rel_file}: {exc}")
                continue
            if point.get("anchor_regex"):
                try:
                    found = re.search(anchor, text) is not None
                except re.error as exc:
                    errors.append(f"{pid}: invalid anchor regex {anchor!r}: {exc}")
                    found = False
            else:
                found = anchor in text
            if not found:
                errors.append(
                    f"{pid}: status=present but anchor {anchor!r} not found in {rel_file}"
                )
                rows.append({"id": pid, "status": "ANCHOR_DRIFT", "file": rel_file})
            else:
                rows.append({"id": pid, "status": "OK", "file": rel_file, "owner": point["owner"]})
        else:
            rows.append({"id": pid, "status": status.upper(), "file": rel_file, "owner": point["owner"]})

    return errors, rows


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--json", action="store_true", help="emit machine-readable report")
    args = parser.parse_args(argv)

    errors, rows = check(args.root)
    if args.json:
        print(json.dumps({"ok": not errors, "errors": errors, "points": rows}, ensure_ascii=False, indent=2))
    else:
        for row in rows:
            print(f"[{row['status']}] {row['id']} -> {row['file']}")
        for err in errors:
            print(f"ERROR {err}", file=sys.stderr)
        print(f"registration-map: {len(rows) - len(errors)}/{len(rows)} points consistent")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
