#!/usr/bin/env python3
"""G00-04 PG 生产化演练：钱包/账本三方对账 + 分录守恒。

三方口径（全部为 BIGINT 最小货币单位 minor，CNY/2）：
  A. SQLite 源：wallets.balance 合计；ledger 按 M013 符号约定的带符号合计。
  B. PG 目标：wallet_balances 视图合计（钱包账户分录实时聚合）。
  C. 账本分录汇总：ledger_entries 中钱包账户侧合计；以及全部分录合计。

守恒断言：
  1. 全局借贷平衡：SUM(ledger_entries.amount_minor) = 0（每笔 journal 两条分录）。
  2. 每笔 journal 借贷合计 = 0（无不平衡 journal）。
  3. 钱包余额 = 该钱包账户分录净额（wallet_balances.balance = SUM(entries)）。
  4. SQLite 钱包合计 = SQLite 带符号流水合计 = PG 钱包视图 = PG 钱包侧分录。

只读：不写 PG、不写 SQLite。DSN 取 --dsn 或 WXLIKE_PG_URL。
退出码 0 = 全部断言通过；非 0 = 存在差额/不平衡。
"""

from __future__ import annotations

import argparse
import json
import os
import sqlite3
import subprocess
import sys
from pathlib import Path

NEGATIVE_KINDS = {"transfer_out", "redpacket_out"}


def psql_scalar(dsn: str, sql: str) -> int:
    cmd = ["psql", "-X", "-d", dsn, "-At", "-c", sql]
    proc = subprocess.run(cmd, text=True, capture_output=True, timeout=120)
    if proc.returncode != 0:
        raise RuntimeError(f"psql failed rc={proc.returncode}: {proc.stderr.strip()}\nSQL: {sql}")
    out = proc.stdout.strip()
    return int(out) if out not in ("", "NULL") else 0


def psql_rows(dsn: str, sql: str) -> list[tuple]:
    cmd = ["psql", "-X", "-d", dsn, "-At", "-F", "|", "-c", sql]
    proc = subprocess.run(cmd, text=True, capture_output=True, timeout=120)
    if proc.returncode != 0:
        raise RuntimeError(f"psql failed rc={proc.returncode}: {proc.stderr.strip()}\nSQL: {sql}")
    rows = []
    for line in proc.stdout.splitlines():
        if not line:
            continue
        parts = line.split("|")
        rows.append(tuple(parts))
    return rows


def sqlite_sums(path: Path) -> dict:
    conn = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    try:
        wallets_sum = conn.execute("SELECT COALESCE(SUM(balance),0) FROM wallets").fetchone()[0]
        wallets_n = conn.execute("SELECT count(*) FROM wallets").fetchone()[0]
        ledger_n = conn.execute("SELECT count(*) FROM ledger").fetchone()[0]
        ledger_signed = conn.execute(
            "SELECT COALESCE(SUM(CASE WHEN kind IN ('transfer_out','redpacket_out') "
            "THEN -amount ELSE amount END),0) FROM ledger"
        ).fetchone()[0]
        per_user = {
            r[0]: {"wallet_balance": int(r[1]), "ledger_signed": int(r[2])}
            for r in conn.execute(
                "SELECT w.user_id, w.balance, "
                "COALESCE((SELECT SUM(CASE WHEN l.kind IN ('transfer_out','redpacket_out') "
                "THEN -l.amount ELSE l.amount END) FROM ledger l WHERE l.user_id=w.user_id),0) "
                "FROM wallets w ORDER BY w.user_id"
            )
        }
    finally:
        conn.close()
    return {
        "wallets_count": wallets_n,
        "wallets_sum_minor": int(wallets_sum),
        "ledger_count": ledger_n,
        "ledger_signed_sum_minor": int(ledger_signed),
        "per_user": per_user,
    }


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--sqlite", required=True, type=Path)
    ap.add_argument("--dsn", default=os.environ.get("WXLIKE_PG_URL", ""))
    ap.add_argument("--output", type=Path)
    args = ap.parse_args()
    if not args.dsn:
        ap.error("--dsn or WXLIKE_PG_URL required")

    src = sqlite_sums(args.sqlite)

    pg = {
        "wallet_balances_sum_minor": psql_scalar(
            args.dsn, "SELECT COALESCE(SUM(balance),0) FROM wallet_balances"),
        "wallet_balances_count": psql_scalar(
            args.dsn, "SELECT count(*) FROM wallet_balances"),
        "wallet_entries_sum_minor": psql_scalar(
            args.dsn,
            "SELECT COALESCE(SUM(e.amount_minor),0) FROM ledger_entries e "
            "JOIN ledger_accounts a ON a.name=e.account WHERE a.kind='wallet'"),
        "clearing_entries_sum_minor": psql_scalar(
            args.dsn,
            "SELECT COALESCE(SUM(e.amount_minor),0) FROM ledger_entries e "
            "JOIN ledger_accounts a ON a.name=e.account WHERE a.kind='clearing'"),
        "all_entries_sum_minor": psql_scalar(
            args.dsn, "SELECT COALESCE(SUM(amount_minor),0) FROM ledger_entries"),
        "entries_count": psql_scalar(args.dsn, "SELECT count(*) FROM ledger_entries"),
        "journals_count": psql_scalar(args.dsn, "SELECT count(*) FROM ledger_journals"),
        "unbalanced_journals": psql_scalar(
            args.dsn,
            "SELECT count(*) FROM (SELECT journal_id FROM ledger_entries "
            "GROUP BY journal_id HAVING SUM(amount_minor) <> 0) z"),
        "wallet_accounts_count": psql_scalar(
            args.dsn, "SELECT count(*) FROM ledger_accounts WHERE kind='wallet'"),
    }

    # 每个钱包账户：视图余额 vs 分录净额
    per_wallet_pg = {}
    for user, bal, net in psql_rows(
        args.dsn,
        "SELECT a.owner_id, COALESCE(SUM(e.amount_minor),0), "
        "COALESCE((SELECT balance FROM wallet_balances w WHERE w.user_id=a.owner_id),0) "
        "FROM ledger_accounts a LEFT JOIN ledger_entries e ON e.account=a.name "
        "WHERE a.kind='wallet' AND a.owner_id<>'' GROUP BY a.owner_id ORDER BY a.owner_id"
    ):
        per_wallet_pg[user] = {"entries_net": int(bal), "view_balance": int(net)}

    wallet_mismatches = []
    for user, detail in per_wallet_pg.items():
        if detail["entries_net"] != detail["view_balance"]:
            wallet_mismatches.append({"user_id": user, **detail})

    # 三方差额
    a = src["wallets_sum_minor"]
    b = pg["wallet_balances_sum_minor"]
    c = pg["wallet_entries_sum_minor"]
    d = src["ledger_signed_sum_minor"]
    diffs = {
        "sqlite_wallets_minus_pg_wallet_view": a - b,
        "sqlite_wallets_minus_pg_wallet_entries": a - c,
        "pg_wallet_view_minus_pg_wallet_entries": b - c,
        "sqlite_wallets_minus_sqlite_ledger_signed": a - d,
        # 注：all_entries 含清算账户（-b），全局合计为 0 是守恒断言，不是三方差额。
        "pg_wallet_side_plus_clearing_side": c + pg["clearing_entries_sum_minor"],
    }

    # 逐用户三方（SQLite 钱包 / SQLite 流水 / PG 视图）
    per_user = []
    for user in sorted(set(src["per_user"]) | set(per_wallet_pg)):
        s = src["per_user"].get(user, {"wallet_balance": None, "ledger_signed": None})
        p = per_wallet_pg.get(user, {"entries_net": None, "view_balance": None})
        per_user.append({
            "user_id": user,
            "sqlite_wallet_balance": s["wallet_balance"],
            "sqlite_ledger_signed": s["ledger_signed"],
            "pg_wallet_view": p["view_balance"],
            "pg_wallet_entries_net": p["entries_net"],
            "diff": (s["wallet_balance"] if s["wallet_balance"] is not None else 0)
                    - (p["view_balance"] if p["view_balance"] is not None else 0),
        })

    checks = {
        "three_way_equal": (a == b == c == d),
        "global_entries_balance_zero": pg["all_entries_sum_minor"] == 0,
        "every_journal_balanced": pg["unbalanced_journals"] == 0,
        "wallet_balance_equals_entries_net": len(wallet_mismatches) == 0,
        "clearing_is_counterpart": pg["clearing_entries_sum_minor"] == -b,
        "per_user_consistent": all(row["diff"] == 0 for row in per_user),
    }
    ok = all(checks.values())

    payload = {
        "ok": ok,
        "currency": "CNY",
        "unit": "minor (CNY/2, BIGINT)",
        "sqlite_source": src,
        "pg_target": pg,
        "three_way_minor": {
            "A_sqlite_wallets_sum": a,
            "B_pg_wallet_balances_view_sum": b,
            "C_pg_wallet_entries_sum": c,
            "D_sqlite_ledger_signed_sum": d,
        },
        "diffs_minor": diffs,
        "checks": checks,
        "wallet_mismatches": wallet_mismatches,
        "per_user": per_user,
    }
    text = json.dumps(payload, ensure_ascii=False, indent=2)
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(text + "\n", encoding="utf-8")
    print(text)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
