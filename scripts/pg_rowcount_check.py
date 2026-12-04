#!/usr/bin/env python3
"""G00-04 演练：独立逐表行数交叉校验（SQLite 源 vs PG 目标 count(*)）。

不依赖导入器自身的 digest 校验，直接对每张计划内表跑两边 count(*)。
DSN 取 --dsn 或 WXLIKE_PG_URL。可选 --run-id 同时核对 import_table.loaded_rows。
只读。退出码 0 = 全部一致。
"""

from __future__ import annotations

import argparse
import json
import os
import sqlite3
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "composition" / "data-import"))

from wximport.plan import build_plan  # noqa: E402


def pg_count(dsn: str, target: str) -> int:
    sql = f'SELECT count(*) FROM "{target}"'
    proc = subprocess.run(
        ["psql", "-X", "-d", dsn, "-At", "-c", sql],
        text=True, capture_output=True, timeout=120,
    )
    if proc.returncode != 0:
        raise RuntimeError(f"pg count failed {target}: {proc.stderr.strip()}")
    return int(proc.stdout.strip() or "0")


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--sqlite", required=True, type=Path)
    ap.add_argument("--dsn", default=os.environ.get("WXLIKE_PG_URL", ""))
    ap.add_argument("--run-id")
    ap.add_argument("--output", type=Path)
    args = ap.parse_args()
    if not args.dsn:
        ap.error("--dsn or WXLIKE_PG_URL required")

    plan = build_plan(args.sqlite)
    conn = sqlite3.connect(f"file:{args.sqlite}?mode=ro", uri=True)
    mismatches = []
    rows = []
    total_sqlite = total_pg = 0
    try:
        for table in plan.tables:
            s_count = conn.execute(f'SELECT count(*) FROM "{table.source}"').fetchone()[0]
            p_count = pg_count(args.dsn, table.target)
            total_sqlite += s_count
            total_pg += p_count
            ok = s_count == p_count
            rows.append({
                "source": table.source, "target": table.target,
                "sqlite_rows": s_count, "pg_rows": p_count, "match": ok,
            })
            if not ok:
                mismatches.append(rows[-1])
    finally:
        conn.close()

    loaded_by_run = {}
    if args.run_id:
        proc = subprocess.run(
            ["psql", "-X", "-d", args.dsn, "-At", "-F", "|", "-c",
             "SELECT source_table, loaded_rows, status FROM import_table "
             f"WHERE run_id={args.run_id!r} ORDER BY source_table"],
            text=True, capture_output=True, timeout=120,
        )
        if proc.returncode != 0:
            raise RuntimeError(proc.stderr)
        for line in proc.stdout.splitlines():
            if line.strip():
                src, loaded, status = line.split("|")
                loaded_by_run[src] = {"loaded_rows": int(loaded), "status": status}

    run_mismatches = []
    if args.run_id:
        for row in rows:
            info = loaded_by_run.get(row["source"])
            if info is None or info["loaded_rows"] != row["pg_rows"] or info["status"] != "verified":
                run_mismatches.append({"source": row["source"], "pg_rows": row["pg_rows"], **(info or {})})

    payload = {
        "ok": not mismatches and not run_mismatches,
        "tables_checked": len(rows),
        "total_sqlite_rows": total_sqlite,
        "total_pg_rows": total_pg,
        "count_mismatches": mismatches,
        "run_id": args.run_id,
        "import_table_mismatches": run_mismatches,
        "tables": rows,
    }
    text = json.dumps(payload, ensure_ascii=False, indent=2)
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(text + "\n", encoding="utf-8")
    print(f"rowcount-check: tables={len(rows)} sqlite={total_sqlite} pg={total_pg} "
          f"mismatches={len(mismatches)} run_mismatches={len(run_mismatches)}")
    return 0 if payload["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
