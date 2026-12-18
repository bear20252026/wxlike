"""Build a deterministic, reviewable table plan before any row is copied."""

from __future__ import annotations

import argparse
import json
import sys
from dataclasses import asdict
from pathlib import Path

from .model import ImportPlan, SourceTable, TablePlan
from .sqlite_source import (
    data_version,
    file_sha256,
    list_tables,
    open_readonly,
    source_table,
)

# Money is not a plain row copy: M013 derives ledger accounts from immutable
# entries. Copying `wallets`/`ledger` directly would create a second balance
# source and defeat the reconciliation. Everything else defaults to a same-name
# copy; the PG catalog check later decides whether the target is a table or a
# writable compatibility view.
DEFAULT_SKIP = {
    "wallets": "M013 derives ledger_accounts from immutable ledger entries",
    "ledger": "M013 replays ledger entries into journals, never copies rows",
    # M017 moved the sid sidecar to `identity_session_meta` and copied the old
    # rows into it. The legacy SQLite table is kept for compatibility, but
    # copying both would write the same PostgreSQL table twice and make the
    # second digest meaningless.
    "identity_session_token": "M017 migrated the sid sidecar into identity_session_meta",
    # 以下 6 张表是**本机态**（设备本地），PostgreSQL 侧没有、也不该有对应表；
    # 导入器必须跳过，否则要么造出服务端不该存在的落点，要么把瞬时/临时状态
    # 冒充成服务端真相。
    "local_history_cursor": "device-local read watermark of the local history copy",
    "local_history_message": "device-local offline copy; server truth is the mailbox table",
    "local_history_retention": "device-local retention policy (days/max messages)",
    # 本机视图状态：手动未读基线与"仅本机删除"墓碑，不回写服务端 read_cursor。
    "session_unread_flag": "device-local manual unread baseline; server keeps read_cursor",
    "session_local_delete": "device-local delete tombstones with a recover window",
    # 扫码建票限流是 60s 对齐桶的操作态（过期行由 GC 删除），不是可迁移的用户数据。
    "identity_qr_create_counter": "ephemeral QR rate-limit buckets, expired rows are GC'd",
    # 短信重发冷却同为 60s 对齐操作桶（过期行由 GC 删除），不是可迁移的用户数据；
    # PG 侧由 G02 0011 迁移建表，导入器不做行拷贝。
    "identity_sms_resend_cooldown": "ephemeral SMS resend cooldown buckets, expired rows are GC'd",
}

# 服务端**运行期状态表**（runtime state）：一通电话的实时信令状态机
# （ringing→accepted→declined/hangup/...），由信令域在通话动作时 INSERT/条件
# UPDATE，终态后没有列表/历史读 API；PG 侧没有同名落点（PG 通话历史是异名异构
# 的 G09 `calls` 表，由 RTC 侧 CallRecordSink 写）。它不是割接行拷贝源：PG 侧
# 信令状态从空开始、新呼叫写 PG，丢失后进行中通话 404、主叫重新发起即自愈。
# 与 DEVICE_LOCAL_TABLES（设备本机态）语义不同，单独登记为服务端运行期清单；
# 三处消费者必须给同一答案：本文件、`crates/platform/src/storage.rs`
# （SERVER_RUNTIME_TABLES）与 `crates/platform/tests/pg_schema_parity.rs`。
# A1 裁决：build_plan 合并本清单；group_mentions 见 DERIVED_PROJECTION_TABLES。
RUNTIME_STATE_TABLES: dict[str, str] = {
    "call_session": (
        "server-side 1v1 call signaling state machine (ringing/accepted/ended); "
        "runtime state for one call with no list/history read API and no PG "
        "same-name landing (PG call history is the separate G09 calls table written "
        "by RTC CallRecordSink); PG signaling starts empty and new calls write PG; "
        "not a plain row-copy source"
    ),
}

# 派生投影/台账（derived projection）：由客户端补写或内部扇出产生的索引，不是
# 裸行拷贝意义上的独立真值。**A1 裁决：group_mentions 保留在导入计划内**——
# PG 同名表已存在（schema/proposals/G05/0003_content_pg_compat.sql），而历史 @
# 提及台账无法从 mailbox 完整重建（普通群消息服务端不解析正文 @），剔除即数据
# 损失。本常量只登记裁决与理由，供 census payload / 单测断言；A1 下 build_plan
# **不**合并它。若未来产品确认不迁历史 @（A2），再把它并入 skip 并同步精确清单。
DERIVED_PROJECTION_TABLES: dict[str, str] = {
    "group_mentions": (
        "derived @-mention ledger written after message submit / mention-all; "
        "kept in the import plan under A1 because the PG landing exists "
        "(G05/0003) and historical mentions cannot be rebuilt from mailbox"
    ),
}


def _validate_reason_map(table_reasons: dict[str, str], label: str) -> None:
    for table, reason in table_reasons.items():
        if not isinstance(table, str) or not table:
            raise ValueError(f"{label}: table name must be a non-empty string")
        if not isinstance(reason, str) or not reason.strip():
            raise ValueError(f"{label}[{table!r}] needs a non-empty reason")


_validate_reason_map(RUNTIME_STATE_TABLES, "RUNTIME_STATE_TABLES")
_validate_reason_map(DERIVED_PROJECTION_TABLES, "DERIVED_PROJECTION_TABLES")


def load_mapping(path: Path | None) -> dict:
    if path is None:
        return {"skip": {}, "targets": {}}
    payload = json.loads(path.read_text(encoding="utf-8"))
    if not isinstance(payload, dict):
        raise ValueError("mapping must be a JSON object")
    skip = payload.get("skip", {})
    targets = payload.get("targets", {})
    if not isinstance(skip, dict) or not isinstance(targets, dict):
        raise ValueError("mapping.skip and mapping.targets must be objects")
    for table, reason in skip.items():
        if not isinstance(reason, str) or not reason:
            raise ValueError(f"mapping.skip[{table!r}] needs a reason")
    for table, target in targets.items():
        if not isinstance(target, str) or not target:
            raise ValueError(f"mapping.targets[{table!r}] must be a table name")
    return {"skip": dict(skip), "targets": dict(targets)}


def dependency_order(tables: dict[str, SourceTable]) -> tuple[list[str], list[str]]:
    """Parents before children; break a cycle deterministically and warn.

    A forced break is safer than silently reversing rows: the loader will still
    fail on the actual foreign key, and the warning points at the tables that
    need a deliberate decision.
    """

    children: dict[str, set[str]] = {name: set() for name in tables}
    indegree: dict[str, int] = {name: 0 for name in tables}
    for name, table in tables.items():
        parents = {fk.ref_table for fk in table.foreign_keys if fk.ref_table in tables}
        for parent in parents:
            if parent == name:
                continue
            if name not in children[parent]:
                children[parent].add(name)
                indegree[name] += 1

    remaining = set(tables)
    order: list[str] = []
    warnings: list[str] = []
    while remaining:
        ready = sorted(name for name in remaining if indegree[name] == 0)
        if not ready:
            forced = min(remaining)
            warnings.append(f"foreign-key cycle broken at {forced}")
            ready = [forced]
        for name in ready:
            if name not in remaining:
                continue
            remaining.remove(name)
            order.append(name)
            for child in sorted(children[name]):
                if child in remaining:
                    indegree[child] -= 1
    return order, warnings


def build_plan(
    sqlite_path: Path,
    mapping_path: Path | None = None,
) -> ImportPlan:
    mapping = load_mapping(mapping_path)
    source = sqlite_path.resolve()
    connection = open_readonly(source)
    try:
        tables = {name: source_table(connection, name) for name in list_tables(connection)}
        order, warnings = dependency_order(tables)
        plan = ImportPlan(
            source_path=source,
            source_sha256=file_sha256(source),
            source_data_version=data_version(connection),
            warnings=list(warnings),
        )
        skip = dict(DEFAULT_SKIP)
        # A1：服务端运行期状态表（call_session）不参与裸行拷贝，理由见常量。
        skip.update(RUNTIME_STATE_TABLES)
        skip.update(mapping["skip"])
        targets = mapping["targets"]
        seen_targets: dict[str, str] = {}
        for name in order:
            if name in skip:
                plan.skipped.append((name, skip[name]))
                continue
            table = tables[name]
            target = targets.get(name, name)
            if target in seen_targets:
                raise ValueError(
                    f"tables {seen_targets[target]!r} and {name!r} both target {target!r}; "
                    "skip or rename one before importing"
                )
            seen_targets[target] = name
            plan.tables.append(
                TablePlan(
                    source=name,
                    target=target,
                    mode="table",
                    columns=tuple(table.insertable_columns),
                    primary_key=table.primary_key,
                )
            )
        for name, reason in skip.items():
            if name not in tables:
                plan.warnings.append(f"mapping skips unknown table {name}: {reason}")
        for name in targets:
            if name not in tables:
                plan.warnings.append(f"mapping targets unknown table {name}")
    finally:
        connection.close()
    return plan


def plan_payload(plan: ImportPlan) -> dict:
    return {
        "source": {
            "path": str(plan.source_path),
            "sha256": plan.source_sha256,
            "data_version": plan.source_data_version,
        },
        "tables": [
            {
                "source": table.source,
                "target": table.target,
                "mode": table.mode,
                "columns": [asdict(column) for column in table.columns],
                "primary_key": list(table.primary_key),
                "reason": table.reason,
            }
            for table in plan.tables
        ],
        "skipped": [{"table": table, "reason": reason} for table, reason in plan.skipped],
        "warnings": plan.warnings,
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="plan a SQLite -> PostgreSQL row import")
    parser.add_argument("--sqlite", required=True, type=Path)
    parser.add_argument("--mapping", type=Path)
    parser.add_argument("--out", type=Path, help="write JSON here instead of stdout")
    args = parser.parse_args(argv)

    plan = build_plan(args.sqlite, args.mapping)
    text = json.dumps(plan_payload(plan), ensure_ascii=False, indent=2) + "\n"
    if args.out:
        args.out.parent.mkdir(parents=True, exist_ok=True)
        args.out.write_text(text, encoding="utf-8")
    else:
        sys.stdout.write(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
