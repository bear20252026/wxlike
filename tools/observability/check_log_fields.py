#!/usr/bin/env python3
"""G16-05（#107）结构化日志字段检查器（E 段）。

对 JSON Lines 日志做可执行检查：

* 每条 JSON 日志必须有时间戳字段（``ts``/``time``/``timestamp`` 之一）与 ``level``；
* 必须至少有一个关联 ID（``request_id``/``operation_id``/``trace_id``/``correlation_id``），
  用于跨服务追踪；
* 非 JSON 行默认只计数（旧文本日志/堆栈续行），``--strict-nonjson`` 时判失败。

无真实日志文件时由 ``ci/run-observability-checks.sh logs`` 标 NOT_RUN；本脚本只在
给定文件时运行。退出码：0 全部满足；1 发现缺字段/非 JSON 违规；2 文件缺失或无法读取。

用法：
    python3 tools/observability/check_log_fields.py FILE [FILE...] [--json] [--strict-nonjson]
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

TIMESTAMP_KEYS = ("ts", "time", "timestamp", "@timestamp")
LEVEL_KEYS = ("level", "severity", "log_level")
CORRELATION_KEYS = ("request_id", "operation_id", "trace_id", "correlation_id", "x-request-id")


def check_file(path: Path, strict_nonjson: bool) -> dict:
    report = {"file": str(path), "json_lines": 0, "non_json_lines": 0,
              "missing": [], "samples": [], "ok": True}
    if not path.is_file():
        report["ok"] = False
        report["error"] = "file missing"
        return report
    with path.open(encoding="utf-8", errors="replace") as fh:
        for lineno, raw in enumerate(fh, 1):
            line = raw.strip()
            if not line:
                continue
            try:
                record = json.loads(line)
            except json.JSONDecodeError:
                report["non_json_lines"] += 1
                if strict_nonjson:
                    report["ok"] = False
                    report["missing"].append(f"L{lineno}: non-JSON line")
                if len(report["samples"]) < 3:
                    report["samples"].append(f"L{lineno}: {line[:120]}")
                continue
            if not isinstance(record, dict):
                report["non_json_lines"] += 1
                continue
            report["json_lines"] += 1
            missing = []
            if not any(k in record for k in TIMESTAMP_KEYS):
                missing.append("timestamp(ts/time/timestamp)")
            if not any(k in record for k in LEVEL_KEYS):
                missing.append("level")
            if not any(k in record for k in CORRELATION_KEYS):
                missing.append("correlation_id(request_id/operation_id/trace_id)")
            if missing:
                report["ok"] = False
                report["missing"].append(f"L{lineno}: missing {', '.join(missing)}")
    return report


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=Path)
    parser.add_argument("--json", action="store_true")
    parser.add_argument("--strict-nonjson", action="store_true")
    args = parser.parse_args(argv)

    reports = [check_file(p, args.strict_nonjson) for p in args.files]
    ok = all(r["ok"] for r in reports)
    if args.json:
        print(json.dumps({"ok": ok, "reports": reports}, ensure_ascii=False, indent=2))
    else:
        for r in reports:
            if r.get("error"):
                print(f"ERROR {r['file']}: {r['error']}", file=sys.stderr)
                continue
            status = "OK " if r["ok"] else "FAIL"
            print(f"{status} {r['file']}: json={r['json_lines']} non_json={r['non_json_lines']}")
            for m in r["missing"][:20]:
                print(f"     {m}")
            for s in r["samples"]:
                print(f"     non-json sample: {s}")
    if any(r.get("error") for r in reports):
        return 2
    return 0 if ok else 1


if __name__ == "__main__":
    raise SystemExit(main())
