#!/usr/bin/env python3
"""Batch D（issue #529）：contracts/ 单一权威源守卫。

本脚本是 ``contracts/`` 权威层级的**可执行登记册**，只依赖 Python 标准库，
可在云主机 / CI 直接运行（零编译、零第三方依赖）：

    python3 scripts/check-contract-authority.py                # 全量检查
    python3 scripts/check-contract-authority.py --skip-generated-drift
    python3 -m unittest discover -s scripts/tests -p 'test_*.py'

检查项：

1. ``contracts/actions/registry.yaml``：action id 无重复、status 合法、
   domain/params_schema 齐备、非 implemented 条目带 unavailable_reason.message_key。
2. ``contracts/error-codes.json``：code 无重复、必填字段与取值范围合法。
3. ``contracts/lock-policy.json``：version/allow/deny/deny_prefixes 形状合法、
   无重复、allow∩deny 为空；allow/deny 引用的 action 必须已在 registry 登记
   （桌面壳内置元动作走 ``BUILTIN_LOCK_ACTIONS`` 显式例外，禁止静默分叉）。
4. 旧域契约 ``contracts/domains/**``：
   - 每个文件都必须在本脚本 ``DOMAIN_RULES`` 显式登记（未登记即报红）；
   - 每条登记规则必须仍有匹配文件（路径迁移后规则失效即报红）；
   - 旧 ``actions.yaml`` 只允许承载 params/result 语义，禁止在 action 块内
     重声明 registry 权威状态枚举（同一 action 不得有第二套 id/status 源）。
5. ``contracts/README.md`` 权威层级表必须覆盖关键机器源与消费方（文档-守卫同步）。
6. 生成物与 ``registry.yaml`` 零漂移：
   - 桌面 bridge 面委托 ``scripts/gen-contract.py --check``
     （core-contract.ts / action_ids.rs / support/state.rs）；
   - cmd 面与四端 typed 绑定委托 ``tools/codegen/generate.py --check``
     （tools/codegen/out/* 与 crates/cmd/src/catalog/generated.rs）。
7. #685 起 registry.yaml 按 ``surfaces`` 分面（bridge/cmd）：cmd 面必须带 ``cmd:``
   元数据块且数量等于冻结基线 51；bridge 面产物只覆盖 bridge 条目。

CI 接入（本 PR 按边界不改 ``.github/workflows/**`` 与 ``ci/jobs/**``）：
维护者可在 ``ci/jobs/contract/job.yml`` 的 contract job 现有调用链中追加一步
``python3 scripts/check-contract-authority.py``（位于 check_contracts.py 之后），
或在 ``ci/jobs/contract/check_contracts.py`` 中 import 本模块调用 ``main()``。
本脚本不修改任何 CI 判定逻辑，只提供可独立运行的守卫与退出码。
"""

from __future__ import annotations

import argparse
import fnmatch
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# 与 scripts/gen-contract.py VALID_STATUSES 保持一致（守卫侧独立校验，不 import 生成器，
# 避免生成器依赖 PyYAML 时把本守卫拖垮）。
VALID_STATUSES = {"implemented", "stubbed", "unavailable", "not_implemented"}

# #685：registry.yaml 是全量动作唯一权威源，按 surfaces 分面消费。
#   bridge = 桌面 core_bridge dispatch（gen-contract.py 产物）
#   cmd    = wxlike_cmd::CATALOG（tools/codegen/generate.py 产物 generated.rs）
VALID_SURFACES = {"bridge", "cmd"}

# cmd 面冻结基线：与 crates/cmd/tests/contract_v1_baseline.rs 的 BASELINE_COMMANDS
# （51 条）一致。本切片只把既有 51 条 CLI/MCP 命令迁入 registry 的 cmd 面，
# 不把 440 条桌面 bridge 动作塞进 wxlike_cmd::CATALOG。
FROZEN_CMD_ACTION_COUNT = 51

# 桌面壳内置元动作：不经 registry.yaml 的 bridge dispatch 分发（无 action 处理器），
# 但锁策略需要显式允许。保留在此处显式登记，禁止在 lock-policy.json 里静默引用未登记动作。
BUILTIN_LOCK_ACTIONS = {"app.capabilities"}

# 旧域契约显式映射表（issue #529 D1：旧路径必须保留时用显式映射表并在守卫登记）。
# 顺序即匹配优先级；每个 contracts/domains 下的文件必须命中至少一条规则。
# role 说明该文件在 0.7.0 权威层级中的角色；consumer 说明真实机器消费方（无则写 none）。
DOMAIN_RULES: list[tuple[str, str, str]] = [
    (
        "contracts/domains/miniapps/*.v1.json",
        "active-codegen-input",
        "packages/mini-sdk/scripts/generate.mjs（生成 src/generated.js|d.ts）",
    ),
    (
        "contracts/domains/*/contract.json",
        "versioned-domain-contract",
        "tools/contract-versions/check_versions.py（domain_contracts glob 版本形态扫描）",
    ),
    (
        "contracts/domains/*/actions.yaml",
        "legacy-semantic-action-spec",
        "none（动作 id/status 唯一权威=contracts/actions/registry.yaml；本文件只写 params/result 语义）",
    ),
    (
        "contracts/domains/*/events.yaml",
        "legacy-domain-event-spec",
        "none（域事件语义规格，供人审与集成请求引用）",
    ),
    (
        "contracts/domains/*/fixtures/**",
        "regression-fixture",
        "none（回归样例/集成请求证据；新增 fixture 一律放各域 fixtures/ 目录）",
    ),
]

# contracts/README.md 权威层级表必须出现的关键路径/消费方标记。
REQUIRED_README_TOKENS = [
    "contracts/actions/registry.yaml",
    "contracts/error-codes.json",
    "contracts/lock-policy.json",
    "contracts/common/contract-versions.json",
    "contracts/domains/miniapps",
    "contracts/domains",
    "fixtures",
    "scripts/check-contract-authority.py",
    "scripts/gen-contract.py",
    "tools/codegen/generate.py",
    "packages/mini-sdk/scripts/generate.mjs",
    "tools/contract-versions/check_versions.py",
]


# ---------------------------------------------------------------------------
# 1. registry.yaml（独立行级解析，零第三方依赖；格式由 gen-contract.py 生成/维护）
# ---------------------------------------------------------------------------

def _strip_yaml_comment(line: str) -> str:
    """去掉行尾 YAML 注释（仅处理空白前导的 #，避免误伤引号内字符）。"""
    stripped = line.lstrip()
    if stripped.startswith("#"):
        return ""
    idx = line.find(" #")
    if idx >= 0:
        return line[:idx]
    return line


def parse_registry(root: Path) -> tuple[list[dict], list[str]]:
    path = root / "contracts" / "actions" / "registry.yaml"
    if not path.exists():
        return [], [f"缺少唯一机器源：{path.relative_to(root)}"]

    entries: list[dict] = []
    errors: list[str] = []
    cur: dict | None = None

    def flush() -> None:
        nonlocal cur
        if cur is not None:
            entries.append(cur)
            cur = None

    for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
        line = _strip_yaml_comment(raw)
        if not line.strip():
            continue
        m = re.match(r"^- id:\s*(.+?)\s*$", line)
        if m:
            flush()
            cur = {
                "id": m.group(1).strip().strip("'\""),
                "domain": "",
                "status": "",
                "has_params_schema": False,
                "reason_key": None,
                "surfaces": [],
                "has_cmd": False,
                "lineno": lineno,
            }
            continue
        if cur is None:
            continue
        m = re.match(r"^  domain:\s*(.+?)\s*$", line)
        if m:
            cur["domain"] = m.group(1).strip().strip("'\"")
            continue
        m = re.match(r"^  status:\s*(.+?)\s*$", line)
        if m:
            cur["status"] = m.group(1).strip().strip("'\"")
            continue
        if re.match(r"^  params_schema:\s*", line):
            cur["has_params_schema"] = True
            continue
        m = re.match(r"^  surfaces:\s*(.+?)\s*$", line)
        if m:
            inner = m.group(1).strip().strip("[]")
            cur["surfaces"] = [
                s.strip().strip("'\"") for s in inner.split(",") if s.strip()
            ]
            continue
        if re.match(r"^  cmd:\s*$", line):
            cur["has_cmd"] = True
            continue
        m = re.match(r"^    message_key:\s*(.+?)\s*$", line)
        if m:
            cur["reason_key"] = m.group(1).strip().strip("'\"")

    flush()

    seen: set[str] = set()
    for e in entries:
        aid = e["id"]
        if not aid:
            errors.append(f"registry.yaml 第 {e['lineno']} 行：条目缺少 id")
            continue
        if aid in seen:
            errors.append(f"registry.yaml 出现重复 action id：{aid}（第 {e['lineno']} 行）")
        seen.add(aid)
        if e["status"] not in VALID_STATUSES:
            errors.append(
                f"{aid}: status 非法 {e['status']!r}，允许 {sorted(VALID_STATUSES)}"
            )
        if not e["domain"]:
            errors.append(f"{aid}: 缺少 domain")
        if not e["has_params_schema"]:
            errors.append(f"{aid}: 缺少 params_schema（可内联或引用既有 schema）")
        if e["status"] != "implemented" and not e["reason_key"]:
            errors.append(
                f"{aid}: status={e['status']} 时 unavailable_reason.message_key 必填"
            )
        bad_surfaces = [s for s in e["surfaces"] if s not in VALID_SURFACES]
        if bad_surfaces:
            errors.append(
                f"{aid}: surfaces 含非法值 {bad_surfaces}，允许 {sorted(VALID_SURFACES)}"
            )
        if e["has_cmd"] and "cmd" not in e["surfaces"]:
            errors.append(f"{aid}: 带 cmd: 块但 surfaces 未声明 cmd 面")
        if "cmd" in e["surfaces"] and not e["has_cmd"]:
            errors.append(f"{aid}: surfaces 声明 cmd 面但缺少 cmd: 元数据块")
    return entries, errors


def check_cmd_baseline(entries: list[dict]) -> list[str]:
    """cmd 面规模冻结基线（仅对真实仓库根目录生效；临时最小 fixture 不适用）。"""
    cmd_count = sum(1 for e in entries if "cmd" in e["surfaces"])
    if cmd_count != FROZEN_CMD_ACTION_COUNT:
        return [
            f"cmd 面动作数 {cmd_count} 与冻结基线 {FROZEN_CMD_ACTION_COUNT} 不一致"
            "（wxlike_cmd::CATALOG 由 tools/codegen/generate.py 从 cmd 块生成；"
            "新增 CLI/MCP 命令时同步更新本常量与 contract_v1_baseline.rs）"
        ]
    return []


def check_registry(root: Path) -> list[str]:
    _, errors = parse_registry(root)
    return errors


# ---------------------------------------------------------------------------
# 2. error-codes.json
# ---------------------------------------------------------------------------

def check_error_codes(root: Path) -> list[str]:
    path = root / "contracts" / "error-codes.json"
    if not path.exists():
        return [f"缺少唯一机器源：{path.relative_to(root)}"]
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        return [f"error-codes.json 不是合法 JSON：{exc}"]

    codes = data.get("codes")
    if not isinstance(codes, list) or not codes:
        return ["error-codes.json 必须含非空 codes 列表"]

    errors: list[str] = []
    seen: set[str] = set()
    for i, code in enumerate(codes):
        if not isinstance(code, dict):
            errors.append(f"error-codes.json codes[{i}] 必须是对象")
            continue
        cid = code.get("code")
        if not isinstance(cid, str) or not cid.strip():
            errors.append(f"error-codes.json codes[{i}] 缺少非空 code")
        elif cid in seen:
            errors.append(f"error-codes.json 出现重复 code：{cid}")
        else:
            seen.add(cid)
        for key in ("retriable", "http_status", "message_key"):
            if key not in code:
                errors.append(f"{cid or f'codes[{i}]'}: 缺少必填字段 {key}")
        if "retriable" in code and not isinstance(code["retriable"], bool):
            errors.append(f"{cid}: retriable 必须是布尔值")
        http_status = code.get("http_status")
        if http_status is not None and (
            not isinstance(http_status, int) or not 100 <= http_status <= 599
        ):
            errors.append(f"{cid}: http_status 非法 {http_status!r}（应为 100-599 整数）")
        message_key = code.get("message_key")
        if message_key is not None and (
            not isinstance(message_key, str) or not message_key.strip()
        ):
            errors.append(f"{cid}: message_key 必须是非空字符串")
        variants = code.get("rust_variants")
        if variants is not None and not isinstance(variants, list):
            errors.append(f"{cid}: rust_variants 必须是数组")
    return errors


# ---------------------------------------------------------------------------
# 3. lock-policy.json
# ---------------------------------------------------------------------------

def check_lock_policy(root: Path, registry_ids: set[str] | None) -> list[str]:
    path = root / "contracts" / "lock-policy.json"
    if not path.exists():
        return [f"缺少唯一机器源：{path.relative_to(root)}"]
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        return [f"lock-policy.json 不是合法 JSON：{exc}"]

    errors: list[str] = []
    if data.get("version") != 1:
        errors.append(f"lock-policy.json version 必须为 1，实际 {data.get('version')!r}")

    allow = data.get("allow")
    deny = data.get("deny")
    prefixes = data.get("deny_prefixes")
    if not isinstance(allow, list) or not isinstance(deny, list) or not isinstance(prefixes, list):
        return ["lock-policy.json 必须含 allow/deny/deny_prefixes 三个数组"]

    allow_set: set[str] = set()
    for i, action in enumerate(allow):
        if not isinstance(action, str) or not action.strip():
            errors.append(f"lock-policy.json allow[{i}] 必须是非空字符串")
        elif action in allow_set:
            errors.append(f"lock-policy.json allow 重复 action：{action}")
        else:
            allow_set.add(action)

    deny_actions: set[str] = set()
    for i, item in enumerate(deny):
        if not isinstance(item, dict):
            errors.append(f"lock-policy.json deny[{i}] 必须是对象")
            continue
        action = item.get("action")
        reason = item.get("reason")
        if not isinstance(action, str) or not action.strip():
            errors.append(f"lock-policy.json deny[{i}] 缺少非空 action")
        elif action in deny_actions:
            errors.append(f"lock-policy.json deny 重复 action：{action}")
        else:
            deny_actions.add(action)
        if not isinstance(reason, str) or not reason.strip():
            errors.append(f"lock-policy.json deny.{action or i} 缺少非空 reason")

    for i, item in enumerate(prefixes):
        if not isinstance(item, dict):
            errors.append(f"lock-policy.json deny_prefixes[{i}] 必须是对象")
            continue
        prefix = item.get("prefix")
        reason = item.get("reason")
        if not isinstance(prefix, str) or not prefix.strip():
            errors.append(f"lock-policy.json deny_prefixes[{i}] 缺少非空 prefix")
        elif not prefix.endswith("."):
            errors.append(f"lock-policy.json deny_prefixes[{i}] prefix {prefix!r} 必须以 '.' 结尾（前缀匹配）")
        if not isinstance(reason, str) or not reason.strip():
            errors.append(f"lock-policy.json deny_prefixes.{prefix or i} 缺少非空 reason")

    overlap = allow_set & deny_actions
    if overlap:
        errors.append(f"lock-policy.json allow 与 deny 交集非空：{sorted(overlap)}")

    if registry_ids is not None:
        unknown = sorted(
            (allow_set | deny_actions) - registry_ids - BUILTIN_LOCK_ACTIONS
        )
        if unknown:
            errors.append(
                "lock-policy.json 引用了未在 registry.yaml 登记的 action（如属桌面壳内置元动作，"
                f"请在 scripts/check-contract-authority.py 的 BUILTIN_LOCK_ACTIONS 显式登记）：{unknown}"
            )
    return errors


# ---------------------------------------------------------------------------
# 4. 旧域契约显式映射 + 防重定义
# ---------------------------------------------------------------------------

def check_domain_mapping(root: Path) -> list[str]:
    domains_dir = root / "contracts" / "domains"
    if not domains_dir.is_dir():
        return [f"缺少目录：{domains_dir.relative_to(root)}"]

    files = sorted(p for p in domains_dir.rglob("*") if p.is_file())
    rel_paths = [p.relative_to(root).as_posix() for p in files]

    errors: list[str] = []

    # 4a. 每个文件必须命中至少一条登记规则。
    for rel in rel_paths:
        if not any(fnmatch.fnmatchcase(rel, pattern) for pattern, _, _ in DOMAIN_RULES):
            errors.append(
                f"未在守卫 DOMAIN_RULES 显式登记的 contracts/domains 文件：{rel}；"
                "禁止静默分叉，请在 scripts/check-contract-authority.py 与 contracts/README.md 映射表登记"
            )

    # 4b. 每条规则必须仍有匹配文件（路径迁移/删除后规则失效即报红）。
    for pattern, role, consumer in DOMAIN_RULES:
        if not any(fnmatch.fnmatchcase(rel, pattern) for rel in rel_paths):
            errors.append(
                f"DOMAIN_RULES 规则无匹配文件（路径可能已迁移，请更新规则）：{pattern} "
                f"[role={role}, consumer={consumer}]"
            )

    # 4c. 旧 actions.yaml 禁止重声明 registry 权威状态枚举（同一 action 不得有第二套 id/status）。
    for path in sorted(domains_dir.glob("*/actions.yaml")):
        rel = path.relative_to(root).as_posix()
        for lineno, raw in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
            line = _strip_yaml_comment(raw)
            m = re.match(r"^\s*status:\s*([A-Za-z_][A-Za-z0-9_]*)\s*$", line)
            if m and m.group(1).lower() in VALID_STATUSES:
                errors.append(
                    f"{rel}:{lineno} 旧域 actions.yaml 出现 registry 权威状态 {m.group(1)!r}；"
                    "动作 id/status 唯一源是 contracts/actions/registry.yaml，"
                    "旧 actions.yaml 只允许承载 params/result/transport 语义"
                )
    return errors


# ---------------------------------------------------------------------------
# 5. README 权威层级文档同步
# ---------------------------------------------------------------------------

def check_readme_authority(root: Path) -> list[str]:
    readme = root / "contracts" / "README.md"
    if not readme.exists():
        return ["缺少 contracts/README.md（权威层级说明）"]
    text = readme.read_text(encoding="utf-8")
    errors: list[str] = []
    for token in REQUIRED_README_TOKENS:
        if token not in text:
            errors.append(f"contracts/README.md 缺少权威层级登记项：{token}")
    return errors


# ---------------------------------------------------------------------------
# 6. 桌面生成物零漂移（委托 gen-contract.py --check）
# ---------------------------------------------------------------------------

def check_generated_drift(root: Path) -> list[str]:
    generator = root / "scripts" / "gen-contract.py"
    if not generator.exists():
        return [f"缺少生成器：{generator.relative_to(root)}"]
    proc = subprocess.run(
        [sys.executable, str(generator), "--check"],
        cwd=str(root),
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        detail = (proc.stdout + proc.stderr).strip()
        return [
            "桌面生成物与 registry.yaml 零漂移校验失败"
            f"（scripts/gen-contract.py --check exit={proc.returncode}）：\n{detail}"
        ]
    return []


def check_codegen_drift(root: Path) -> list[str]:
    """cmd 面 + 四端 typed 绑定零漂移：委托 tools/codegen/generate.py --check。

    该生成器同样以 registry.yaml 为唯一源（cmd 面），产出
    tools/codegen/out/* 与 crates/cmd/src/catalog/generated.rs。
    """
    generator = root / "tools" / "codegen" / "generate.py"
    if not generator.exists():
        return [f"缺少生成器：{generator.relative_to(root)}"]
    proc = subprocess.run(
        [sys.executable, str(generator), "--check"],
        cwd=str(root),
        capture_output=True,
        text=True,
    )
    if proc.returncode != 0:
        detail = (proc.stdout + proc.stderr).strip()
        return [
            "cmd 面/四端绑定生成物与 registry.yaml 零漂移校验失败"
            f"（tools/codegen/generate.py --check exit={proc.returncode}）：\n{detail}"
        ]
    return []


# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------

def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path, default=ROOT, help="仓库根目录（默认脚本上级目录）")
    parser.add_argument(
        "--skip-generated-drift",
        action="store_true",
        help="跳过 gen-contract.py --check 子进程漂移校验（单测/临时根目录使用）",
    )
    args = parser.parse_args(argv)
    root = args.root.resolve()

    errors: list[str] = []
    notes: list[str] = []

    entries, registry_errors = parse_registry(root)
    errors += registry_errors
    # 冻结规模基线只对真实仓库根目录生效；--root 临时最小 fixture 由单测直接调 check_registry。
    if root == ROOT:
        errors += check_cmd_baseline(entries)
    registry_ids = {e["id"] for e in entries} if not registry_errors else None

    errors += check_error_codes(root)
    errors += check_lock_policy(root, registry_ids)
    errors += check_domain_mapping(root)
    errors += check_readme_authority(root)

    if args.skip_generated_drift or root != ROOT:
        if root != ROOT:
            notes.append("--root 非仓库根目录，跳过 gen-contract/codegen 子进程漂移校验")
    else:
        errors += check_generated_drift(root)
        errors += check_codegen_drift(root)

    for note in notes:
        print(f"NOTE {note}")
    if errors:
        for err in errors:
            print(f"ERROR {err}", file=sys.stderr)
        print(f"check-contract-authority: {len(errors)} error(s)", file=sys.stderr)
        return 1
    print("check-contract-authority: 契约权威源、旧域映射与桌面生成物漂移守卫全部通过。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
