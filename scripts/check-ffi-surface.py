#!/usr/bin/env python3
"""Batch D2（issue #529）：crates/ffi 导出面 ↔ contracts/mobile/ffi-surface.json 双向漂移守卫。

纯 Python 标准库、零编译：静态扫描 ``crates/ffi/src/**/*.rs`` 中所有 UniFFI 导出面：

* ``#[uniffi::export] impl SomeType { pub fn ... }`` 导出块内的方法（含
  ``#[uniffi::constructor]`` 构造器；私有方法与未导出 impl 块不计）；
* ``#[uniffi::export] pub fn ...`` 自由函数；
* ``#[uniffi::export(callback_interface)] trait ...`` 回调接口方法；
* ``#[derive(uniffi::Record)] struct ...`` 记录类型及其字段。

与机器可读契约 ``contracts/mobile/ffi-surface.json`` 做双向比对：

* 代码新增/删除导出方法或记录而契约未更新 → 报红并列出精确差异；
* 契约声称存在但代码中已不存在 → 报红。

用法：
    python3 scripts/check-ffi-surface.py                 # --check（默认）
    python3 scripts/check-ffi-surface.py --update        # 重新生成 ffi-surface.json
    python3 scripts/check-ffi-surface.py --root REPO     # 指定仓库根（单测/临时根）

注意：本脚本是语法级静态扫描（不调用 cargo/rustc），CI gate 为唯一权威；
``crates/ffi`` 业务逻辑只读，不做任何修改。
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FFI_SRC_REL = Path("crates/ffi/src")
SURFACE_REL = Path("contracts/mobile/ffi-surface.json")
SCHEMA_VERSION = 1

# ---------------------------------------------------------------------------
# 源码预处理与基础解析
# ---------------------------------------------------------------------------

def strip_comments(text: str) -> str:
    """去掉 Rust 行注释与块注释（保留换行以维持行号；本仓库代码字符串内不含 //）。"""
    text = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    kept: list[str] = []
    for line in text.splitlines():
        idx = line.find("//")
        if idx >= 0:
            line = line[:idx]
        kept.append(line)
    return "\n".join(kept)


def match_brace(text: str, open_idx: int) -> int:
    """open_idx 指向 '{'，返回匹配 '}' 的下标；未闭合返回 len(text)。"""
    depth = 0
    i = open_idx
    in_str: str | None = None
    while i < len(text):
        ch = text[i]
        if in_str:
            if ch == "\\":
                i += 2
                continue
            if ch == in_str:
                in_str = None
        elif ch in ('"', "'"):
            in_str = ch
        elif ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return len(text) - 1


class Surface:
    """解析结果：records[name]=字段名列表；methods[id]={owner,name,kind}。"""

    def __init__(self) -> None:
        self.records: dict[str, list[str]] = {}
        self.methods: dict[str, dict] = {}
        self.errors: list[str] = []


def _method_id(owner: str | None, name: str) -> str:
    return f"{owner}.{name}" if owner else name


def parse_ffi_surface(root: Path) -> Surface:
    src_dir = root / FFI_SRC_REL
    surface = Surface()
    if not src_dir.is_dir():
        surface.errors.append(f"缺少 FFI 源码目录：{src_dir.relative_to(root)}")
        return surface

    rs_files = sorted(p for p in src_dir.rglob("*.rs") if p.is_file())

    for path in rs_files:
        rel = path.relative_to(root).as_posix()
        text = strip_comments(path.read_text(encoding="utf-8", errors="replace"))
        # 仅记录本文件导出 impl 块跨度（偏移是文件内坐标，禁止跨文件累积），
        # 用于排除 impl 块内方法被自由函数分支重复收集。
        exported_impl_spans: list[tuple[int, int]] = []

        # 1) #[uniffi::export...] 后紧跟的条目（impl / fn / trait / struct）
        for attr in re.finditer(r"#\[\s*uniffi::export\b([^\]]*)\]", text):
            args = attr.group(1)
            after = text[attr.end():]
            m = re.match(r"\s*(?:pub\s+)?(?:async\s+)?(impl|fn|trait|struct|enum)\b", after)
            if not m:
                continue
            kind = m.group(1)
            if kind == "impl":
                im = re.search(r"impl\s+(?:<[^>]*>\s*)?([A-Za-z_][A-Za-z0-9_]*)", after)
                if not im:
                    continue
                owner = im.group(1)
                brace = after.find("{", im.end())
                if brace < 0:
                    continue
                abs_open = attr.end() + brace
                abs_close = match_brace(text, abs_open)
                exported_impl_spans.append((abs_open, abs_close))
                body = text[abs_open + 1:abs_close]
                for fm in re.finditer(r"\bpub\s+(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)", body):
                    name = fm.group(1)
                    mid = _method_id(owner, name)
                    if mid in surface.methods:
                        surface.errors.append(f"{rel}: 导出方法重复定义：{mid}")
                    surface.methods[mid] = {"id": mid, "owner": owner, "name": name, "kind": "method"}
            elif kind == "fn":
                fm = re.match(r"\s*(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)", after)
                if not fm:
                    continue
                name = fm.group(1)
                abs_start = attr.start()
                if any(lo <= abs_start <= hi for lo, hi in exported_impl_spans):
                    continue  # impl 块内方法已由 impl 扫描收集
                mid = _method_id(None, name)
                if mid in surface.methods:
                    surface.errors.append(f"{rel}: 导出自由函数重复定义：{mid}")
                surface.methods[mid] = {"id": mid, "owner": None, "name": name, "kind": "function"}
            elif kind == "trait":
                tm = re.search(r"trait\s+([A-Za-z_][A-Za-z0-9_]*)", after)
                if not tm:
                    continue
                owner = tm.group(1)
                brace = after.find("{", tm.end())
                if brace < 0:
                    continue
                abs_open = attr.end() + brace
                abs_close = match_brace(text, abs_open)
                body = text[abs_open + 1:abs_close]
                for fm in re.finditer(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)", body):
                    name = fm.group(1)
                    mid = _method_id(owner, name)
                    if mid in surface.methods:
                        surface.errors.append(f"{rel}: 回调方法重复定义：{mid}")
                    surface.methods[mid] = {"id": mid, "owner": owner, "name": name, "kind": "callback-method"}

        # 2) #[derive(uniffi::Record)] struct（允许 derive 与 struct 之间夹其它属性）
        for dm in re.finditer(
            r"#\[[^\]]*?uniffi::Record[^\]]*?\]\s*(?:#\[[^\]]*\]\s*)*(?:pub\s+)?struct\s+([A-Za-z_][A-Za-z0-9_]*)",
            text,
        ):
            name = dm.group(1)
            brace = text.find("{", dm.end())
            if brace < 0:
                continue
            close = match_brace(text, brace)
            body = text[brace + 1:close]
            fields: list[str] = []
            for line in body.splitlines():
                fm = re.match(r"\s*(?:pub\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*:\s*", line)
                if fm:
                    fields.append(fm.group(1))
            if name in surface.records:
                surface.errors.append(f"{rel}: Record 重复定义：{name}")
            surface.records[name] = fields

    return surface


# ---------------------------------------------------------------------------
# 快照读写与双向比对
# ---------------------------------------------------------------------------

def build_snapshot(surface: Surface) -> dict:
    return {
        "schema_version": SCHEMA_VERSION,
        "generated_by": "scripts/check-ffi-surface.py",
        "source": "crates/ffi/src/**/*.rs",
        "records": [
            {"name": name, "fields": surface.records[name]}
            for name in sorted(surface.records)
        ],
        "methods": [surface.methods[mid] for mid in sorted(surface.methods)],
    }


def write_snapshot(root: Path, surface: Surface) -> Path:
    path = root / SURFACE_REL
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(build_snapshot(surface), ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    return path


def load_snapshot(root: Path) -> dict | None:
    path = root / SURFACE_REL
    if not path.exists():
        return None
    return json.loads(path.read_text(encoding="utf-8"))


def compare(surface: Surface, snapshot: dict) -> list[str]:
    errors: list[str] = []
    snap_records = {r["name"]: list(r.get("fields", [])) for r in snapshot.get("records", [])}
    snap_methods = {m["id"]: m for m in snapshot.get("methods", [])}

    code_records = set(surface.records)
    doc_records = set(snap_records)
    for name in sorted(code_records - doc_records):
        errors.append(f"代码新增 Record 但契约未登记：{name}（字段 {surface.records[name]}）；请运行 python3 scripts/check-ffi-surface.py --update")
    for name in sorted(doc_records - code_records):
        errors.append(f"契约声称存在 Record 但 crates/ffi 中已不存在：{name}；请运行 --update 或修正契约")
    for name in sorted(code_records & doc_records):
        code_fields = surface.records[name]
        doc_fields = snap_records[name]
        added = [f for f in code_fields if f not in doc_fields]
        removed = [f for f in doc_fields if f not in code_fields]
        if added:
            errors.append(f"Record {name} 新增字段但契约未更新：{added}")
        if removed:
            errors.append(f"Record {name} 契约字段在代码中已删除：{removed}")

    code_methods = set(surface.methods)
    doc_methods = set(snap_methods)
    for mid in sorted(code_methods - doc_methods):
        m = surface.methods[mid]
        errors.append(
            f"代码新增 FFI 导出{('方法' if m['kind']=='method' else '函数' if m['kind']=='function' else '回调方法')} "
            f"但契约未登记：{mid}；请运行 python3 scripts/check-ffi-surface.py --update"
        )
    for mid in sorted(doc_methods - code_methods):
        errors.append(f"契约声称存在 FFI 导出方法但 crates/ffi 中已不存在：{mid}；请运行 --update 或修正契约")
    return errors


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--update", action="store_true", help="重新生成 contracts/mobile/ffi-surface.json")
    args = parser.parse_args(argv)
    root = args.root.resolve()

    surface = parse_ffi_surface(root)
    if surface.errors:
        for e in surface.errors:
            print(f"ERROR {e}", file=sys.stderr)
        return 1

    if args.update:
        path = write_snapshot(root, surface)
        print(f"已生成 {path.relative_to(root)}：{len(surface.records)} records, {len(surface.methods)} methods")
        return 0

    snapshot = load_snapshot(root)
    if snapshot is None:
        print(
            f"ERROR 缺少机器可读契约 {SURFACE_REL}；请先运行 python3 scripts/check-ffi-surface.py --update",
            file=sys.stderr,
        )
        return 1

    errors = compare(surface, snapshot)
    if errors:
        for e in errors:
            print(f"ERROR {e}", file=sys.stderr)
        print(f"check-ffi-surface: {len(errors)} 处漂移（代码 ↔ {SURFACE_REL}）", file=sys.stderr)
        return 1

    print(
        f"check-ffi-surface: FFI 导出面与 {SURFACE_REL} 一致"
        f"（{len(surface.records)} records, {len(surface.methods)} methods）。"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
