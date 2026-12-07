#!/usr/bin/env python3
"""G00-05 集成节奏：integration-requests 积压清点脚本（E 段）。

读 ``integration-requests/**/*.{yaml,yml}``（跳过 index），把每个请求文件与
其中嵌套的待办请求（``requests`` / ``root_registration`` / ``cross_group``）
分类为：

* ``PENDING``  —— 明确未处理：requested / pending / blocked / 待执行 /
  applied-pending-ratification / executed-pending-live-evidence 等；
* ``DONE``     —— 已闭环：closed / done / applied / merged / resolved / approved；
* ``REVIEW``   —— 状态词不在已知集合里，不静默归类，交 G00 人工判定。

脚本只做**清点与输出**（默认 exit 0，积压是事实不是脚本错误）；
``--fail-on-backlog`` 时存在 PENDING 才 exit 1，供 CI 门禁使用。
YAML 解析失败的文件记为 PARSE_ERROR 并打印；默认不改变退出码（语料存在
历史坏文件，格式级硬门禁由 ci/jobs/audit/check_integration_requests.py 负责），
``--fail-on-parse-error`` 时才 exit 2。

用法：
    python3 tools/integration-backlog/list_backlog.py [--group G00,G01] [--json] [--fail-on-backlog]
"""

from __future__ import annotations

import argparse
import json
import sys
from collections import defaultdict
from pathlib import Path

try:
    import yaml
except ImportError:  # pragma: no cover - 环境缺 PyYAML 时给出明确原因
    print("ERROR 需要 PyYAML：pip install pyyaml", file=sys.stderr)
    raise SystemExit(2)

ROOT = Path(__file__).resolve().parents[2]
IR_DIR = ROOT / "integration-requests"

DONE_EXACT = {
    "closed", "done", "applied", "merged", "resolved", "approved",
    "complete", "completed", "executed", "shipped", "landed",
}
PENDING_EXACT = {
    "requested", "pending", "open", "blocked", "ready", "wip", "in-progress",
    "pending-registration", "pending-ratification", "pending-review",
    "applied-pending-ratification", "executed-pending-live-evidence",
    "executed-pending-pg-migration", "fragment-built-pending-r1-registration",
    "unblocked_ready", "pending-live-evidence", "pending-pg-migration",
}
PENDING_SUBSTR = (
    "pending", "requested", "blocked", "待执行", "待本 pr", "待 g00",
    "只剩", "未完成", "待合并", "待注册", "待验收",
)
DONE_SUBSTR = ("closed", "merged", "resolved", "applied", "done", "completed")

NESTED_LIST_KEYS = ("requests", "root_registration", "cross_group", "delegation_request")
ITEM_ID_KEYS = ("id", "request_id", "task_id", "kind", "action")
ITEM_TARGET_KEYS = ("target", "owner", "to", "group")


def classify_status(raw: object) -> str:
    if raw is None:
        return "UNKNOWN"
    text = str(raw).strip()
    if not text:
        return "UNKNOWN"
    low = text.lower()
    if low in DONE_EXACT:
        return "DONE"
    if low in PENDING_EXACT:
        return "PENDING"
    # 中文长句状态：先判完成态，再判待办态，避免"待...已完成"误判。
    if any(token in low for token in DONE_SUBSTR) and not any(
        token in low for token in ("pending", "待", "blocked")
    ):
        return "DONE"
    if any(token in low for token in PENDING_SUBSTR):
        return "PENDING"
    return "REVIEW"


def item_identity(item: dict) -> tuple[str, str]:
    item_id = ""
    for key in ITEM_ID_KEYS:
        value = item.get(key)
        if value:
            item_id = str(value)
            break
    target = ""
    for key in ITEM_TARGET_KEYS:
        value = item.get(key)
        if value:
            target = str(value)
            break
    if not target:
        change = item.get("change")
        if isinstance(change, dict) and change.get("file"):
            target = str(change["file"])
        elif item.get("kind"):
            target = f"kind={item['kind']}"
    return item_id or "<no-id>", target


def scan_file(path: Path) -> dict:
    rel = str(path.relative_to(ROOT))
    try:
        group = path.relative_to(IR_DIR).parts[0]
    except ValueError:
        group = "?"
    result = {"file": rel, "group": group, "file_status": None, "items": [], "parse_error": None}
    try:
        doc = yaml.safe_load(path.read_text(encoding="utf-8"))
    except yaml.YAMLError as exc:
        result["parse_error"] = str(exc).strip().splitlines()[0] if str(exc).strip() else "YAML error"
        return result
    if not isinstance(doc, dict):
        result["parse_error"] = f"top level is {type(doc).__name__}, not mapping"
        return result

    result["file_status"] = classify_status(doc.get("status"))
    for key in NESTED_LIST_KEYS:
        value = doc.get(key)
        if not isinstance(value, list):
            continue
        for item in value:
            if not isinstance(item, dict):
                continue
            item_id, target = item_identity(item)
            status = classify_status(item.get("status"))
            result["items"].append({
                "list": key,
                "id": item_id,
                "target": target,
                "status": status,
                "raw_status": str(item.get("status") or ""),
            })
    return result


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--group", default="", help="逗号分隔，只清点指定组（如 G00,G01,G16）")
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--fail-on-backlog", action="store_true", help="存在 PENDING 时 exit 1")
    parser.add_argument("--fail-on-parse-error", action="store_true", help="存在 YAML 解析错误时 exit 2（默认只报告；格式门禁另由 ci/jobs/audit/check_integration_requests.py 负责）")
    args = parser.parse_args(argv)

    groups_filter = {g.strip().upper() for g in args.group.split(",") if g.strip()}
    files = sorted(p for p in (args.root / "integration-requests").rglob("*.yaml")
                   if p.name != "index.yaml")
    files += sorted(p for p in (args.root / "integration-requests").rglob("*.yml")
                    if p.name != "index.yml")

    scanned = [scan_file(p) for p in files]
    if groups_filter:
        scanned = [s for s in scanned if s["group"].upper() in groups_filter]

    pending_files = [s for s in scanned if s["file_status"] == "PENDING"]
    review_files = [s for s in scanned if s["file_status"] == "REVIEW"]
    parse_errors = [s for s in scanned if s["parse_error"]]
    pending_items = [it for s in scanned for it in s["items"] if it["status"] == "PENDING"]
    review_items = [it for s in scanned for it in s["items"] if it["status"] == "REVIEW"]

    by_group: dict[str, dict] = defaultdict(lambda: {"files": 0, "pending_files": 0, "pending_items": 0})
    for s in scanned:
        g = by_group[s["group"]]
        g["files"] += 1
        if s["file_status"] == "PENDING":
            g["pending_files"] += 1
        g["pending_items"] += sum(1 for it in s["items"] if it["status"] == "PENDING")

    if args.json:
        print(json.dumps({
            "scanned_files": len(scanned),
            "pending_files": len(pending_files),
            "pending_items": len(pending_items),
            "review_files": len(review_files),
            "review_items": len(review_items),
            "parse_errors": [{"file": s["file"], "error": s["parse_error"]} for s in parse_errors],
            "by_group": dict(by_group),
            "files": scanned,
        }, ensure_ascii=False, indent=2))
    else:
        print(f"集成请求积压清点：扫描 {len(scanned)} 个文件；"
              f"文件级未处理 {len(pending_files)}，嵌套请求未处理 {len(pending_items)}，"
              f"待人工判定 {len(review_files) + len(review_items)}，解析错误 {len(parse_errors)}")
        print("按组：" + "；".join(
            f"{g}=文件{v['files']}/待办文件{v['pending_files']}/待办请求{v['pending_items']}"
            for g, v in sorted(by_group.items())))
        if pending_files:
            print("\n== 文件级未处理 ==")
            for s in pending_files:
                print(f"[PENDING] {s['file']}  status={s['file_status']}")
        if pending_items:
            print("\n== 嵌套未处理请求 ==")
            for s in scanned:
                for it in s["items"]:
                    if it["status"] == "PENDING":
                        print(f"[PENDING] {s['file']} :: {it['list']} {it['id']} -> {it['target'] or '?'} "
                              f"({it['raw_status'] or '无状态字段'})")
        if review_files or review_items:
            print("\n== 待人工判定（状态词未识别，不静默归类） ==")
            for s in review_files:
                print(f"[REVIEW] {s['file']}  status={s['file_status']}")
            for s in scanned:
                for it in s["items"]:
                    if it["status"] == "REVIEW":
                        print(f"[REVIEW] {s['file']} :: {it['list']} {it['id']} raw={it['raw_status']!r}")
        if parse_errors:
            print("\n== 解析错误 ==")
            for s in parse_errors:
                print(f"[PARSE_ERROR] {s['file']}: {s['parse_error']}")
        if not (pending_files or pending_items or review_files or review_items or parse_errors):
            print("无未处理清单。")

    if parse_errors and args.fail_on_parse_error:
        return 2
    if args.fail_on_backlog and (pending_files or pending_items):
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
