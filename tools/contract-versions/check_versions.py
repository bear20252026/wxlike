#!/usr/bin/env python3
"""G00-03 契约版本清单校验器（E 段）。

读取 ``contracts/common/contract-versions.json``，把每条版本配对实际比对：

* ``code-contract``：Rust 代码常量  vs  contracts/ 下 JSON 声明（或 codegen 锁）；
* ``code-code``：两个 Rust 常量互比（如服务端/浏览器线协议镜像）；
* ``contract-data``：契约 schema 常量 vs 组合根数据底册。

另做域契约 token 一致性扫描（``domain_contracts``）。

任何不一致 / 缺文件 / 常量提取不到 → exit 1；清单本身无法解析 → exit 2。
脚本只依赖标准库。

用法：
    python3 tools/contract-versions/check_versions.py [--root REPO] [--json]
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MANIFEST = ROOT / "contracts" / "common" / "contract-versions.json"

RUST_STR = re.compile(r"pub\s+const\s+(?P<sym>[A-Za-z_][A-Za-z0-9_]*)\s*:\s*[^=]+=\s*\"(?P<val>[^\"]+)\"")
RUST_INT = re.compile(r"pub\s+const\s+(?P<sym>[A-Za-z_][A-Za-z0-9_]*)\s*:\s*[^=]+=\s*(?P<val>\d+)")
RUST_CONTRACT_VERSION = re.compile(
    r"pub\s+const\s+(?P<sym>[A-Za-z_][A-Za-z0-9_]*)\s*:\s*ContractVersion\s*=\s*ContractVersion::new\(\s*(?P<major>\d+)\s*,\s*(?P<minor>\d+)\s*\)"
)


def extract_rust(path: Path, symbol: str, kind: str) -> str:
    text = path.read_text(encoding="utf-8", errors="replace")
    if kind == "rust_str_const":
        for m in RUST_STR.finditer(text):
            if m.group("sym") == symbol:
                return m.group("val")
    elif kind == "rust_int_const":
        for m in RUST_INT.finditer(text):
            if m.group("sym") == symbol:
                return m.group("val")
    elif kind == "rust_contract_version":
        for m in RUST_CONTRACT_VERSION.finditer(text):
            if m.group("sym") == symbol:
                return f"{m.group('major')}.{m.group('minor')}"
    raise KeyError(f"constant {symbol!r} ({kind}) not found in {path.relative_to(ROOT)}")


def json_pointer(doc: object, pointer: str) -> object:
    if not pointer.startswith("/"):
        raise ValueError(f"json_pointer must start with '/': {pointer!r}")
    cur = doc
    for part in pointer.lstrip("/").split("/"):
        part = part.replace("~1", "/").replace("~0", "~")
        if isinstance(cur, dict):
            if part not in cur:
                raise KeyError(f"pointer segment {part!r} missing")
            cur = cur[part]
        elif isinstance(cur, list):
            idx = int(part)
            cur = cur[idx]
        else:
            raise KeyError(f"cannot traverse {type(cur).__name__} at {part!r}")
    return cur


def load_json(path: Path) -> object:
    return json.loads(path.read_text(encoding="utf-8"))


def normalize(value: object) -> str:
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, (int, float)):
        return str(value)
    return str(value).strip()


def compare_values(left: str, right: str, mode: str) -> bool:
    if mode == "exact":
        return left == right
    if mode == "semver":
        def key(v: str) -> tuple[int, ...]:
            return tuple(int(x) for x in re.findall(r"\d+", v))
        return key(left) == key(right)
    if mode == "contains":
        return left in right or right in left
    raise ValueError(f"unknown compare mode {mode!r}")


def check_entry(entry: dict, root: Path) -> tuple[bool, str]:
    eid = entry.get("id", "<unnamed>")
    kind = entry.get("kind")
    mode = entry.get("compare", "exact")
    try:
        if kind == "code-contract":
            code = entry["code"]
            cval = extract_rust(root / code["path"], code["symbol"], code["extract"])
            contract = entry["contract"]
            jval = normalize(json_pointer(load_json(root / contract["path"]), contract["json_pointer"]))
            ok = compare_values(cval, jval, mode)
            return ok, f"{eid}: code {code['symbol']}={cval!r} vs {contract['path']}{contract['json_pointer']}={jval!r} [{mode}]"
        if kind == "code-code":
            c1 = entry["code"]
            c2 = entry["code2"]
            v1 = extract_rust(root / c1["path"], c1["symbol"], c1["extract"])
            v2 = extract_rust(root / c2["path"], c2["symbol"], c2["extract"])
            ok = compare_values(v1, v2, mode)
            return ok, f"{eid}: {c1['symbol']}={v1!r} vs {c2['symbol']}={v2!r} [{mode}]"
        if kind == "contract-data":
            c = entry["contract"]
            d = entry["data"]
            v1 = normalize(json_pointer(load_json(root / c["path"]), c["json_pointer"]))
            v2 = normalize(json_pointer(load_json(root / d["path"]), d["json_pointer"]))
            ok = compare_values(v1, v2, mode)
            return ok, f"{eid}: schema {c['json_pointer']}={v1!r} vs data {d['path']}{d['json_pointer']}={v2!r} [{mode}]"
        return False, f"{eid}: unknown entry kind {kind!r}"
    except (OSError, KeyError, ValueError, json.JSONDecodeError) as exc:
        return False, f"{eid}: {exc}"


def check_domain_contracts(spec: dict, root: Path) -> list[str]:
    notes: list[str] = []
    pattern = spec.get("expect_pattern", "^<domain>-v[0-9]+$")
    pointer = spec.get("version_pointer", "/request/version")
    for path in sorted(root.glob(spec["glob"])):
        domain = path.parent.name
        try:
            doc = load_json(path)
            value = json_pointer(doc, pointer)
        except (KeyError, ValueError, json.JSONDecodeError, OSError):
            notes.append(f"NOTE {path.relative_to(root)}: no {pointer} (non-versioned domain contract, skipped)")
            continue
        expected = pattern.replace("<domain>", domain)
        if not re.match(expected, str(value)):
            notes.append(f"ERROR {path.relative_to(root)}: version {value!r} does not match {expected!r}")
        else:
            notes.append(f"OK {path.relative_to(root)}: {pointer}={value}")
    return notes


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    if not MANIFEST.is_file():
        print(f"ERROR manifest missing: {MANIFEST}", file=sys.stderr)
        return 2
    try:
        manifest = json.loads(MANIFEST.read_text(encoding="utf-8"))
    except json.JSONDecodeError as exc:
        print(f"ERROR manifest unreadable: {exc}", file=sys.stderr)
        return 2

    results: list[dict] = []
    errors: list[str] = []
    for entry in manifest.get("entries", []):
        ok, detail = check_entry(entry, args.root)
        results.append({"id": entry.get("id"), "ok": ok, "detail": detail})
        if not ok:
            errors.append(detail)

    domain_notes: list[str] = []
    if manifest.get("domain_contracts"):
        domain_notes = check_domain_contracts(manifest["domain_contracts"], args.root)
        errors.extend(n for n in domain_notes if n.startswith("ERROR"))

    if args.json:
        print(json.dumps({"ok": not errors, "entries": results, "domain_contracts": domain_notes}, ensure_ascii=False, indent=2))
    else:
        for r in results:
            print(("OK  " if r["ok"] else "FAIL") + " " + r["detail"])
        for note in domain_notes:
            print(note)
        passed = sum(1 for r in results if r["ok"])
        print(f"contract-versions: {passed}/{len(results)} entries consistent; {len(errors)} error(s)")
    return 1 if errors else 0


if __name__ == "__main__":
    raise SystemExit(main())
