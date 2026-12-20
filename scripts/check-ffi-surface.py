#!/usr/bin/env python3
"""Batch D2（issue #529）/#639：crates/ffi 导出面 ↔ contracts/mobile/ffi-surface.json 双向漂移守卫。

纯 Python 标准库、零编译：静态扫描 ``crates/ffi/src/**/*.rs`` 中所有 UniFFI 导出面：

* ``#[uniffi::export] impl SomeType { pub fn ... }`` 导出块内的方法（含
  ``#[uniffi::constructor]`` 构造器；私有方法与未导出 impl 块不计）；
* ``#[uniffi::export] pub fn ...`` 自由函数；
* ``#[uniffi::export(callback_interface)] trait ...`` 回调接口方法；
* ``#[derive(uniffi::Record)] struct ...`` 记录类型及其**字段名+类型**；
* ``#[derive(uniffi::Enum)] enum ...`` 枚举及其变体（含 tuple/struct 变体字段）；
* ``#[derive(uniffi::Error)] enum ...`` 错误类型及其变体（含 ``#[uniffi(flat_error)]``）。

契约 ``contracts/mobile/ffi-surface.json`` 升级到 schema_version=2：方法登记
``params``（名/类型）、``return_type``、``error_type``（从 ``Result<T, E>`` 解析）、
``async``/``constructor``；Record 字段登记名+类型；新增 ``enums``/``errors`` 段。

UniFFI 官方依据（2026-12-19 抓取，仓库使用 uniffi = "0.33.0"，见 crates/ffi/Cargo.toml）：

* ``#[uniffi::export]`` 可用于 fn / impl / trait，方法参数与返回类型遵循 UniFFI
  类型模型；构造器用 ``#[uniffi::constructor]``：
  https://mozilla.github.io/uniffi-rs/latest/proc_macro/index.html#the-uniffiexport-attribute
  https://mozilla.github.io/uniffi-rs/latest/proc_macro/functions.html
* 可失败函数返回 ``Result<T, E>``，``E`` 必须是 ``#[derive(uniffi::Error)]`` 枚举，
  变体字段默认暴露给外绑语言；``#[uniffi(flat_error)]`` 只暴露变体名：
  https://mozilla.github.io/uniffi-rs/latest/proc_macro/errors.html
* ``#[derive(uniffi::Enum)]`` 支持 fieldless / tuple / named-field 变体：
  https://mozilla.github.io/uniffi-rs/latest/proc_macro/enumerations.html
* ``#[derive(uniffi::Record)]`` 结构体字段可为任意 UniFFI 支持类型：
  https://mozilla.github.io/uniffi-rs/latest/proc_macro/records.html

元数据机制（为何本守卫走源码词法而非读元数据）：UniFFI 0.33 的权威元数据由
``uniffi_meta`` crate（https://docs.rs/uniffi_meta/0.33.0/uniffi_meta/ ，
``FnMetadata``/``MethodMetadata``/``RecordMetadata``/``EnumMetadata``/
``FieldMetadata``/``FnParamMetadata``/``VariantMetadata`` 等）在编译期生成并以
``UNIFFI_META_*`` 符号嵌入产物（见
https://docs.rs/uniffi_meta/0.33.0/uniffi_meta/ 与 uniffi-bindgen 从库中读取元数据的
工作流）。本地禁止 cargo build/check，无法生成/读取该二进制元数据；因此本守卫采用
**与上述官方 proc-macro 约束一致的源码词法提取**（不调用 cargo/rustc）。若未来允许
编译，可新增 ``--metadata FILE`` 直接校验 ``uniffi_meta`` 序列化结果作为第二权威源。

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
SCHEMA_VERSION = 2

# ---------------------------------------------------------------------------
# 源码预处理与基础解析
# ---------------------------------------------------------------------------

def _is_char_literal(text: str, i: int) -> bool:
    """``'`` 处是否为 Rust 字符字面量（``'a'`` / ``'{'`` / ``'\\n'``），否则视为生命周期。"""
    n = len(text)
    if i + 1 >= n:
        return False
    if text[i + 1] == "\\":
        j = i + 2
        while j < n and text[j] != "'":
            j += 1
        return j < n
    return i + 2 < n and text[i + 2] == "'"


def strip_comments(text: str) -> str:
    """把 Rust 行/块注释替换为空格（保留换行与长度，维持下标/行号）；字符串/字符字面量原样保留。

    与旧实现的区别：字符串内的 ``//``（如 ``"http://x"``）不会被误截；字符字面量
    （``'{'``）与生命周期（``'a``）也不会被当成字符串起止。
    """
    out = list(text)
    i, n = 0, len(text)
    state = "code"  # code | str | line | block
    while i < n:
        ch = text[i]
        if state == "code":
            if ch == '"':
                state = "str"
                i += 1
                continue
            if ch == "'" and _is_char_literal(text, i):
                # 整个字符字面量原样保留（其中可能含 { }，match_pair 会跳过）。
                j = i + 1
                if text[j] == "\\":
                    j += 2
                else:
                    j += 1
                if j < n and text[j] == "'":
                    j += 1
                i = j
                continue
            if ch == "/" and i + 1 < n and text[i + 1] == "/":
                state = "line"
                out[i] = out[i + 1] = " "
                i += 2
                continue
            if ch == "/" and i + 1 < n and text[i + 1] == "*":
                state = "block"
                out[i] = out[i + 1] = " "
                i += 2
                continue
            i += 1
            continue
        if state == "str":
            # 字符串原样保留；仅跟踪转义与闭合引号，避免把其中的 // 当注释。
            if ch == "\\":
                i += 2
                continue
            if ch == '"':
                state = "code"
            i += 1
            continue
        if state == "line":
            if ch == "\n":
                state = "code"
            else:
                out[i] = " "
            i += 1
            continue
        # block
        if ch == "*" and i + 1 < n and text[i + 1] == "/":
            out[i] = out[i + 1] = " "
            state = "code"
            i += 2
            continue
        if ch != "\n":
            out[i] = " "
        i += 1
    return "".join(out)


def match_pair(text: str, open_idx: int) -> int:
    """open_idx 指向 ``(``/``[``/``{``，返回匹配闭括号下标；未闭合返回 len(text)-1。

    字符串与字符字面量内的括号不计；生命周期 ``'a`` 不进入字符串状态。
    """
    opener = text[open_idx]
    closer = {"(": ")", "[": "]", "{": "}", "<": ">"}[opener]
    depth = 0
    i = open_idx
    in_str = False
    while i < len(text):
        ch = text[i]
        if in_str:
            if ch == "\\":
                i += 2
                continue
            if ch == '"':
                in_str = False
        elif ch == '"':
            in_str = True
        elif ch == "'" and _is_char_literal(text, i):
            j = i + 1
            if text[j] == "\\":
                j += 2
            else:
                j += 1
            if j < len(text) and text[j] == "'":
                i = j + 1
                continue
        elif ch == opener:
            depth += 1
        elif ch == closer:
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return len(text) - 1


def match_brace(text: str, open_idx: int) -> int:
    return match_pair(text, open_idx)


def _consume_char_literal(s: str, i: int) -> int | None:
    """若 ``s[i]`` 是 Rust 字符字面量，返回字面量结束后的下标；否则（生命周期 ``'a``）返回 None。"""
    if not _is_char_literal(s, i):
        return None
    j = i + 1
    if j < len(s) and s[j] == "\\":
        j += 2
    else:
        j += 1
    if j < len(s) and s[j] == "'":
        j += 1
    return j


def split_top_level(s: str, sep: str = ",") -> list[str]:
    """按顶层分隔符切分（忽略 ``()[]{}<>`` 与字符串/字符字面量内的分隔符）。

    #656 词法修复：
    * 字符字面量（``','``/``'}'``/``'\\n'``）整体跳过，其内的分隔符/括号不参与深度；
    * ``<<``/``>>``/``<=``/``>=``/``->``/``=>`` 等运算符不被当成泛型括号，避免
      ``1 << 2`` 这类 const 泛型/移位表达式把后续顶层逗号吞掉；
    * 字符串字面量（含转义）整体跳过；泛型 ``<>`` 仅在真正的括号位置计深度。
    """
    parts: list[str] = []
    depth = 0
    cur: list[str] = []
    i, n = 0, len(s)
    while i < n:
        ch = s[i]
        # 字符串字面量：整体保留并跳过转义引号。
        if ch == '"':
            j = i + 1
            while j < n:
                if s[j] == "\\":
                    j += 2
                    continue
                if s[j] == '"':
                    j += 1
                    break
                j += 1
            cur.append(s[i:j])
            i = j
            continue
        # 字符字面量（区别于生命周期 'a）。
        if ch == "'":
            end = _consume_char_literal(s, i)
            if end is not None:
                cur.append(s[i:end])
                i = end
                continue
        # 开侧双字符运算符：移位/比较（<< <=），不改变泛型深度。
        if ch == "<" and i + 1 < n and s[i + 1] in "<=":
            cur.append(s[i:i + 2])
            i += 2
            continue
        # 闭侧比较运算符 >=：整体跳过，不做泛型闭合。
        # 绝不能把 `>>` 当一个 token 吞掉：`Vec<Vec<i32>>` 的两个 `>` 是两层泛型
        # 闭合，必须逐字符走下面的深度递减（#670 词法盲区修复）。
        if ch == ">" and i + 1 < n and s[i + 1] == "=":
            cur.append(s[i:i + 2])
            i += 2
            continue
        # 箭头/胖箭头的收尾 '>'（-> / =>）：运算符，不做泛型闭合，避免深度变负；
        # HRTB `for<'a> Fn(...) -> &'a str` 内部的 -> 同样在此跳过。
        if ch == ">" and i > 0 and s[i - 1] in "=-":
            cur.append(ch)
            i += 1
            continue
        if ch in "([{<":
            depth += 1
            cur.append(ch)
            i += 1
            continue
        if ch in ")]}>":
            if depth > 0:
                depth -= 1
            cur.append(ch)
            i += 1
            continue
        if ch == sep and depth == 0:
            piece = "".join(cur).strip()
            if piece:
                parts.append(piece)
            cur = []
            i += 1
            continue
        cur.append(ch)
        i += 1
    tail = "".join(cur).strip()
    if tail:
        parts.append(tail)
    return parts


def normalize_type(t: str) -> str:
    """折叠空白、去掉多余空格，保留 ``&``/``Option<..>``/``Vec<..>`` 等形状。"""
    t = re.sub(r"\s+", " ", t).strip()
    t = t.replace(" & ", "&").replace("& ", "&")
    return t


# ---------------------------------------------------------------------------
# 签名解析
# ---------------------------------------------------------------------------

FN_RE = re.compile(r"\b(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)")
ASYNC_FN_PREFIX = re.compile(r"\basync\s+fn\b")
CONSTRUCTOR_ATTR = re.compile(r"#\[\s*uniffi::constructor\b")
UNIFFI_EXPORT_ATTR = re.compile(r"#\[\s*uniffi::export\b([^\]]*)\]")


def _parse_result_return(ret: str) -> tuple[str, str | None]:
    """``Result<T, E>`` → (T, E)；否则 (ret, None)。"""
    m = re.match(r"\s*Result\s*<(.*)>\s*$", ret, flags=re.S)
    if not m:
        return normalize_type(ret), None
    inner = m.group(1)
    args = split_top_level(inner)
    if len(args) >= 2:
        return normalize_type(args[0]), normalize_type(args[1])
    return normalize_type(ret), None


def parse_fn_header(body: str, m: re.Match) -> dict | None:
    """从 ``fn name(..) -> Ret {`` 匹配中解析参数/返回/错误类型。"""
    name = m.group(1)
    is_async = bool(ASYNC_FN_PREFIX.search(body[m.start():m.end()]))
    paren = body.find("(", m.end())
    if paren < 0:
        return None
    paren_close = match_pair(body, paren)
    params_text = body[paren + 1:paren_close]
    # 定位返回类型与函数体/分号结束。
    i = paren_close + 1
    n = len(body)
    while i < n and body[i] in " \t\r\n":
        i += 1
    ret_text = ""
    if body[i:i + 2] == "->":
        i += 2
        while i < n and body[i] in " \t\r\n":
            i += 1
        start = i
        depth = 0
        while i < n:
            ch = body[i]
            # 函数体/ trait 方法结束符：必须在深度 0 优先判定，否则 '{' 会被当成泛型括号吞掉。
            if depth == 0 and ch in "{;":
                ret_text = body[start:i]
                break
            # 深度 0 的 where 子句是返回类型边界：其后是泛型约束，不属于返回类型。
            if (
                depth == 0
                and ch == "w"
                and body[i:i + 5] == "where"
                and (i == start or not (body[i - 1].isalnum() or body[i - 1] == "_"))
            ):
                after = body[i + 5] if i + 5 < n else ""
                if after == "" or not (after.isalnum() or after == "_"):
                    ret_text = body[start:i].rstrip()
                    break
            # 运算符不改变泛型深度：<< <= >=，以及 -> / => 的收尾 '>'。
            # HRTB 返回类型 `impl for<'a> Fn(&'a u8) -> &'a str` 内部的 -> 必须跳过，
            # 否则其 '>' 会把深度打成负数，导致函数体 '{' 停止条件失效（#670）。
            if ch == "<" and i + 1 < n and body[i + 1] in "<=":
                i += 2
                continue
            if ch == ">" and i + 1 < n and body[i + 1] == "=":
                i += 2
                continue
            if ch == ">" and i > 0 and body[i - 1] in "=-":
                i += 1
                continue
            if ch in "([{<":
                depth += 1
            elif ch in ")]}>" and depth > 0:
                depth -= 1
            i += 1
    params: list[dict] = []
    for raw in split_top_level(params_text):
        p = raw.strip()
        # 接收者 self/&self/&mut self/mut self 不是外绑参数（UniFFI 方法参数不含 receiver）。
        recv = p.replace("&", "").replace("mut", "").strip()
        if recv == "self":
            continue
        p = re.sub(r"^mut\s+", "", p)
        if ":" in p:
            pname, ptype = p.split(":", 1)
            pname = pname.strip().lstrip("&").strip()
            ptype = normalize_type(ptype)
        else:
            # 无类型的异常形态（如宏生成），保留原文名。
            pname, ptype = p, ""
        if pname:
            params.append({"name": pname, "type": ptype})
    return_type, error_type = _parse_result_return(ret_text) if ret_text else ("", None)
    return {
        "name": name,
        "async": is_async,
        "params": params,
        "return_type": return_type,
        "error_type": error_type,
    }


def _immediate_attrs(body: str, fn_start: int) -> str:
    """只取紧邻 fn 之前、连续的 ``#[...]`` 属性块文本（跳过空白），避免把上一个方法的属性误算进来。"""
    i = fn_start
    blocks: list[str] = []
    n = len(body)
    while i > 0:
        j = i
        while j > 0 and body[j - 1] in " \t\r\n":
            j -= 1
        if j <= 0 or body[j - 1] != "]":
            break
        # 从闭合 ']' 向前找配对 '['。
        depth = 0
        k = j - 1
        while k >= 0:
            if body[k] == "]":
                depth += 1
            elif body[k] == "[":
                depth -= 1
                if depth == 0:
                    break
            k -= 1
        if k < 0 or k <= 0 or body[k - 1] != "#":
            break
        blocks.append(body[k - 1:j])
        i = k - 1  # 继续向前找紧邻的上一个属性块
    return " ".join(reversed(blocks))


def iter_fn_headers(body: str, require_pub: bool = False):
    """产出 (header, abs_start, is_constructor)。

    ``require_pub=True`` 用于 impl 方法/自由函数：UniFFI 只导出 ``pub`` 项，
    私有方法、``pub(crate)`` 与 ``#[test]`` 关联函数不得计入；trait 回调方法
    本身没有 ``pub`` 关键字，调用方传 False。
    """
    for m in FN_RE.finditer(body):
        if require_pub and not re.match(r"\s*pub\s+", m.group(0)):
            continue
        header = parse_fn_header(body, m)
        if header is None:
            continue
        prefix = _immediate_attrs(body, m.start())
        is_ctor = bool(CONSTRUCTOR_ATTR.search(prefix))
        yield header, m.start(), is_ctor


# ---------------------------------------------------------------------------
# 类型解析（Record / Enum / Error）
# ---------------------------------------------------------------------------

DERIVE_RE = re.compile(r"#\[\s*derive\s*\(([^)]*)\)\s*\]")
ITEM_AFTER_DERIVE = re.compile(
    r"\s*(?:#\[[^\]]*\]\s*)*(?:pub\s+)?(struct|enum)\s+([A-Za-z_][A-Za-z0-9_]*)"
)


def _skip_attrs_and_ws(text: str, i: int) -> int:
    n = len(text)
    while i < n:
        while i < n and text[i] in " \t\r\n":
            i += 1
        if text.startswith("#[", i):
            close = match_pair(text, i + 1)  # '[' 配对 ']'
            i = close + 1
            continue
        break
    return i


def parse_record_body(body: str) -> list[dict]:
    fields: list[dict] = []
    for chunk in split_top_level(body):
        fm = re.match(r"\s*(?:pub\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(.+?)\s*$", chunk, flags=re.S)
        if fm:
            fields.append({"name": fm.group(1), "type": normalize_type(fm.group(2))})
    return fields


def _strip_leading_attrs(chunk: str) -> str:
    """剥离变体/字段前连续的 ``#[...]`` 属性块（如 ``#[error("...")]``、``#[cfg(...)]``）。"""
    i, n = 0, len(chunk)
    while True:
        while i < n and chunk[i] in " \t\r\n":
            i += 1
        if chunk.startswith("#[", i):
            close = match_pair(chunk, i + 1)
            i = close + 1
            continue
        break
    return chunk[i:].strip()


def parse_enum_variants(body: str) -> list[dict]:
    variants: list[dict] = []
    for raw_chunk in split_top_level(body):
        chunk = _strip_leading_attrs(raw_chunk)
        if not chunk:
            continue
        vm = re.match(r"([A-Za-z_][A-Za-z0-9_]*)\s*(.*)$", chunk, flags=re.S)
        if not vm:
            continue
        vname = vm.group(1)
        rest = vm.group(2).strip()
        # 去掉显式判别值 `= 3`（unit 变体）。
        rest = re.sub(r"\s*=\s*[^,]+$", "", rest).strip()
        shape = "unit"
        fields: list[dict] = []
        if rest.startswith("("):
            close = match_pair(rest, 0)
            inner = rest[1:close]
            shape = "tuple"
            for idx, t in enumerate(split_top_level(inner)):
                fields.append({"name": str(idx), "type": normalize_type(t)})
        elif rest.startswith("{"):
            close = match_pair(rest, 0)
            inner = rest[1:close]
            shape = "struct"
            for fchunk in split_top_level(inner):
                fchunk = _strip_leading_attrs(fchunk)
                fm = re.match(r"\s*([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(.+?)\s*$", fchunk, flags=re.S)
                if fm:
                    fields.append({"name": fm.group(1), "type": normalize_type(fm.group(2))})
        variants.append({"name": vname, "shape": shape, "fields": fields})
    return variants


class Surface:
    """解析结果。

    records[name] = [{"name","type"}]；enums/errors[name] = {"variants":[...], ...}；
    methods[id] = {id,owner,name,kind,async,constructor,params,return_type,error_type}。
    """

    def __init__(self) -> None:
        self.records: dict[str, list[dict]] = {}
        self.enums: dict[str, dict] = {}
        self.error_types: dict[str, dict] = {}
        self.methods: dict[str, dict] = {}
        # 解析期诊断（缺目录/重复定义等）；历史命名 errors，测试与 main 均按列表使用。
        self.errors: list[str] = []


def _method_id(owner: str | None, name: str) -> str:
    return f"{owner}.{name}" if owner else name


_IMPL_NON_OWNER_TOKENS = {
    "dyn", "where", "for", "impl", "pub", "crate", "self", "Self", "unsafe", "async",
}


def _strip_trailing_generics(type_part: str) -> str:
    """去掉类型名尾部平衡泛型参数，如 ``Bar<T, U>`` / ``crate::foo::Bar<Vec<T>>`` → ``Bar``。"""
    t = type_part.strip()
    while t.endswith(">"):
        depth = 0
        cut = -1
        for k in range(len(t) - 1, -1, -1):
            if t[k] == ">":
                depth += 1
            elif t[k] == "<":
                depth -= 1
                if depth == 0:
                    cut = k
                    break
        if cut < 0:
            break
        t = t[:cut].rstrip()
    return t


def _impl_header(after: str) -> tuple[str, int] | None:
    """解析 ``impl [Generics] Trait for Type {`` / ``impl [Generics] Type {``。

    返回 ``(owner, body_open_brace_index_in_after)``。owner 取**实现类型**：
    ``for`` 之后的类型（trait impl），或固有 impl 的首个类型；取最后路径段。
    #656：旧正则 ``impl\\s+...([A-Za-z_]...)`` 在 ``impl Trait for Type`` 下会把
    trait 名误当 owner，导致方法 ID 归属错误。
    """
    m = re.match(r"\s*impl\b", after)
    if not m:
        return None
    n = len(after)
    i = m.end()

    def skip_ws(j: int) -> int:
        while j < n and after[j] in " \t\r\n":
            j += 1
        return j

    i = skip_ws(i)
    # impl 自身的泛型参数列表（如 ``impl<T>``）。
    if i < n and after[i] == "<":
        close = match_pair(after, i)
        i = close + 1
        i = skip_ws(i)

    depth = 0
    for_idx = -1
    where_idx = -1
    brace = -1
    j = i
    while j < n:
        ch = after[j]
        if depth == 0 and ch == "{":
            brace = j
            break
        if ch in "<([{":
            depth += 1
        elif ch in ">)]}":
            if depth > 0:
                depth -= 1
        elif depth == 0:
            prev_ok = j == 0 or not (after[j - 1].isalnum() or after[j - 1] == "_")
            if prev_ok and re.match(r"for\b", after[j:]):
                for_idx = j
            elif prev_ok and re.match(r"where\b", after[j:]):
                where_idx = j
        j += 1
    if brace < 0:
        return None

    type_end = where_idx if 0 <= where_idx < brace else brace
    if for_idx >= 0:
        type_part = after[for_idx + 3:type_end]
    else:
        type_part = after[i:type_end]
    type_part = _strip_trailing_generics(type_part)
    idents = [
        tok for tok in re.findall(r"[A-Za-z_][A-Za-z0-9_]*", type_part)
        if tok not in _IMPL_NON_OWNER_TOKENS
    ]
    if not idents:
        return None
    return idents[-1], brace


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
        exported_impl_spans: list[tuple[int, int]] = []

        # 1) #[uniffi::export...] 后紧跟的条目（impl / fn / trait）
        for attr in UNIFFI_EXPORT_ATTR.finditer(text):
            after = text[attr.end():]
            m = re.match(r"\s*(?:pub\s+)?(?:async\s+)?(impl|fn|trait|struct|enum)\b", after)
            if not m:
                continue
            kind = m.group(1)
            if kind == "impl":
                impl_info = _impl_header(after)
                if impl_info is None:
                    continue
                owner, brace = impl_info
                abs_open = attr.end() + brace
                abs_close = match_brace(text, abs_open)
                exported_impl_spans.append((abs_open, abs_close))
                body = text[abs_open + 1:abs_close]
                for header, _start, is_ctor in iter_fn_headers(body, require_pub=True):
                    name = header["name"]
                    mid = _method_id(owner, name)
                    if mid in surface.methods:
                        surface.errors.append(f"{rel}: 导出方法重复定义：{mid}")
                    surface.methods[mid] = {
                        "id": mid, "owner": owner, "name": name, "kind": "method",
                        "async": header["async"], "constructor": is_ctor,
                        "params": header["params"], "return_type": header["return_type"],
                        "error_type": header["error_type"],
                    }
            elif kind == "fn":
                fm = re.match(r"\s*(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)", after)
                if not fm:
                    continue
                if not re.match(r"\s*pub\s+", fm.group(0)):
                    # 自由函数导出必须是 pub；非 pub 项 UniFFI 不会导出。
                    continue
                name = fm.group(1)
                abs_start = attr.start()
                if any(lo <= abs_start <= hi for lo, hi in exported_impl_spans):
                    continue  # impl 块内方法已由 impl 扫描收集
                # 用整文件文本解析该自由函数签名。
                fn_m = FN_RE.search(text, attr.end())
                header = parse_fn_header(text, fn_m) if fn_m else None
                mid = _method_id(None, name)
                if mid in surface.methods:
                    surface.errors.append(f"{rel}: 导出自由函数重复定义：{mid}")
                surface.methods[mid] = {
                    "id": mid, "owner": None, "name": name, "kind": "function",
                    "async": bool(header and header["async"]), "constructor": False,
                    "params": header["params"] if header else [],
                    "return_type": header["return_type"] if header else "",
                    "error_type": header["error_type"] if header else None,
                }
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
                for header, _start, _is_ctor in iter_fn_headers(body):
                    name = header["name"]
                    mid = _method_id(owner, name)
                    if mid in surface.methods:
                        surface.errors.append(f"{rel}: 回调方法重复定义：{mid}")
                    surface.methods[mid] = {
                        "id": mid, "owner": owner, "name": name, "kind": "callback-method",
                        "async": header["async"], "constructor": False,
                        "params": header["params"], "return_type": header["return_type"],
                        "error_type": header["error_type"],
                    }

        # 2) derive(uniffi::Record / Enum / Error) 类型
        for dm in DERIVE_RE.finditer(text):
            derive_args = dm.group(1)
            is_record = "uniffi::Record" in derive_args
            is_enum = "uniffi::Enum" in derive_args
            is_error = "uniffi::Error" in derive_args
            if not (is_record or is_enum or is_error):
                continue
            item_pos = _skip_attrs_and_ws(text, dm.end())
            im = ITEM_AFTER_DERIVE.match(text, item_pos)
            if not im:
                continue
            item_kind, name = im.group(1), im.group(2)
            if item_kind != "struct" and item_kind != "enum":
                continue
            brace = text.find("{", im.end())
            if brace < 0:
                continue
            close = match_brace(text, brace)
            body = text[brace + 1:close]
            if is_record and item_kind == "struct":
                fields = parse_record_body(body)
                if name in surface.records:
                    surface.errors.append(f"{rel}: Record 重复定义：{name}")
                surface.records[name] = fields
            if item_kind == "enum" and (is_enum or is_error):
                variants = parse_enum_variants(body)
                if is_error:
                    prefix = text[dm.start():brace]
                    flat = "flat_error" in prefix
                    if name in surface.error_types:
                        surface.errors.append(f"{rel}: Error 重复定义：{name}")
                    surface.error_types[name] = {"variants": variants, "flat_error": flat}
                if is_enum:
                    if name in surface.enums:
                        surface.errors.append(f"{rel}: Enum 重复定义：{name}")
                    surface.enums[name] = {"variants": variants}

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
        "enums": [
            {"name": name, "variants": surface.enums[name]["variants"]}
            for name in sorted(surface.enums)
        ],
        "errors": [
            {
                "name": name,
                "flat_error": surface.error_types[name].get("flat_error", False),
                "variants": surface.error_types[name]["variants"],
            }
            for name in sorted(surface.error_types)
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


def _norm_params(params: list) -> list[tuple[str, str]]:
    out = []
    for p in params or []:
        if isinstance(p, dict):
            out.append((str(p.get("name", "")), normalize_type(str(p.get("type", "")))))
        else:
            out.append((str(p), ""))
    return out


def compare(surface: Surface, snapshot: dict) -> list[str]:
    errors: list[str] = []

    # ---- 契约 schema 版本（#656：此前缺失/过旧版本不会被拦截）----
    doc_version = snapshot.get("schema_version")
    if doc_version != SCHEMA_VERSION:
        errors.append(
            f"契约 schema_version={doc_version!r} 与脚本支持的 {SCHEMA_VERSION} 不一致；"
            f"请运行 python3 scripts/check-ffi-surface.py --update 重新生成契约"
        )

    # ---- Records（字段名+类型）----
    snap_records = {r["name"]: r for r in snapshot.get("records", [])}
    code_records = set(surface.records)
    doc_records = set(snap_records)
    for name in sorted(code_records - doc_records):
        errors.append(f"代码新增 Record 但契约未登记：{name}（字段 {surface.records[name]}）；请运行 python3 scripts/check-ffi-surface.py --update")
    for name in sorted(doc_records - code_records):
        errors.append(f"契约声称存在 Record 但 crates/ffi 中已不存在：{name}；请运行 --update 或修正契约")
    for name in sorted(code_records & doc_records):
        code_fields = {f["name"]: f["type"] for f in surface.records[name]}
        doc_fields = {}
        for f in snap_records[name].get("fields", []):
            if isinstance(f, dict):
                doc_fields[f["name"]] = normalize_type(str(f.get("type", "")))
            else:  # 旧 schema 仅字段名
                doc_fields[str(f)] = ""
        added = [n for n in code_fields if n not in doc_fields]
        removed = [n for n in doc_fields if n not in code_fields]
        if added:
            errors.append(f"Record {name} 新增字段但契约未更新：{added}")
        if removed:
            errors.append(f"Record {name} 契约字段在代码中已删除：{removed}")
        for fname in sorted(set(code_fields) & set(doc_fields)):
            if doc_fields[fname] and code_fields[fname] != doc_fields[fname]:
                errors.append(
                    f"Record {name} 字段 {fname} 类型漂移：代码={code_fields[fname]!r} "
                    f"契约={doc_fields[fname]!r}"
                )

    # ---- Enums / Errors（变体结构）----
    def compare_variant_types(code_map: dict, snap_list: list, label: str,
                             compare_flat_error: bool = False) -> None:
        snap_map = {e["name"]: e for e in snap_list}
        code_names = set(code_map)
        doc_names = set(snap_map)
        for name in sorted(code_names - doc_names):
            errors.append(f"代码新增 {label} 但契约未登记：{name}；请运行 --update")
        for name in sorted(doc_names - code_names):
            errors.append(f"契约声称存在 {label} 但 crates/ffi 中已不存在：{name}；请运行 --update 或修正契约")
        for name in sorted(code_names & doc_names):
            # #656：Error 的 flat_error 标记此前从未参与比较，补齐双向漂移检测。
            if compare_flat_error:
                code_flat = bool(code_map[name].get("flat_error", False))
                doc_flat = bool(snap_map[name].get("flat_error", False))
                if code_flat != doc_flat:
                    errors.append(
                        f"Error {name} flat_error 标记漂移：代码={code_flat} 契约={doc_flat}；"
                        f"请运行 python3 scripts/check-ffi-surface.py --update"
                    )
            code_vars = {v["name"]: v for v in code_map[name]["variants"]}
            doc_vars = {v["name"]: v for v in snap_map[name].get("variants", [])}
            for vname in sorted(set(code_vars) - set(doc_vars)):
                errors.append(f"{label} {name} 新增变体但契约未更新：{vname}")
            for vname in sorted(set(doc_vars) - set(code_vars)):
                errors.append(f"{label} {name} 契约变体在代码中已删除：{vname}")
            for vname in sorted(set(code_vars) & set(doc_vars)):
                cv, dv = code_vars[vname], doc_vars[vname]
                if cv.get("shape") != dv.get("shape"):
                    errors.append(
                        f"{label} {name}.{vname} 变体形状漂移：代码={cv.get('shape')} "
                        f"契约={dv.get('shape')}"
                    )
                code_f = [(f["name"], f["type"]) for f in cv.get("fields", [])]
                doc_f = []
                for f in dv.get("fields", []):
                    if isinstance(f, dict):
                        doc_f.append((str(f.get("name", "")), normalize_type(str(f.get("type", "")))))
                    else:
                        doc_f.append((str(f), ""))
                if code_f != doc_f:
                    errors.append(
                        f"{label} {name}.{vname} 变体字段漂移：代码={code_f} 契约={doc_f}"
                    )

    compare_variant_types(surface.enums, snapshot.get("enums", []), "Enum")
    compare_variant_types(surface.error_types, snapshot.get("errors", []), "Error",
                           compare_flat_error=True)

    # ---- Methods（参数/返回/错误类型）----
    snap_methods = {m["id"]: m for m in snapshot.get("methods", [])}
    code_methods = set(surface.methods)
    doc_methods = set(snap_methods)
    for mid in sorted(code_methods - doc_methods):
        m = surface.methods[mid]
        kind_cn = {"method": "方法", "function": "函数", "callback-method": "回调方法"}[m["kind"]]
        errors.append(
            f"代码新增 FFI 导出{kind_cn}但契约未登记：{mid}；请运行 python3 scripts/check-ffi-surface.py --update"
        )
    for mid in sorted(doc_methods - code_methods):
        errors.append(f"契约声称存在 FFI 导出方法但 crates/ffi 中已不存在：{mid}；请运行 --update 或修正契约")
    for mid in sorted(code_methods & doc_methods):
        cm = surface.methods[mid]
        dm = snap_methods[mid]
        code_params = _norm_params(cm.get("params"))
        doc_params = _norm_params(dm.get("params"))
        if code_params != doc_params:
            errors.append(f"FFI 方法 {mid} 参数签名漂移：代码={code_params} 契约={doc_params}")
        if cm.get("return_type", "") != dm.get("return_type", ""):
            errors.append(
                f"FFI 方法 {mid} 返回类型漂移：代码={cm.get('return_type')!r} "
                f"契约={dm.get('return_type')!r}"
            )
        if (cm.get("error_type") or None) != (dm.get("error_type") or None):
            errors.append(
                f"FFI 方法 {mid} 错误类型漂移：代码={cm.get('error_type')!r} "
                f"契约={dm.get('error_type')!r}"
            )
        if bool(cm.get("async")) != bool(dm.get("async")):
            errors.append(f"FFI 方法 {mid} async 标记漂移：代码={cm.get('async')} 契约={dm.get('async')}")
        if bool(cm.get("constructor")) != bool(dm.get("constructor")):
            errors.append(f"FFI 方法 {mid} constructor 标记漂移：代码={cm.get('constructor')} 契约={dm.get('constructor')}")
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
        print(
            f"已生成 {path.relative_to(root)}：{len(surface.records)} records, "
            f"{len(surface.enums)} enums, {len(surface.error_types)} errors, {len(surface.methods)} methods"
        )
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
        f"（{len(surface.records)} records, {len(surface.enums)} enums, "
        f"{len(surface.error_types)} errors, {len(surface.methods)} methods）。"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
