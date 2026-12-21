#!/usr/bin/env python3
"""静态自检：apps/mobile-ios 里经 CoreGateway.dispatch 发出的 action id
必须真实存在于 crates/cmd 的 action 目录（data/entries/*.json 的 `command`）
与统一权威源 contracts/actions/registry.yaml 的 cmd 面（#685 起由
tools/codegen/generate.py 从 registry.yaml 生成 wxlike_cmd::CATALOG）。

只做静态核对，不编译 Swift、不声称编译通过。退出码非 0 表示有臆造 id。
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
CMD_ENTRIES = REPO / "crates/cmd/data/entries"
REGISTRY_YAML = REPO / "contracts/actions/registry.yaml"
ACTION_CATALOG_SWIFT = REPO / "apps/mobile-ios/WxlikeMobile/Core/ActionCatalog.swift"

ACTION_ID_RE = re.compile(r"^[a-z][a-z0-9_]*(?:\.[a-z0-9_]+)+$")
# ActionCatalog.swift 里 `public static let xxx = "action.id"` 形式的权威清单。
SWIFT_CONST_RE = re.compile(
    r'static\s+let\s+\w+\s*:\s*String\s*=\s*"([a-z0-9_.]+)"'
)
# registry.yaml 条目头与 surfaces/cmd 标记（行级解析，零第三方依赖）。
REGISTRY_ID_RE = re.compile(r"^- id:\s*([A-Za-z0-9_.]+)\s*$")
SURFACES_RE = re.compile(r"^  surfaces:\s*(.+?)\s*$")
CMD_BLOCK_RE = re.compile(r"^  cmd:\s*$")


def collect_cmd_entry_ids() -> set[str]:
    ids: set[str] = set()
    for path in sorted(CMD_ENTRIES.glob("*.json")):
        data = json.loads(path.read_text(encoding="utf-8"))
        if isinstance(data, list):
            for item in data:
                if isinstance(item, dict) and item.get("command"):
                    ids.add(str(item["command"]))
    return ids


def collect_registry_cmd_ids() -> set[str]:
    """从统一权威源 registry.yaml 抽取 cmd 面（surfaces 含 cmd 或带 cmd: 块）的 id。"""
    if not REGISTRY_YAML.exists():
        return set()
    ids: set[str] = set()
    current: str | None = None
    in_cmd = False
    for raw in REGISTRY_YAML.read_text(encoding="utf-8").splitlines():
        m = REGISTRY_ID_RE.match(raw)
        if m:
            if current is not None and in_cmd:
                ids.add(current)
            current = m.group(1)
            in_cmd = False
            continue
        if current is None:
            continue
        m = SURFACES_RE.match(raw)
        if m:
            tokens = [
                t.strip().strip("'\"")
                for t in m.group(1).strip().strip("[]").split(",")
                if t.strip()
            ]
            if "cmd" in tokens:
                in_cmd = True
        elif CMD_BLOCK_RE.match(raw):
            in_cmd = True
    if current is not None and in_cmd:
        ids.add(current)
    return ids


def collect_swift_dispatch_ids() -> list[str]:
    text = ACTION_CATALOG_SWIFT.read_text(encoding="utf-8")
    ids = SWIFT_CONST_RE.findall(text)
    # 去重保序
    seen: set[str] = set()
    ordered: list[str] = []
    for value in ids:
        if value not in seen:
            seen.add(value)
            ordered.append(value)
    return ordered


def main() -> int:
    entry_ids = collect_cmd_entry_ids()
    registry_cmd_ids = collect_registry_cmd_ids()
    swift_ids = collect_swift_dispatch_ids()

    if not swift_ids:
        print("✗ 未从 ActionCatalog.swift 解析到任何 dispatch action id", file=sys.stderr)
        return 1

    print(f"{'action id':<28} {'entries.json':>12} {'registry.cmd':>13}  结果")
    print("-" * 70)
    failed = 0
    for action_id in swift_ids:
        in_entries = action_id in entry_ids
        in_registry = action_id in registry_cmd_ids
        ok = in_entries and in_registry
        mark = "OK" if ok else "MISSING"
        if not ok:
            failed += 1
        print(
            f"{action_id:<28} "
            f"{('yes' if in_entries else 'no'):>12} "
            f"{('yes' if in_registry else 'no'):>13}  {mark}"
        )

    print("-" * 70)
    print(f"Swift dispatch ids: {len(swift_ids)}；cmd entries: {len(entry_ids)}；"
          f"registry cmd 面: {len(registry_cmd_ids)}")
    if failed:
        print(f"✗ {failed} 个 action id 未在 crates/cmd entries 或 registry.yaml cmd 面中找到，禁止臆造。", file=sys.stderr)
        return 1
    print("✓ 全部 dispatch action id 均能在 crates/cmd entries 与 registry.yaml cmd 面中核对。")
    print("  注：CoreHandle 实际路由还受 crates/client-core/src/runtime/router.rs 约束；")
    print("  未进 router 的 id（如 media.upload.part）不得经 CoreGateway.dispatch 发送，")
    print("  请走 WxlikeClientGateway 的类型化方法或在汇报中点名 FFI 缺口。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
