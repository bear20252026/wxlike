#!/usr/bin/env python3
"""G00-04 演练：切换前 SQLite 一致性快照（VACUUM INTO）+ 回退恢复校验。

真实流程（全部在本地文件上，不碰生产）：
  1. 对切换前源 SQLite 执行 VACUUM INTO 生成一致性快照，记录 sha256；
  2. 记录切换前钱包/流水状态（minor 合计、行数、逐用户余额）；
  3. 复制一份“切换后 live”文件并模拟一次错误写入（改钱包余额 + 插脏流水），
     证明错误状态可被识别；
  4. 用快照覆盖回滚 live 文件，校验：恢复文件 sha256 == 快照 sha256、
     钱包合计/流水行数/逐用户余额全部回到切换前。

VACUUM INTO 是 SQLite 官方一致性快照手段（等价于备份 API 的在线一致性拷贝）。
只读源库之外只写 --snapshot-dir 下的演练文件。退出码 0 = 回滚校验通过。
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import sqlite3
import sys
import time
from pathlib import Path


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def wallet_state(path: Path) -> dict:
    conn = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
    try:
        wallets_n, wallets_sum = conn.execute(
            "SELECT count(*), COALESCE(SUM(balance),0) FROM wallets"
        ).fetchone()
        ledger_n = conn.execute("SELECT count(*) FROM ledger").fetchone()[0]
        per_user = {
            r[0]: int(r[1])
            for r in conn.execute("SELECT user_id, balance FROM wallets ORDER BY user_id")
        }
        ledger_signed = conn.execute(
            "SELECT COALESCE(SUM(CASE WHEN kind IN ('transfer_out','redpacket_out') "
            "THEN -amount ELSE amount END),0) FROM ledger"
        ).fetchone()[0]
    finally:
        conn.close()
    return {
        "wallets_count": int(wallets_n),
        "wallets_sum_minor": int(wallets_sum),
        "ledger_count": int(ledger_n),
        "ledger_signed_sum_minor": int(ledger_signed),
        "per_user_wallet_balance": per_user,
    }


def vacuum_into(source: Path, target: Path) -> None:
    conn = sqlite3.connect(str(source))
    try:
        conn.execute("VACUUM INTO ?", (str(target),))
        conn.commit()
    finally:
        conn.close()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--source", required=True, type=Path, help="切换前源 SQLite 快照")
    ap.add_argument("--snapshot-dir", required=True, type=Path)
    ap.add_argument("--output", type=Path)
    ap.add_argument("--mutate-user", default="u-1001")
    args = ap.parse_args()

    args.snapshot_dir.mkdir(parents=True, exist_ok=True)
    ts = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
    snapshot = args.snapshot_dir / f"pre-cutover-{ts}.db"
    mutated_live = args.snapshot_dir / f"live-after-bad-cutover-{ts}.db"

    # 1. 一致性快照
    vacuum_into(args.source, snapshot)
    snapshot_sha = sha256_file(snapshot)
    source_sha = sha256_file(args.source)

    # 2. 切换前状态（源库与 VACUUM INTO 快照的逻辑状态必须一致；文件字节哈希
    #    因 VACUUM 重排页而可能不同，故一致性以逻辑状态为准）
    source_state = wallet_state(args.source)
    before = wallet_state(snapshot)

    # 3. 模拟切换后错误写入（在副本上，绝不改原始 source）
    shutil.copy2(snapshot, mutated_live)
    conn = sqlite3.connect(str(mutated_live))
    try:
        conn.execute("PRAGMA foreign_keys=OFF")
        conn.execute("UPDATE wallets SET balance = 0 WHERE user_id = ?", (args.mutate_user,))
        conn.execute(
            "INSERT INTO ledger(id,user_id,kind,amount,counterparty,ref_id,memo,created_at) "
            "VALUES (999999, ?, 'fund_in', 1, 'drill', 'bad-cutover', 'simulated bad write', 1796368000000)",
            (args.mutate_user,),
        )
        conn.commit()
    finally:
        conn.close()
    mutated = wallet_state(mutated_live)
    mutated_sha = sha256_file(mutated_live)

    # 4. 回滚：用快照覆盖被污染的 live 文件
    shutil.copy2(snapshot, mutated_live)
    restored_sha = sha256_file(mutated_live)
    restored = wallet_state(mutated_live)

    checks = {
        "snapshot_logical_state_matches_source": before == source_state,
        "mutated_state_differs": mutated["wallets_sum_minor"] != before["wallets_sum_minor"]
                              or mutated["ledger_count"] != before["ledger_count"],
        "restored_file_sha_matches_snapshot": restored_sha == snapshot_sha,
        "restored_wallet_sum": restored["wallets_sum_minor"] == before["wallets_sum_minor"],
        "restored_ledger_count": restored["ledger_count"] == before["ledger_count"],
        "restored_ledger_signed": restored["ledger_signed_sum_minor"] == before["ledger_signed_sum_minor"],
        "restored_per_user": restored["per_user_wallet_balance"] == before["per_user_wallet_balance"],
    }
    ok = all(checks.values())

    payload = {
        "drill": "sqlite-consistent-snapshot-and-rollback",
        "mode": "NON-PRODUCTION LOCAL DRILL — 本地 SQLite 回退演练，非生产割接回滚验收",
        "source": str(args.source.resolve()),
        "source_sha256": source_sha,
        "snapshot": {"path": str(snapshot), "sha256": snapshot_sha, "method": "VACUUM INTO"},
        "source_state": source_state,
        "before_cutover": before,
        "simulated_bad_cutover_live": {
            "path": str(mutated_live), "sha256": mutated_sha, "state": mutated,
            "mutation": f"UPDATE wallets SET balance=0 WHERE user_id={args.mutate_user}; "
                        "INSERT bogus ledger id=999999",
        },
        "after_rollback": {"path": str(mutated_live), "sha256": restored_sha, "state": restored},
        "checks": checks,
        "rollback_ok": ok,
        "production_note": "生产 SQLite/业务库的切换前快照获取、回滚决策人与回滚窗口由 owner: ops/dba 负责；本演练仅证明机制与校验可复现。",
    }
    text = json.dumps(payload, ensure_ascii=False, indent=2)
    if args.output:
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(text + "\n", encoding="utf-8")
    print(text)
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
