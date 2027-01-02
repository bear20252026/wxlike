#!/usr/bin/env python3
"""wxlike 0.6.0 Task 1：动作契约单一源 + 统一错误模型代码生成器。

唯一真值：
  - contracts/actions/registry.yaml   （全部 action 的 id/domain/status/params/reason）
  - contracts/error-codes.json       （Rust BridgeError::code() 与 TS ErrorCode 的码表）

生成物（只写下列文件的生成段/整文件，绝不碰其它源码）：
  - apps/desktop-web/src/shell/core-contract.ts
      * @@gen:action-id   → TS `ActionId` 联合类型
      * @@gen:error-code  → TS `ErrorCode` 联合 + `ERROR_CODES` 常量
  - ui/desktop-core/src/core_bridge/action_ids.rs
      * 每个 action 的 `pub const ACTION_*` 与 `ALL_ACTION_IDS`（被 dispatch.rs include）
  - ui/desktop-core/src/core_bridge/support/state.rs
      * @@gen:implemented-actions / @@gen:stubbed-actions → 两张能力表（status 驱动）
  - crates/client-core/src/bridge/error.rs
      * @@gen:bridge-error-code → `BridgeError::code()` 的显式 match（error-codes.json 驱动）
      * @@gen:error-code-meta   → 码表元数据（retriable/http_status）

用法：
  python3 scripts/gen-contract.py seed     # 一次性引导：从旧 support/state.rs 两张表生成 registry.yaml
  python3 scripts/gen-contract.py         # 生成全部产物（幂等）
  python3 scripts/gen-contract.py --check # 只校验生成物与单一源一致；漂移即退出 1

设计纪律：
  - 生成段带「由 scripts/gen-contract 生成，勿手改」头注；手写段与生成段用标记分离。
  - 本脚本不做任何 CI 改动；`--check` 可在本地/CI 直接跑，Rust 侧另有 contract_*.rs 运行时对账。
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

import yaml

ROOT = Path(__file__).resolve().parent.parent
REGISTRY_PATH = ROOT / "contracts/actions/registry.yaml"
ERROR_CODES_PATH = ROOT / "contracts/error-codes.json"
CORE_CONTRACT_TS = ROOT / "apps/desktop-web/src/shell/core-contract.ts"
ACTION_IDS_INC = ROOT / "ui/desktop-core/src/core_bridge/action_ids.rs"
SUPPORT_STATE_INC = ROOT / "ui/desktop-core/src/core_bridge/support/state.rs"
# BridgeError 错误码映射与元数据已随错误类型下沉到共享 client-core 桥契约层。
BRIDGE_ERROR_INC = ROOT / "crates/client-core/src/bridge/error.rs"

GEN_BANNER = "由 scripts/gen-contract.py 从单一源生成，勿手改；改单一源后重跑本脚本。"

# Rust BridgeError 全部变体（types.inc）。code() 生成 match 必须全覆盖，漏一个就报错。
RUST_ENUM_VARIANTS = [
    "Unauth",
    "Forbidden",
    "Permission",
    "Validation",
    "Conflict",
    "Confirmation",
    "RateLimited",
    "NotImpl",
    "Dependency",
    "Offline",
    "NotFound",
    "Io",
    "Cancelled",
    "NotReady",
    "Other",
    "Domain",
]

# seed 引导用：旧表里已有的 3 条 stub + 实锤 10 个假 mini（处理器无条件 NotImpl）。
# 仅在 `seed` 首次建 registry.yaml 时使用；之后 registry.yaml 是唯一源，本字典不再参与生成。
SEED_STUB_REASONS: dict[str, tuple[str, str]] = {
    "wallet.redpacket.list": (
        "unavailable.wallet.redpacket_list",
        "红包列表暂未开放：服务端暂无红包列表接口，当前版本不展示该列表",
    ),
    "relations.group.qr.get": (
        "unavailable.relations.group_qr",
        "群二维码暂未开放：当前仅支持管理员邀请链接，暂无群二维码来源",
    ),
    "app.update.check": (
        "unavailable.app.update",
        "应用内更新暂未配置发布源，当前版本不支持在线更新",
    ),
    "mini.host.request": (
        "unavailable.mini.host.request",
        "小程序宿主运行时尚未接入桌面端（wxlike-container Broker 未集成），当前版本暂不可用",
    ),
    "mini.host.launch": (
        "unavailable.mini.host.launch",
        "小程序运行时启动尚未接入桌面端，当前版本暂不可用",
    ),
    "mini.host.pause": (
        "unavailable.mini.host.pause",
        "小程序宿主会话控制尚未接入桌面端，当前版本暂不可用",
    ),
    "mini.host.resume": (
        "unavailable.mini.host.resume",
        "小程序宿主会话控制尚未接入桌面端，当前版本暂不可用",
    ),
    "mini.host.terminate": (
        "unavailable.mini.host.terminate",
        "小程序宿主终止控制尚未接入桌面端，当前版本暂不可用",
    ),
    "mini.host.status": (
        "unavailable.mini.host.status",
        "小程序宿主运行态快照尚未接入桌面端，当前版本暂不可用",
    ),
    "mini.release.verify": (
        "unavailable.mini.release.verify",
        "小程序发布验签未配置信任根，当前版本显式不可用，禁止默认放行",
    ),
    "mini.release.install": (
        "unavailable.mini.release.install",
        "小程序包体安装事务尚未接入桌面端，当前版本暂不可用",
    ),
    "mini.release.update": (
        "unavailable.mini.release.update",
        "小程序升级事务尚未接入桌面端，当前版本暂不可用",
    ),
    "mini.release.rollback": (
        "unavailable.mini.release.rollback",
        "小程序版本回滚尚未接入桌面端，当前版本暂不可用",
    ),
}

VALID_STATUSES = {"implemented", "stubbed", "unavailable", "not_implemented"}
# Rust 只有 IMPLEMENTED / STUBBED 两张表：非 implemented 一律进 STUBBED。
STUB_STATUSES = {"stubbed", "unavailable", "not_implemented"}
# #685：registry.yaml 是全量动作的唯一权威源，按消费面区分：
#   bridge = 桌面 core_bridge dispatch（本生成器产出 action_ids.rs / state.rs / TS ActionId）
#   cmd    = wxlike_cmd::CATALOG（CLI/MCP，由 tools/codegen/generate.py 产出 generated.rs）
# 缺省 surfaces 的旧条目视为 bridge（向后兼容 444 条）。
VALID_SURFACES = {"bridge", "cmd"}


# ---------------------------------------------------------------------------
# 读取与校验
# ---------------------------------------------------------------------------

def load_registry() -> dict:
    if not REGISTRY_PATH.exists():
        raise SystemExit(f"缺少单一源：{REGISTRY_PATH}（先跑 `python3 scripts/gen-contract.py seed`）")
    data = yaml.safe_load(REGISTRY_PATH.read_text(encoding="utf-8"))
    if not isinstance(data, dict) or not isinstance(data.get("actions"), list):
        raise SystemExit("registry.yaml 必须是含 actions: 列表的映射")
    seen: set[str] = set()
    for entry in data["actions"]:
        aid = entry.get("id")
        if not aid or not isinstance(aid, str):
            raise SystemExit(f"registry 条目缺少 id：{entry!r}")
        if aid in seen:
            raise SystemExit(f"registry 出现重复 action id：{aid}")
        seen.add(aid)
        status = entry.get("status")
        if status not in VALID_STATUSES:
            raise SystemExit(f"{aid}: status 非法 {status!r}，允许 {sorted(VALID_STATUSES)}")
        if not entry.get("domain"):
            raise SystemExit(f"{aid}: 缺少 domain")
        if "params_schema" not in entry:
            raise SystemExit(f"{aid}: 缺少 params_schema（可引用既有 schema）")
        reason = entry.get("unavailable_reason")
        if status != "implemented":
            if not isinstance(reason, dict) or not reason.get("message_key"):
                raise SystemExit(
                    f"{aid}: status={status} 时 unavailable_reason.message_key 必填（用户可见文案键）"
                )
        surfaces = entry.get("surfaces")
        if surfaces is not None:
            if not isinstance(surfaces, list) or not surfaces:
                raise SystemExit(f"{aid}: surfaces 必须是非空列表（bridge/cmd）")
            bad = [s for s in surfaces if s not in VALID_SURFACES]
            if bad:
                raise SystemExit(f"{aid}: surfaces 含非法值 {bad}，允许 {sorted(VALID_SURFACES)}")
    return data


def load_error_codes() -> dict:
    if not ERROR_CODES_PATH.exists():
        raise SystemExit(f"缺少 {ERROR_CODES_PATH}")
    data = json.loads(ERROR_CODES_PATH.read_text(encoding="utf-8"))
    codes = data.get("codes")
    if not isinstance(codes, list) or not codes:
        raise SystemExit("error-codes.json 必须含非空 codes 列表")
    seen: set[str] = set()
    for c in codes:
        code = c.get("code")
        if not code or code in seen:
            raise SystemExit(f"error-codes 重复/缺 code：{c!r}")
        seen.add(code)
        for key in ("retriable", "http_status", "message_key"):
            if key not in c:
                raise SystemExit(f"{code}: 缺少 {key}")
    return data


def registry_entries(data: dict) -> list[dict]:
    return list(data["actions"])


def bridge_entries(entries: list[dict]) -> list[dict]:
    """只保留 bridge 面动作（桌面 core_bridge dispatch 产物）。

    cmd 面动作（CLI/MCP 的 wxlike_cmd::CATALOG）由 tools/codegen/generate.py
    消费同一 registry.yaml 的 `cmd:` 块生成，不进桌面 dispatch 常量表，
    否则会出现「登记了但没有路由臂」的能力说谎（见 catalog_drift.rs）。
    没有 surfaces 字段的旧条目默认属于 bridge。
    """
    out: list[dict] = []
    for entry in entries:
        surfaces = entry.get("surfaces") or ["bridge"]
        if "bridge" in surfaces:
            out.append(entry)
    return out


def partition(entries: list[dict]) -> tuple[list[str], list[str]]:
    implemented = [e["id"] for e in entries if e["status"] == "implemented"]
    stubbed = [e["id"] for e in entries if e["status"] in STUB_STATUSES]
    return implemented, stubbed


# ---------------------------------------------------------------------------
# 渲染
# ---------------------------------------------------------------------------

def ts_union(ids: list[str]) -> str:
    lines = [f"// {GEN_BANNER}", "export type ActionId ="]
    # 每行 5 个成员，控制 core-contract.ts 物理行数（≤800 行硬纪律）。
    per_line = 5
    for i in range(0, len(ids), per_line):
        chunk = ids[i : i + per_line]
        suffix = ";" if i + per_line >= len(ids) else " |"
        lines.append("  " + " | ".join(f'"{x}"' for x in chunk) + suffix)
    return "\n".join(lines)


def ts_error_codes(codes: list[dict]) -> str:
    code_names = [c["code"] for c in codes]
    lines = [f"// {GEN_BANNER}", "export const ERROR_CODES = ["]
    for i in range(0, len(code_names), 6):
        chunk = code_names[i : i + 6]
        lines.append("  " + ", ".join(f'"{x}"' for x in chunk) + ",")
    lines.append("] as const;")
    lines.append("")
    lines.append("export type ErrorCode = (typeof ERROR_CODES)[number];")
    return "\n".join(lines)


def rust_action_ids(entries: list[dict]) -> str:
    ids = [e["id"] for e in entries]
    out = [f"// {GEN_BANNER}", ""]
    out.append(
        "/// bridge 面（桌面 core_bridge dispatch）全部 action id；"
        "cmd 面（CLI/MCP）见 wxlike_cmd::CATALOG（tools/codegen 生成的 generated.rs）。"
    )
    out.append("pub const ALL_ACTION_IDS: &[&str] = &[")
    for i in range(0, len(ids), 4):
        chunk = ids[i : i + 4]
        out.append("    " + ", ".join(f'"{x}"' for x in chunk) + ",")
    out.append("];")
    out.append("")
    out.append("/// 每个 action 的字符串常量，供 dispatch 臂引用（语义不变，仅去手抄字面量）。")
    for aid in ids:
        const_name = "ACTION_" + re.sub(r"[^A-Za-z0-9]+", "_", aid).upper()
        out.append(f'pub const {const_name}: &str = "{aid}";')
    out.append("")
    return "\n".join(out)


def rust_string_list(name: str, ids: list[str], doc: str) -> str:
    out = [f"/// {doc}", f"pub const {name}: &[&str] = &["]
    for i in range(0, len(ids), 4):
        chunk = ids[i : i + 4]
        out.append("    " + ", ".join(f'"{x}"' for x in chunk) + ",")
    out.append("];")
    return "\n".join(out)


def rust_error_code_match(codes: list[dict]) -> str:
    """生成 BridgeError::code() 的 match。rust_variants 把同一线协议码映射到多个 Rust 变体。"""
    covered: set[str] = set()
    lines: list[str] = ["        match self {"]
    for c in codes:
        variants = c.get("rust_variants") or []
        for v in variants:
            if v in covered:
                raise SystemExit(f"error-codes.json: 变体 {v} 被多个 code 映射")
            covered.add(v)
            lines.append(f'            BridgeError::{v}(_) => "{c["code"]}",')
    missing = [v for v in RUST_ENUM_VARIANTS if v not in covered and v != "Domain"]
    if missing:
        raise SystemExit(f"error-codes.json 未覆盖 BridgeError 变体：{missing}")
    # Domain 变体的 code 是运行时透传的 &'static str，单独兜底。
    lines.append("            BridgeError::Domain { code, .. } => code,")
    lines.append("        }")
    return "\n".join(lines)


def rust_error_meta(codes: list[dict]) -> str:
    # 多行 const 数组里的裸数字会被 quality-gate 魔法数字检查计入（新文件基线为 0），
    # 故为每个出现的 HTTP 状态码生成命名常量，数组只引用标识符；const 声明行本身豁免。
    statuses = sorted({int(c["http_status"]) for c in codes})
    out = [f"// {GEN_BANNER}"]
    for status in statuses:
        out.append(f"const HTTP_STATUS_{status}: u16 = {status};")
    out.append("/// 错误码元数据（retriable/http_status），单一源 contracts/error-codes.json。")
    out.append("pub const BRIDGE_ERROR_CODE_META: &[(&str, bool, u16)] = &[")
    for c in codes:
        ret = "true" if c["retriable"] else "false"
        status = f"HTTP_STATUS_{int(c['http_status'])}"
        line = f'    ("{c["code"]}", {ret}, {status}),'
        # rustfmt 对超长三元组折成多行；按行宽阈值同样折行，保证生成物与 `cargo fmt --check` 一致。
        if len(line) > 68:
            out.append(
                f"    (\n        \"{c['code']}\",\n        {ret},\n        {status},\n    ),"
            )
        else:
            out.append(line)
    out.append("];")
    return "\n".join(out)


# ---------------------------------------------------------------------------
# 标记段读写（幂等；--check 比对段内文本）
# ---------------------------------------------------------------------------

def replace_region(text: str, name: str, inner: str) -> str:
    begin = f"// @@gen:{name} BEGIN"
    end = f"// @@gen:{name} END"
    if begin not in text or end not in text:
        raise SystemExit(f"目标文件缺少标记段 {name}（需要 {begin} ... {end}）")
    b = text.index(begin) + len(begin)
    e = text.index(end, b)
    # 只去掉首尾空行/尾随空白，保留每行缩进（首行的 8 空格不能被 strip 吃掉）。
    inner = inner.strip("\n").rstrip()
    return text[:b] + "\n" + inner + "\n" + text[e:]


def extract_region(text: str, name: str) -> str | None:
    begin = f"// @@gen:{name} BEGIN"
    end = f"// @@gen:{name} END"
    if begin not in text or end not in text:
        return None
    b = text.index(begin) + len(begin)
    e = text.index(end, b)
    return text[b:e].strip()


def write_if_changed(path: Path, content: str, check: bool, drift: list[str]) -> None:
    raw = path.read_bytes() if path.exists() else None
    current = raw.decode("utf-8") if raw is not None else None
    # 比较前把既有 CRLF 归一为 LF：语义内容一致时，check 模式不算漂移；
    # 但写模式若发现字节里仍有 CR（历史 CRLF 生成物），仍要落盘成 LF。
    normalized = current.replace("\r\n", "\n") if current is not None else None
    eol_dirty = raw is not None and b"\r\n" in raw
    if normalized == content:
        # 内容一致。check 模式不因检出端行尾（CRLF）假红；只有写模式需要把
        # 历史 CRLF 字节落盘成 LF，避免把 Windows 检出 artifact 误判成契约漂移。
        if check or not eol_dirty:
            return
    elif check:
        drift.append(str(path.relative_to(ROOT)))
        return
    path.parent.mkdir(parents=True, exist_ok=True)
    # 契约生成物三端共用、逐字节基线：生成器固定写 LF（见 .gitattributes 钉 LF）。
    content = content.replace("\r\n", "\n")
    path.write_text(content, encoding="utf-8", newline="\n")


def check_region(path: Path, name: str, expected: str, drift: list[str]) -> None:
    text = path.read_text(encoding="utf-8")
    actual = extract_region(text, name)
    if actual is None or actual.strip() != expected.strip():
        drift.append(f"{path.relative_to(ROOT)}#{name}")


# ---------------------------------------------------------------------------
# seed：从旧 support/state.rs 一次性引导 registry.yaml
# ---------------------------------------------------------------------------

def parse_rust_const_list(text: str, name: str) -> list[str]:
    marker = f"pub const {name}: &[&str] = &["
    start = text.find(marker)
    if start < 0:
        raise SystemExit(f"seed 失败：support/state.rs 找不到 {name}")
    start += len(marker)
    end = text.find("];", start)
    body = text[start:end]
    return re.findall(r'"([a-z0-9_.]+)"', body)


def cmd_seed() -> None:
    if REGISTRY_PATH.exists():
        raise SystemExit(f"{REGISTRY_PATH} 已存在；seed 只用于首次引导，拒绝覆盖。")
    support = SUPPORT_STATE_INC.read_text(encoding="utf-8")
    implemented = parse_rust_const_list(support, "IMPLEMENTED_ACTIONS")
    stubbed = parse_rust_const_list(support, "STUBBED_ACTIONS")
    entries: list[dict] = []
    downgraded: list[str] = []
    for aid in implemented:
        # 实锤假能力：登记在 IMPLEMENTED 但处理器无条件 NotImpl（如 mini.host.*），
        # seed 时必须降级为 stubbed 并带用户可见 reason，不许继续撒谎。
        if aid in SEED_STUB_REASONS:
            downgraded.append(aid)
            key, message = SEED_STUB_REASONS[aid]
            entries.append(
                {
                    "id": aid,
                    "domain": aid.split(".")[0],
                    "status": "stubbed",
                    "params_schema": {"type": "object", "additionalProperties": True},
                    "contract_ref": None,
                    "unavailable_reason": {"message_key": key, "user_message": message},
                }
            )
        else:
            entries.append(
                {
                    "id": aid,
                    "domain": aid.split(".")[0],
                    "status": "implemented",
                    "params_schema": {"type": "object", "additionalProperties": True},
                    "contract_ref": None,
                    "unavailable_reason": None,
                }
            )
    for aid in stubbed:
        if aid not in SEED_STUB_REASONS:
            raise SystemExit(f"seed：stub {aid} 缺少 SEED_STUB_REASONS 文案，请补全后再 seed")
        key, message = SEED_STUB_REASONS[aid]
        entries.append(
            {
                "id": aid,
                "domain": aid.split(".")[0],
                "status": "stubbed",
                "params_schema": {"type": "object", "additionalProperties": True},
                "contract_ref": None,
                "unavailable_reason": {"message_key": key, "user_message": message},
            }
        )
    if downgraded:
        print(f"seed：从 IMPLEMENTED 降级 {len(downgraded)} 条假能力 → {downgraded}")
    # 按 id 排序，保证 registry 稳定可读（生成产物也按此顺序）。
    entries.sort(key=lambda e: e["id"])
    header = (
        "# wxlike 动作契约单一源（Task 1）。\n"
        "# 唯一真值：Rust 能力表 / TS ActionId / dispatch 常量都由本文件生成。\n"
        "# status: implemented | stubbed | unavailable | not_implemented；\n"
        "# 非 implemented 时 unavailable_reason.message_key 必填（用户可见文案键）。\n"
        "# 域参数细节可在 params_schema 内联或用 contract_ref 引用 contracts/domains/*/actions.yaml。\n"
    )
    body = yaml.safe_dump(
        {"schema_version": 1, "actions": entries},
        sort_keys=False,
        allow_unicode=True,
        width=100,
    )
    REGISTRY_PATH.parent.mkdir(parents=True, exist_ok=True)
    REGISTRY_PATH.write_text(header + body, encoding="utf-8")
    n_impl = sum(1 for e in entries if e["status"] == "implemented")
    n_stub = sum(1 for e in entries if e["status"] == "stubbed")
    print(f"seed 完成：{len(entries)} 条（implemented={n_impl}, stubbed={n_stub}）→ {REGISTRY_PATH.relative_to(ROOT)}")


# ---------------------------------------------------------------------------
# generate / check
# ---------------------------------------------------------------------------

def cmd_generate(check: bool) -> int:
    registry = load_registry()
    error_codes = load_error_codes()
    all_entries = registry_entries(registry)
    # 桌面 core_bridge 产物只覆盖 bridge 面；cmd 面由 codegen 生成 Rust CATALOG。
    entries = bridge_entries(all_entries)
    implemented, stubbed = partition(entries)
    all_ids = [e["id"] for e in entries]
    drift: list[str] = []

    # 1) core-contract.ts：ActionId + ErrorCode 两段
    ts_text = CORE_CONTRACT_TS.read_text(encoding="utf-8")
    ts_action = ts_union(all_ids)
    ts_error = ts_error_codes(error_codes["codes"])
    if check:
        check_region(CORE_CONTRACT_TS, "action-id", ts_action, drift)
        check_region(CORE_CONTRACT_TS, "error-code", ts_error, drift)
    else:
        ts_text = replace_region(ts_text, "action-id", ts_action)
        ts_text = replace_region(ts_text, "error-code", ts_error)
        write_if_changed(CORE_CONTRACT_TS, ts_text, False, drift)

    # 2) action_ids.rs 整文件
    action_inc = rust_action_ids(entries)
    write_if_changed(ACTION_IDS_INC, action_inc, check, drift)

    # 3) 两张能力表仍在桌面壳 state.rs；BridgeError code() match 与码表元数据随错误类型
    #    下沉到共享 client-core 桥契约层（bridge/error.rs）。
    impl_list = rust_string_list(
        "IMPLEMENTED_ACTIONS", implemented,
        "有真实实现的 action_id（capabilities 如实上报）；由 registry status=implemented 生成。",
    )
    stub_list = rust_string_list(
        "STUBBED_ACTIONS", stubbed,
        "已路由但如实拒绝的 action（服务端能力缺失/假能力降级）；由 registry 非 implemented 状态生成。",
    )
    code_match = rust_error_code_match(error_codes["codes"])
    meta = rust_error_meta(error_codes["codes"])

    support_text = SUPPORT_STATE_INC.read_text(encoding="utf-8")
    if check:
        check_region(SUPPORT_STATE_INC, "implemented-actions", impl_list, drift)
        check_region(SUPPORT_STATE_INC, "stubbed-actions", stub_list, drift)
    else:
        support_text = replace_region(support_text, "implemented-actions", impl_list)
        support_text = replace_region(support_text, "stubbed-actions", stub_list)
        write_if_changed(SUPPORT_STATE_INC, support_text, False, drift)

    bridge_error_text = BRIDGE_ERROR_INC.read_text(encoding="utf-8")
    if check:
        check_region(BRIDGE_ERROR_INC, "bridge-error-code", code_match, drift)
        check_region(BRIDGE_ERROR_INC, "error-code-meta", meta, drift)
    else:
        bridge_error_text = replace_region(bridge_error_text, "bridge-error-code", code_match)
        bridge_error_text = replace_region(bridge_error_text, "error-code-meta", meta)
        write_if_changed(BRIDGE_ERROR_INC, bridge_error_text, False, drift)

    if drift:
        print("生成产物与单一源不一致（请运行 python3 scripts/gen-contract.py 重新生成）：", file=sys.stderr)
        for d in drift:
            print(f"  - {d}", file=sys.stderr)
        return 1
    print("contract 生成产物均与单一源一致。" if check else "contract 生成完成。")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="wxlike 契约单一源生成器")
    parser.add_argument("command", nargs="?", choices=["seed"], help="seed=从旧 Rust 表首次引导 registry.yaml")
    parser.add_argument("--check", action="store_true", help="只校验不写文件")
    args = parser.parse_args()
    if args.command == "seed":
        cmd_seed()
        return 0
    return cmd_generate(args.check)


if __name__ == "__main__":
    raise SystemExit(main())
