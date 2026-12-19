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
   的同步 rusqlite 段必须整段经 ``tokio::task::spawn_blocking`` 进阻塞池；
2. 后台 worker 固定数量、由 ``spawn_commerce_workers`` 返回
   ``Vec<JoinHandle<()>>`` 交给 Stack 托管生命周期，**不允许按请求
   ``tokio::spawn``  detached 任务**（文件内 ``tokio::spawn`` 只允许出现在 worker
   工厂一处）。

只做文本/结构扫描，不跑 cargo、不编译。退出码：0 干净 / 1 有违规 / 2 守卫自身异常。

用法：
    python3 scripts/wallet_layering_guard.py            # 扫本仓库
    python3 scripts/wallet_layering_guard.py --root DIR # 扫任意目录（注入自测）
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parents[1]

# 源码层禁边：key = 被扫描的生产源码目录（相对仓库根），value = 该目录生产源码里
# 禁止出现的 crate 引用片段。与 dep_graph_guard.FORBIDDEN_EDGES 的资金链路约束对齐。
# 注意：platform -> commerce 是 RFC 规划的**目标方向**（未来余额域经 commerce 编排），
# 当前尚未接线，故不在此禁止；这里只锁“跳过 commerce 直连 ledger”与反向依赖。
SOURCE_FORBIDDEN: dict[str, tuple[str, ...]] = {
    "crates/features/commerce/src": ("wxlike_platform",),
    "crates/platform/src": ("wxlike_ledger",),
    "crates/ledger/src": ("wxlike_commerce", "wxlike_platform"),
}

COMMERCE_MOUNT_REL = pathlib.Path("server/src/commerce_mount.rs")

# 四个 HTTP 入口 + 一个后台 sweep，共 5 处同步域调用必须 offload 到阻塞池。
OFFLOAD_HANDLERS: tuple[str, ...] = (
    "run_action",
    "callback_lookup",
    "provider_callback",
    "payment_webhook",
)
MIN_OFFLOAD_CALLS = 5  # 4 个 HTTP 入口 + run_sweep

# 后台 worker 工厂的稳定签名：返回句柄 Vec，生命周期由组合根/Stack 托管。
WORKER_FACTORY_SIGNATURE = (
    "pub fn spawn_commerce_workers(commerce: Arc<Commerce>) "
    "-> Vec<tokio::task::JoinHandle<()>>"
)

# 匹配真正的 Rust 路径/use 引用（词边界），避免误报注释里的架构讨论。
_CRATE_REF_RE = re.compile(r"\bwxlike_(?:platform|ledger|commerce)\b")
_SPAWN_BLOCKING_RE = re.compile(r"tokio::task::spawn_blocking\s*\(")
_TOKIO_SPAWN_RE = re.compile(r"\btokio::spawn\s*\(")
_TOP_FN_RE = re.compile(
    r"^(?:pub\s+)?(?:async\s+)?fn\s+([A-Za-z0-9_]+)\b", re.MULTILINE
)


def _strip_line_comment(line: str) -> str:
    """去掉行尾 ``//`` 注释（不处理字符串内的 ``//``；本守卫扫描的目录无此形状）。"""
    idx = line.find("//")
    return line[:idx] if idx >= 0 else line


def scan_source_edges(root: pathlib.Path) -> list[str]:
    """扫描三个资金层 crate 的源码引用方向，返回违规描述列表。"""
    violations: list[str] = []
    for rel_dir, forbidden in SOURCE_FORBIDDEN.items():
        src_dir = root / rel_dir
        if not src_dir.is_dir():
            # 自测夹具可能只建了部分目录；真实仓库三个目录都在。
            continue
        for path in sorted(src_dir.rglob("*.rs")):
            if not path.is_file():
                continue
            text = path.read_text(encoding="utf-8", errors="replace")
            for lineno, raw_line in enumerate(text.splitlines(), start=1):
                code = _strip_line_comment(raw_line)
                if not code.strip():
                    continue
                for crate in forbidden:
                    if re.search(rf"\b{re.escape(crate)}\b", code):
                        violations.append(
                            f"{path.relative_to(root)}:{lineno}: "
                            f"禁止的跨层源码引用 `{crate}`（单向分层："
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


def scan_commerce_mount(root: pathlib.Path) -> list[str]:
    """校验 commerce_mount.rs 的 offload 与 worker 生命周期不变量。"""
    violations: list[str] = []
    mount = root / COMMERCE_MOUNT_REL
    if not mount.is_file():
        return [f"{COMMERCE_MOUNT_REL}: 缺少 commerce 组合根挂载文件"]

    text = mount.read_text(encoding="utf-8", errors="replace")

    offload_calls = len(_SPAWN_BLOCKING_RE.findall(text))
    if offload_calls < MIN_OFFLOAD_CALLS:
        violations.append(
            f"{COMMERCE_MOUNT_REL}: 同步域调用 offload 不足："
            f"spawn_blocking 调用 {offload_calls} 处，至少 {MIN_OFFLOAD_CALLS} 处"
            f"（4 个 HTTP 入口 + 后台 sweep）"
        )

    if WORKER_FACTORY_SIGNATURE not in text:
        violations.append(
            f"{COMMERCE_MOUNT_REL}: 后台 worker 工厂必须返回 "
            f"`Vec<tokio::task::JoinHandle<()>>` 由 Stack 托管生命周期"
        )

    spawn_count = len(_TOKIO_SPAWN_RE.findall(text))
    if spawn_count != 1:
        violations.append(
            f"{COMMERCE_MOUNT_REL}: tokio::spawn 出现 {spawn_count} 处，"
            f"只允许 worker 工厂 1 处（禁止按请求 detached spawn）"
        )

    for handler in OFFLOAD_HANDLERS:
        body = top_level_fn_span(text, handler)
        if body is None:
            violations.append(f"{COMMERCE_MOUNT_REL}: 缺少入口函数 `{handler}`")
        elif "spawn_blocking" not in body:
            violations.append(
                f"{COMMERCE_MOUNT_REL}: `{handler}` 的同步域调用必须经 "
                f"spawn_blocking 进阻塞池（ADR-28）"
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
