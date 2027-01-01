#!/usr/bin/env python3
"""#571 方向 3 阶段 3：wallet / commerce / ledger 单向分层 + commerce 异步收敛守卫。

背景
----
``scripts/dep_graph_guard.py`` 已在 **Cargo 依赖层**锁死资金链路方向：

* ``wxlike-platform`` 不得直连 ``wxlike-ledger``（余额域必须经 commerce 编排，
  不能跳过订单/红包直接写复式账本）；
* ``wxlike-commerce`` 不得反向依赖 ``wxlike-platform``；
* ``wxlike-ledger`` 是最底层，不得依赖 ``wxlike-commerce`` / ``wxlike-platform``。

本守卫在 **源码 use/路径层**补一道纵深防御（即使将来有人改了 Cargo.toml 也会被
源码引用抓到），并把 ``server/src/commerce_mount.rs`` 阶段 3 已落地的异步收敛
形态钉成回归断言：

1. 四个 HTTP 入口（动作分发 / 回调台账 / 供应商回调 / 旧 webhook）与后台 sweep
   已随 commerce 域原生 async 化：入口内必须直接 ``.await`` 异步域调用，
   不得再包 ``tokio::task::spawn_blocking`` / ``block_on`` 阻塞桥；
2. 后台 worker 固定数量、由 ``spawn_commerce_workers`` 返回
   ``Vec<JoinHandle<()>>`` 交给 Stack 托管生命周期，**不允许按请求
   ``tokio::spawn``  detached 任务**（文件内 ``tokio::spawn`` 只允许出现在 worker
   工厂一处）。

扫描只看真实生产代码的调用形态：注释 / 字符串 / ``#[cfg(test)]`` 测试项会先被
遮蔽，避免注释讨论或测试文本误报/掩盖；``use tokio::spawn;`` 后的裸 ``spawn(...)``
与 ``package = "..."`` 重命名别名同样按真实调用/真实包名识别。只做文本/结构扫描，
不跑 cargo、不编译。退出码：0 干净 / 1 有违规 / 2 守卫自身异常。

用法：
    python3 scripts/wallet_layering_guard.py            # 扫本仓库
    python3 scripts/wallet_layering_guard.py --root DIR # 扫任意目录（注入自测）
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys
import tomllib

ROOT = pathlib.Path(__file__).resolve().parents[1]

# 源码层禁边：key = 被扫描的生产源码目录（相对仓库根），value = 该目录生产源码里
# 禁止出现的 crate 引用片段（Rust 标识符形式，下划线）。与 dep_graph_guard 的
# 资金链路约束对齐。
# 注意：platform -> commerce 是 RFC 规划的**目标方向**（未来余额域经 commerce 编排），
# 当前尚未接线，故不在此禁止；这里只锁“跳过 commerce 直连 ledger”与反向依赖。
SOURCE_FORBIDDEN: dict[str, tuple[str, ...]] = {
    "crates/features/commerce/src": ("wxlike_platform",),
    "crates/platform/src": ("wxlike_ledger",),
    "crates/ledger/src": ("wxlike_commerce", "wxlike_platform"),
}

COMMERCE_MOUNT_REL = pathlib.Path("server/src/commerce_mount.rs")

# 四个 HTTP 入口 + 一个后台 sweep：已原生 async，入口体内必须直接 await 域调用。
OFFLOAD_HANDLERS: tuple[str, ...] = (
    "run_action",
    "callback_lookup",
    "provider_callback",
    "payment_webhook",
)
# run_sweep 是后台 sweep 入口，同样逐函数体校验直接 await（#656 补登记）。
OFFLOAD_FNS: tuple[str, ...] = OFFLOAD_HANDLERS + ("run_sweep",)

# 后台 worker 工厂的稳定签名：返回句柄 Vec，生命周期由组合根/Stack 托管。
WORKER_FACTORY_SIGNATURE = (
    "pub fn spawn_commerce_workers(commerce: Arc<Commerce>) "
    "-> Vec<tokio::task::JoinHandle<()>>"
)

# 匹配真正的 Rust 路径/use 引用（词边界），避免误报注释里的架构讨论。
_SPAWN_BLOCKING_RE = re.compile(r"tokio::task::spawn_blocking\s*\(")
_BLOCK_ON_RE = re.compile(r"\.block_on\s*\(")
_TOKIO_SPAWN_RE = re.compile(r"\btokio::spawn\s*\(")
_TOP_FN_RE = re.compile(
    r"^(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z0-9_]+)\b", re.MULTILINE
)

# 注释与字符串/字符字面量的遮蔽由单遍状态机 _mask_comments_and_literals 完成
# （#670：旧实现先跑字符串正则再剥注释，注释里的引号会破坏词法，且 r#"..."# 的
# 开闭 # 数量独立、非贪婪会提前闭合）。
_CFG_TEST_ATTR_RE = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")
_USE_SPAWN_SIMPLE_RE = re.compile(
    r"use\s+tokio\s*::\s*spawn\s*(?:as\s+([A-Za-z_][A-Za-z0-9_]*))?\s*;"
)
_USE_SPAWN_BRACE_RE = re.compile(r"use\s+tokio\s*::\s*\{([^}]*)\}\s*;")


def _blank_preserve_newlines(span: str) -> str:
    """把区间内除换行外的字符替换为空格，保持行号/列偏移稳定。"""
    return "".join("\n" if ch == "\n" else " " for ch in span)


def _is_char_literal_at(text: str, i: int) -> bool:
    """``'`` 处是否为 Rust 字符字面量（``'a'`` / ``'{'`` / ``'\\n'`` / ``'\\u{..}'``）。

    否则视为生命周期（``'a`` / ``'static``）：生命周期引号后紧跟标识符且没有闭合
    引号，绝不能被当成字符字面量起点吞掉后续真实代码。
    """
    n = len(text)
    if i + 1 >= n:
        return False
    if text[i + 1] == "\\":
        j = i + 2
        while j < n and text[j] != "'":
            j += 1
        return j < n
    return i + 2 < n and text[i + 2] == "'"


def _raw_string_prefix(text: str, i: int) -> tuple[int, int] | None:
    """若 ``text[i:]`` 以 raw string 前缀（``r#"`` / ``br##"`` / ``cr#"`` / ``r"``）开头，
    返回 ``(开引号下标, # 数量)``；否则返回 None。

    前缀必须是独立 token（前一字符不是标识符字符），避免把 ``bar"x"`` 误判成 raw；
    非 raw 的 C 字符串 ``c"..."`` 不在此识别，回落到普通字符串状态。
    """
    n = len(text)
    j = i
    if text[j] in "bc" and j + 1 < n and text[j + 1] == "r":
        j += 2
    elif text[j] == "r":
        j += 1
    else:
        return None
    hashes = 0
    while j < n and text[j] == "#":
        hashes += 1
        j += 1
    if j < n and text[j] == '"':
        if i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_"):
            return None
        return j, hashes
    return None


def _mask_comments_and_literals(text: str) -> str:
    """单遍词法状态机：把注释与字符串/字符/原始字符串字面量整体换成空格。

    与旧的“先正则遮字符串、再剥注释”不同，这里注释与字面量在同一遍里互斥识别：
    - ``//`` 行注释、``/* */`` 嵌套块注释（注释内的引号不影响词法）；
    - 普通字符串 ``"..."``（``\\`` 转义优先）、字符字面量 ``'...'``（生命周期除外）；
    - 原始字符串 ``r#"..."#`` / ``br##"..."##`` / ``cr#"..."#``，按开引号后的 ``#``
      数量闭环，内部的 ``"``、``//``、``/*`` 都只是普通内容。

    等长替换、保留换行，行号/列偏移稳定；其余生产代码原样保留。
    """
    out = list(text)
    n = len(text)
    i = 0
    state = "code"  # code | line | block | str | raw | char
    block_depth = 0
    raw_hashes = 0
    while i < n:
        ch = text[i]
        if state == "code":
            if ch == "/" and i + 1 < n and text[i + 1] == "/":
                out[i] = out[i + 1] = " "
                state = "line"
                i += 2
                continue
            if ch == "/" and i + 1 < n and text[i + 1] == "*":
                out[i] = out[i + 1] = " "
                state = "block"
                block_depth = 1
                i += 2
                continue
            pref = _raw_string_prefix(text, i)
            if pref is not None:
                state = "raw"
                raw_hashes = pref[1]
                for k in range(i, pref[0] + 1):
                    if text[k] != "\n":
                        out[k] = " "
                i = pref[0] + 1  # 跳过开引号，进入内容
                continue
            if ch == '"':
                out[i] = " "
                state = "str"
                i += 1
                continue
            if ch == "'" and _is_char_literal_at(text, i):
                out[i] = " "
                state = "char"
                i += 1
                continue
            i += 1
            continue
        if state == "line":
            if ch == "\n":
                state = "code"
            else:
                out[i] = " "
            i += 1
            continue
        if state == "block":
            # Rust 块注释允许嵌套：/* a /* b */ c */ 要数到 0 才结束。
            if ch == "/" and i + 1 < n and text[i + 1] == "*":
                block_depth += 1
                out[i] = out[i + 1] = " "
                i += 2
                continue
            if ch == "*" and i + 1 < n and text[i + 1] == "/":
                block_depth -= 1
                out[i] = out[i + 1] = " "
                i += 2
                if block_depth == 0:
                    state = "code"
                continue
            if ch != "\n":
                out[i] = " "
            i += 1
            continue
        if state == "str":
            if ch == "\\":
                if ch != "\n":
                    out[i] = " "
                if i + 1 < n:
                    if text[i + 1] != "\n":
                        out[i + 1] = " "
                    i += 2
                else:
                    i += 1
                continue
            if ch == '"':
                out[i] = " "
                state = "code"
                i += 1
                continue
            if ch != "\n":
                out[i] = " "
            i += 1
            continue
        if state == "raw":
            # 闭合定界符：" 后紧跟与开引号相同数量的 #；raw 字符串无转义。
            if ch == '"' and text[i + 1:i + 1 + raw_hashes] == "#" * raw_hashes:
                for k in range(i, i + 1 + raw_hashes):
                    if text[k] != "\n":
                        out[k] = " "
                state = "code"
                i += 1 + raw_hashes
                continue
            if ch != "\n":
                out[i] = " "
            i += 1
            continue
        # state == "char"
        if ch == "\\":
            if ch != "\n":
                out[i] = " "
            if i + 1 < n:
                if text[i + 1] != "\n":
                    out[i + 1] = " "
                i += 2
            else:
                i += 1
            continue
        if ch == "'":
            out[i] = " "
            state = "code"
            i += 1
            continue
        if ch != "\n":
            out[i] = " "
        i += 1
    return "".join(out)


def _mask_cfg_test_items(text: str) -> str:
    """遮蔽 ``#[cfg(test)]`` 标注的下一个项（fn/mod/impl/use 等）整体。

    注释/字符串已先行遮蔽，故此处花括号配对不会被字符串里的 ``{`` 干扰。
    从后往前替换，避免索引位移。
    """
    spans: list[tuple[int, int]] = []
    for match in _CFG_TEST_ATTR_RE.finditer(text):
        start = match.start()
        j = match.end()
        n = len(text)
        # 跳过属性与可能的后续属性（如 #[test]），定位项体的第一个 { 或声明 ;。
        while j < n and text[j] not in "{};":
            j += 1
        if j >= n:
            continue
        if text[j] == ";":
            end = j + 1
        else:
            depth = 0
            k = j
            while k < n:
                if text[k] == "{":
                    depth += 1
                elif text[k] == "}":
                    depth -= 1
                    if depth == 0:
                        k += 1
                        break
                k += 1
            end = k
        spans.append((start, end))
    for start, end in sorted(spans, reverse=True):
        text = text[:start] + _blank_preserve_newlines(text[start:end]) + text[end:]
    return text


def mask_rust_source(text: str) -> str:
    """返回遮蔽注释/字符串/``#[cfg(test)]`` 测试项后的源码（等长、保留换行）。

    只遮蔽明确的注释、字面量与测试项区间，其余生产代码原样保留，避免把真实
    跨层引用或 spawn 调用一并抹掉（“掩盖”）。
    """
    text = _mask_comments_and_literals(text)
    text = _mask_cfg_test_items(text)
    return text


def _cargo_dep_source_idents(manifest_path: pathlib.Path, forbidden_real: set[str]) -> set[str]:
    """解析 Cargo.toml 依赖表，返回解析到禁边真实包名的源码标识符集合。

    覆盖 ``key = "version"``（key 即真实包名）与 ``key = { package = "real" }``
    重命名（源码里只能用别名 key，下划线形式）。dev/build/target 依赖表也纳入
    别名发现：生产 ``src`` 若引用了禁边 crate，无论它登记在哪张依赖表都算越层。
    """
    if not manifest_path.is_file():
        return set()
    data = tomllib.loads(manifest_path.read_text(encoding="utf-8"))
    tables: list[dict] = [
        data.get("dependencies", {}) or {},
        data.get("dev-dependencies", {}) or {},
        data.get("build-dependencies", {}) or {},
    ]
    for target_table in (data.get("target", {}) or {}).values():
        if isinstance(target_table, dict):
            tables.append(target_table.get("dependencies", {}) or {})
            tables.append(target_table.get("dev-dependencies", {}) or {})
            tables.append(target_table.get("build-dependencies", {}) or {})

    idents: set[str] = set()
    for table in tables:
        for key, spec in table.items():
            real = spec.get("package") if isinstance(spec, dict) else key
            if real in forbidden_real:
                idents.add(key.replace("-", "_"))
                idents.add(real.replace("-", "_"))
    return idents


def scan_source_edges(root: pathlib.Path) -> list[str]:
    """扫描三个资金层 crate 的源码引用方向，返回违规描述列表。"""
    violations: list[str] = []
    for rel_dir, forbidden in SOURCE_FORBIDDEN.items():
        src_dir = root / rel_dir
        if not src_dir.is_dir():
            # 自测夹具可能只建了部分目录；真实仓库三个目录都在。
            continue
        manifest = src_dir.parent / "Cargo.toml"
        # 源码标识符 -> 禁边规范 crate（Rust 下划线形式）；含 Cargo.toml package=
        # 重命名别名，命中别名时消息同时给出真实包名，避免只报别名掩盖真实越层。
        ident_to_canonical: dict[str, str] = {}
        for crate in forbidden:
            ident_to_canonical[crate] = crate
            for alias in _cargo_dep_source_idents(
                manifest, {crate.replace("_", "-")}
            ):
                ident_to_canonical.setdefault(alias, crate)
        for path in sorted(src_dir.rglob("*.rs")):
            if not path.is_file():
                continue
            masked = mask_rust_source(path.read_text(encoding="utf-8", errors="replace"))
            for lineno, raw_line in enumerate(masked.splitlines(), start=1):
                code = raw_line
                if not code.strip():
                    continue
                for ident in sorted(ident_to_canonical):
                    if re.search(rf"\b{re.escape(ident)}\b", code):
                        canonical = ident_to_canonical[ident]
                        label = ident if ident == canonical else f"{ident}（解析为 {canonical}）"
                        violations.append(
                            f"{path.relative_to(root)}:{lineno}: "
                            f"禁止的跨层源码引用 `{label}`（单向分层："
                            f"commerce→ledger、platform 不得直连 ledger、"
                            f"ledger 不得反向依赖）"
                        )
    return violations


def top_level_fn_span(text: str, name: str) -> str | None:
    """返回顶层 ``fn name``（含 async/pub）从签名到下一个顶层 fn 之前的文本切片。

    本文件顶层函数均在行首（闭包/impl 方法有缩进，不会被 ``^fn`` 命中），因此用
    下一个顶层 fn 做边界即可，避免对 JSON 字符串里的花括号做脆弱的括号配对。
    """
    match = re.search(
        rf"^(?:pub\s+)?(?:async\s+)?fn\s+{re.escape(name)}\b", text, re.MULTILINE
    )
    if match is None:
        return None
    next_fn = _TOP_FN_RE.search(text, match.end())
    end = next_fn.start() if next_fn else len(text)
    return text[match.start():end]


def _tokio_spawn_aliases(text: str) -> set[str]:
    """收集 ``use tokio::spawn;`` / ``use tokio::spawn as x;`` / 花括号导入的本地别名。"""
    aliases: set[str] = set()
    for match in _USE_SPAWN_SIMPLE_RE.finditer(text):
        aliases.add(match.group(1) or "spawn")
    for match in _USE_SPAWN_BRACE_RE.finditer(text):
        for part in match.group(1).split(","):
            part = part.strip()
            if part == "spawn":
                aliases.add("spawn")
            elif part.startswith("spawn "):
                renamed = re.match(r"spawn\s+as\s+([A-Za-z_][A-Za-z0-9_]*)", part)
                if renamed:
                    aliases.add(renamed.group(1))
    return aliases


def _tokio_spawn_call_count(text: str) -> int:
    """统计真实 ``tokio::spawn`` 调用点：全限定形式 + 导入别名后的裸调用。

    裸 ``spawn(`` 用 ``(?<!::)`` 排除 ``tokio::spawn(`` 子串重复计数；
    ``spawn_blocking(`` / ``spawn_sweep(`` 因词边界不会被误匹配。
    """
    count = len(_TOKIO_SPAWN_RE.findall(text))
    for alias in _tokio_spawn_aliases(text):
        count += len(re.findall(rf"(?<!::)\b{re.escape(alias)}\s*\(", text))
    return count


def scan_commerce_mount(root: pathlib.Path) -> list[str]:
    """校验 commerce_mount.rs 的 offload 与 worker 生命周期不变量。"""
    violations: list[str] = []
    mount = root / COMMERCE_MOUNT_REL
    if not mount.is_file():
        return [f"{COMMERCE_MOUNT_REL}: 缺少 commerce 组合根挂载文件"]

    # 先遮蔽注释/字符串/测试项，只对真实生产代码做调用形态计数与函数体切片。
    text = mask_rust_source(mount.read_text(encoding="utf-8", errors="replace"))

    blocking_calls = len(_SPAWN_BLOCKING_RE.findall(text))
    if blocking_calls:
        violations.append(
            f"{COMMERCE_MOUNT_REL}: commerce 域已原生 async，"
            f"不允许 spawn_blocking 阻塞桥（发现 {blocking_calls} 处）"
        )
    block_on_calls = len(_BLOCK_ON_RE.findall(text))
    if block_on_calls:
        violations.append(
            f"{COMMERCE_MOUNT_REL}: commerce 域已原生 async，"
            f"不允许 block_on 阻塞桥（发现 {block_on_calls} 处）"
        )

    if WORKER_FACTORY_SIGNATURE not in text:
        violations.append(
            f"{COMMERCE_MOUNT_REL}: 后台 worker 工厂必须返回 "
            f"`Vec<tokio::task::JoinHandle<()>>` 由 Stack 托管生命周期"
        )

    spawn_count = _tokio_spawn_call_count(text)
    if spawn_count != 1:
        violations.append(
            f"{COMMERCE_MOUNT_REL}: tokio::spawn 出现 {spawn_count} 处，"
            f"只允许 worker 工厂 1 处（禁止按请求 detached spawn）"
        )

    for fn_name in OFFLOAD_FNS:
        body = top_level_fn_span(text, fn_name)
        if body is None:
            violations.append(f"{COMMERCE_MOUNT_REL}: 缺少入口函数 `{fn_name}`")
        elif ".await" not in body:
            violations.append(
                f"{COMMERCE_MOUNT_REL}: `{fn_name}` 必须直接 await 原生 async "
                f"commerce 域调用（不得回退同步阻塞桥）"
            )

    return violations


def scan(root: pathlib.Path) -> list[str]:
    """汇总全部静态不变量，返回违规描述列表（空列表 = 干净）。"""
    return scan_source_edges(root) + scan_commerce_mount(root)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", default=str(ROOT), help="仓库根目录（自测注入）")
    args = parser.parse_args(argv)
    root = pathlib.Path(args.root).resolve()
    try:
        violations = scan(root)
    except Exception as exc:  # 守卫自身跑不起来：退出码 2，不静默吞掉
        print(f"wallet_layering_guard: 守卫执行异常: {exc}", file=sys.stderr)
        return 2
    if violations:
        for item in violations:
            print(f"违规: {item}", file=sys.stderr)
        print(f"wallet_layering_guard: 发现 {len(violations)} 条违规", file=sys.stderr)
        return 1
    print("wallet_layering_guard: 单向分层与 commerce 异步收敛不变量全部通过")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
