#!/usr/bin/env python3
"""ADR-28 静态守卫：`async fn` 里不许持同步连接锁（issue #326，ADR-26 的前置）。

为什么要这条闸：`crates/platform/src/db.rs` 的 `Db` 是 `Arc<Mutex<Connection>>`，
rusqlite 是**同步**驱动。axum 的 handler 是 `async fn`，里面一句
`let mut c = self.db().lock();` + `c.transaction()` 就把整条 SQL 跑在 tokio worker
上——worker 被占住，同一 worker 上的别的任务只能排队。换 PostgreSQL / sqlx
**不会**自动治好它（池子同样会串行），所以 ADR-26 的顺序是"先解锁的用法、再换库"。

三条规则（都只看 `async fn` 的函数体；注释与字符串不参与判定）：

1. `direct-lock`（硬）：体内出现 `db().lock()`；或出现 `.lock()` 之后同一体内
   紧跟 `transaction()` → 违规。这就是卡上要求禁掉的那句。
2. `stale-waiver`（硬）：体内挂了 `TODO(ADR-28)` 却已经没有任何违规 → 违规。
   改造完要把标记删掉，免得"待办清单"越积越假。
3. `blocking-call`（只对本卡三条样板文件 `ENFORCED_FILES` 生效）：`async fn`
   在 await 上下文里直接调用"已知会同步上锁的函数"（先从函数体扫出种子，再沿
   `self.x()` / `p.x()` 调用关系做传递闭包），而没有包进
   `offload(..)` / `offload_api(..)` / `blocking(..)` / `spawn_blocking(..)` → 违规。
   `friends.rs:408` 那种"handler 调同步方法"的形状就是靠这条兜住的。

豁免：命中 1/3 的函数体里必须有 `TODO(ADR-28)`（本卡只改三条样板热点，其余同类
点位留显式待办，不许静默跳过）。

用法：
    python scripts/adr28_async_db_guard.py             # 扫本仓库，干净则 0
    python scripts/adr28_async_db_guard.py --root DIR  # 扫任意目录（注入自测用）
退出码：0 干净 / 1 有违规 / 2 守卫自己跑不起来。
"""

from __future__ import annotations

import argparse
import pathlib
import re
import sys

# 生产代码目录；`tests/` 与 `#[cfg(test)]` 之后的模块不参与判定（测试跑单线程
# 运行时，形状与线上不同，且它们不是 await 上下文里的 handler）。
SCAN_ROOTS = (
    "crates/platform/src",
    "crates/message/src",
    "crates/net/src",
    "crates/core/src",
    "crates/features",
    "crates/admin/src",
    "crates/rtc/src",
    "crates/sqlstore/src",
    "crates/video/src",
    "crates/ledger/src",
    # #682 PR2.2：favorites 已并入 crates/features/content/src/favorites/，
    # 而 crates/features 已在上方 SCAN_ROOTS 递归覆盖，无需单独登记。
    "server/src",
    # #639：桌面 Tauri 壳与 features/media 不再用 skip 名单悄悄跳过，按守卫语义
    # （async 上下文持同步连接锁 / 裸阻塞调用）统一扫描；台账同步改 covered。
    "ui/src-tauri/src",
    "ui/desktop-core/src",
)
# 仅 CLI/MCP/客户端运行时/FFI 绑定/移动端壳/构建产物仍显式跳过；ui/src-tauri 与
# crates/features/media 已纳入 SCAN_ROOTS（#639），按 async 上下文持锁/裸阻塞语义扫描，
# 不得再用 skip 名单静默跳过；豁免须在 guard-scope-ledger.json 登记且与事实一致。
SKIP_DIR_PARTS = ("/cmd/", "/mcp/", "/client", "/ffi/", "/apps/", "/target/")
# 本卡三条样板热点（消息写 / 关系写 / 群管理写）：规则 3 在这些文件里整文件强制。
#
# handler 路径与 domain 路径**成对列出**：P3-11 把 `impl Platform` 搬进
# `domain/<feature>.rs` 之后，阻塞调用是跟着方法走的，不是跟着 handler 走的。
# 只留 handler 路径等于把闸门的下半截悄悄撤掉——`mention_all` 的
# `TODO(ADR-28)` 就是这样变成"挂着的待办"的。
ENFORCED_FILES = (
    # #684 3B-2f：关系域 HTTP 编排迁入 server relations_mount（friends/groups/
    # groups_admin/relations），ADR-28 强制名单随路由一并迁移。
    "server/src/relations_mount/http/friends.rs",
    "server/src/relations_mount/http/groups.rs",
    "server/src/relations_mount/http/groups_admin.rs",
    "crates/platform/src/inbox.rs",
    "crates/platform/src/account.rs",
    "crates/platform/src/call.rs",
    "crates/platform/src/communities.rs",
    "server/src/relations_mount/http/relations.rs",
    "crates/platform/src/report.rs",
    "crates/platform/src/wallet.rs",
    "crates/platform/src/stickers.rs",
    "crates/platform/src/sessions.rs",
    "crates/platform/src/live.rs",
    "crates/platform/src/users.rs",
    "crates/platform/src/notification.rs",
    "crates/platform/src/read.rs",
    "crates/platform/src/reconcile.rs",
    "crates/platform/src/perms.rs",
    "crates/platform/src/trust.rs",
    "crates/platform/src/secret.rs",
    "crates/platform/src/video_feed.rs",
    "crates/platform/src/video_refs.rs",
    "crates/platform/src/media.rs",
    "crates/platform/src/articles.rs",
    "crates/platform/src/content_index.rs",
    "crates/platform/src/favorites.rs",
    "crates/platform/src/identity_admin.rs",
    "crates/platform/src/moments.rs",
    "crates/platform/src/notes.rs",
    "crates/platform/src/status.rs",
    "crates/platform/src/auth.rs",
    "crates/platform/src/risk_mw.rs",
    "crates/platform/src/audit_mw.rs",
    # 关系域 domain 薄入口随迁为 relations_mount/domain/<name>/mod.rs（实现见 core.rs）。
    "server/src/relations_mount/domain/friends/mod.rs",
    "server/src/relations_mount/domain/groups/mod.rs",
    "server/src/relations_mount/domain/groups_admin/mod.rs",
    "crates/platform/src/domain/live.rs",
)
# adminx（第四轮审计 N1）：整 crate 强制。它的 async handler 经
# write_caller→record_denial→audit.append→store.lock() 间接持锁，只加
# SCAN_ROOTS 不加种子与强制名单等于没加——所以三处一起扩。
ENFORCED_ROOTS = (
    "crates/admin/src",
    # #683 R2 返工：发布域必须是原生 async 仓储（共享 PgPool）；PB 禁止回退
    # 同步连接锁/block_on 形态，整 crate 纳入规则 3 强制扫描。
    "crates/features/publishing/src",
)
# 规则 3 点名的样板函数：`communities.rs` 不是本卡独占文件，整文件强制会把 20 个
# 无关读接口一起卷进来，所以只把"消息写"这两条样板钉住——样板不许退化。
# 这两条样板**刻意不是 `async fn`**（见 domain/communities.rs 的 ADR-28 样板注释），
# 规则 3 只看 async fn，所以它们不再命中——钉在这里是为了让"样板不许退化"这条
# 有据可查，而不是靠 review 记着。
ENFORCED_FNS = {
    "crates/platform/src/communities.rs": {"send_channel_message", "send_thread_reply"},
    "crates/platform/src/domain/communities.rs": {"send_channel_message", "send_thread_reply"},
    "crates/platform/src/domain/account.rs": {
        "take_export_download",
        "run_account_jobs",
        "run_export_job",
        "run_delete_job",
        "mark_job_failed",
    },
    "crates/platform/src/lib.rs": {"audit_self"},
}
WAIVER = "TODO(ADR-28)"
# 规则 3 的**类型级**豁免：这些 impl 块里的同步方法锁的是内存态（测试替身的
# 调用记录/故障注入），不是 SQLite 连接——ADR-28 管的是"async 里持同步**连接**锁"。
# 豁免按 (文件, impl 的类型名) 精确登记，不许按方法名泛免（`record` 这种通用名
# 一旦泛免，真查库的同名方法就漏网了）。块里出现连接锁形状（db().lock() /
# .lock()+transaction）时豁免自动失效。改造完删登记，陈旧登记由
# scripts/guard_scope_guard.py 判红。
NON_DB_IMPL_TYPES = {
    ("crates/admin/src/identity/model.rs", "FixturePort"),
    # Confirmer 只锁进程内令牌池（HashMap），不持 SQLite 连接。
    ("crates/admin/src/identity/model.rs", "Confirmer"),
    # 通话房间注册表是纯进程内 HashMap；通话状态不落库。
    ("crates/platform/src/domain/call.rs", "CallRegistry"),
    # M-07：隐私作业的测试替身只锁作业台账（HashMap）与故障注入开关，
    # 没有 SQLite 连接；生产装配只用 `HttpPrivacyPort`。
    ("crates/admin/src/privacy_port.rs", "FixturePrivacyPort"),
}
# 这些 `Platform` 方法锁的是进程内纯 CPU 状态（审核管线/风险窗口），不是
# SQLite 连接。它们仍会被 `moderate` 这类同步方法调用；若把它们当种子，
# `sync_db_names` 的传递闭包会把整条审核链误判成“同步查库”。只按精确
# (文件, 方法) 登记，且方法体一旦出现 `db().lock()` 就自动失效。
# 方法名必须全局唯一：`sync_db_names` 的种子集合是方法名集合，
# `moderation_pipeline` 不与 admin 的查库 `moderation` 同名。
IN_MEMORY_LOCK_METHODS = {
    ("crates/platform/src/lib.rs", "moderation_pipeline"),
    # `Platform::media_store` 锁的是 `self.media` 这个进程内 Arc 槽位，
    # 不是 SQLite 连接；它返回对象仓句柄，真正的 IO 在 `.put(..).await`。
    ("crates/platform/src/domain/media.rs", "media_store"),
}
IMPL_TYPE = re.compile(r"\bimpl\s+(?:[A-Za-z0-9_:]+\s+for\s+)?([A-Za-z0-9_]+)")

ASYNC_FN = re.compile(r"\basync\s+fn\s+([A-Za-z0-9_]+)")
# async 块（含 tokio::spawn(async move { ... }) 与裸 async { ... }）；
# 不匹配 `async fn`（其后跟 fn 而非 {）。
ASYNC_BLOCK = re.compile(r"\basync\s+(?:move\s+)?\{")
SYNC_FN = re.compile(r"\bfn\s+([A-Za-z0-9_]+)\s*[(<]")
DB_LOCK = re.compile(r"\bdb\s*\(\s*\)\s*\.\s*lock\s*\(\s*\)")
# #656：连接池获取同样是在 async 上下文里拿同步连接句柄（account/articles 等
# 同步 domain 方法大量使用，但只在 async fn 体内命中才判违规）。
DB_ACQUIRE = re.compile(r"\bdb\s*\(\s*\)\s*\.\s*acquire\s*\(\s*\)")
ANY_LOCK = re.compile(r"\.\s*lock\s*\(\s*\)")
TRANSACTION = re.compile(r"\.\s*transaction\s*\(\s*\)|\.\s*unchecked_transaction\s*\(\s*\)")
# #656：同步事务包装与阻塞执行器。`with_tx` 是 core/message 的同步连接事务助手；
# `block_on` 在 async fn 内会直接占住 tokio worker（嵌套 runtime 亦会 panic/死锁）。
WITH_TX = re.compile(r"\bwith_tx\s*\(")
# 安全的一次性事务链：`self.db().with_tx(|c| ...)?;`。`Db::with_tx` 在内部
# `s.lock()` 并在闭包返回时释放守卫（见 crates/platform/src/db.rs 的 with_tx），
# 闭包是同步 FnOnce（不能含 .await），锁不跨 await，故 async fn 里允许。
# 只有“持有连接变量再 with_tx”（`conn.with_tx(..)` / `c.with_tx(..)`）或裸
# `with_tx(..)` 才是会把同步连接守卫带进 async 上下文的漏检形状。
SAFE_DB_WITH_TX = re.compile(
    r"(?:\bdb\s*\(\s*\)|\bdb)\s*\.\s*with_tx\s*\("
)
# 原生 async 存储端口（sqlstore::Connection / MediaDb）的事务是 owned 句柄 +
# async 闭包：`conn.with_tx(|tx| async move { ... }).await` 不持有同步守卫，
# 与旧的同步 `HasTx::with_tx(FnOnce(&Transaction))` 形状有本质区别。
SAFE_ASYNC_WITH_TX = re.compile(
    r"\.\s*with_tx\s*\(\s*(?:move\s+)?\|[^|]*\|\s*async\b"
)
BLOCK_ON = re.compile(r"\bblock_on\s*\(")
# 搬进阻塞池的调用：这些括号里的同步代码不算违规。`offload_api` 是
# `offload` 的 ApiError 版本（qr_login / 群管理读在用），同为阻塞池入口。
OFFLOAD_CALL = re.compile(r"\b(?:offload|offload_api|spawn_blocking|blocking)\s*\(")


def _is_char_literal_at(text: str, i: int) -> bool:
    """``'`` 处是否为 Rust 字符字面量（``'a'`` / ``'{'`` / ``'\\n'`` / ``'\\u{..}'``）。

    否则视为生命周期（``'a`` / ``'static``）——生命周期的引号后紧跟标识符且没有
    闭合引号，绝不能被当成字符串起点吞掉后续代码。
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

    前缀必须是独立 token（前一字符不是标识符字符），避免把 ``bar"x"`` 误判成 raw。
    非 raw 的 C 字符串 ``c"..."`` 不在此识别（``c`` 后不是 ``r``），回落到普通字符串状态。
    """
    n = len(text)
    j = i
    if text[j] in "bc" and j + 1 < n and text[j + 1] == "r":
        # br#"..."#（字节原始串）与 cr#"..."#（C 原始串）都是两字符前缀。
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


def _mask(text: str, *, blank_comments: bool, blank_literals: bool) -> str:
    """Rust 词法掩码：把注释与字符串/字符字面量按开关换成空格，长度与下标完全保持。

    词法状态机始终正确识别注释与字面量边界（即使某类不擦除），避免注释里的引号
    被当成字符串、或字符串里的 ``//`` 被当成注释。换行一律保留以维持行号。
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
                state = "line"
                i += 2
                continue
            if ch == "/" and i + 1 < n and text[i + 1] == "*":
                state = "block"
                block_depth = 1
                i += 2
                continue
            pref = _raw_string_prefix(text, i)
            if pref is not None:
                state = "raw"
                raw_hashes = pref[1]
                i = pref[0] + 1  # 跳过开引号，进入内容
                continue
            if ch == '"':
                state = "str"
                i += 1
                continue
            if ch == "'" and _is_char_literal_at(text, i):
                state = "char"
                i += 1
                continue
            i += 1
            continue
        if state == "line":
            if ch == "\n":
                state = "code"
            elif blank_comments:
                out[i] = " "
            i += 1
            continue
        if state == "block":
            # Rust 块注释允许嵌套：/* a /* b */ c */ 要数到 0 才结束。
            if ch == "/" and i + 1 < n and text[i + 1] == "*":
                block_depth += 1
                if blank_comments:
                    out[i] = out[i + 1] = " "
                i += 2
                continue
            if ch == "*" and i + 1 < n and text[i + 1] == "/":
                block_depth -= 1
                if blank_comments:
                    out[i] = out[i + 1] = " "
                i += 2
                if block_depth == 0:
                    state = "code"
                continue
            if blank_comments and ch != "\n":
                out[i] = " "
            i += 1
            continue
        if state == "str":
            if ch == "\\":
                if blank_literals and ch != "\n":
                    out[i] = " "
                if i + 1 < n:
                    if blank_literals and text[i + 1] != "\n":
                        out[i + 1] = " "
                    i += 2
                else:
                    i += 1
                continue
            if ch == '"':
                if blank_literals:
                    out[i] = " "
                state = "code"
                i += 1
                continue
            if blank_literals and ch != "\n":
                out[i] = " "
            i += 1
            continue
        if state == "raw":
            # 闭合定界符：" 后紧跟与开引号相同数量的 #。raw 字符串无转义。
            if ch == '"' and text[i + 1:i + 1 + raw_hashes] == "#" * raw_hashes:
                if blank_literals:
                    for k in range(i, i + 1 + raw_hashes):
                        if text[k] != "\n":
                            out[k] = " "
                state = "code"
                i += 1 + raw_hashes
                continue
            if blank_literals and ch != "\n":
                out[i] = " "
            i += 1
            continue
        # state == "char"
        if ch == "\\":
            if blank_literals and ch != "\n":
                out[i] = " "
            if i + 1 < n:
                if blank_literals and text[i + 1] != "\n":
                    out[i + 1] = " "
                i += 2
            else:
                i += 1
            continue
        if ch == "'":
            if blank_literals:
                out[i] = " "
            state = "code"
            i += 1
            continue
        if blank_literals and ch != "\n":
            out[i] = " "
        i += 1
    return "".join(out)


def mask(text: str) -> str:
    """注释与字符串/字符字面量换成空格，长度与下标完全保持——规则只看代码形状。"""
    return _mask(text, blank_comments=True, blank_literals=True)


def mask_literals(text: str) -> str:
    """只把字符串/字符字面量换成空格，**保留注释原文**。

    用于豁免判定：``TODO(ADR-28)`` 只有出现在真实注释里才算豁免；字符串字面量里的
    同一文本不得豁免整函数。
    """
    return _mask(text, blank_comments=False, blank_literals=True)


TEST_CFG_ATTR = re.compile(r"#\[\s*cfg\s*\(\s*test\s*\)\s*\]")
# use/const/static/type 以深度 0 的 `;` 结束（可能含 `{...}` 初始化块，靠括号深度跳过）；
# 其余 item 以首个深度 0 的 `{` 函数体/结构体体结束。
_STMT_KINDS = {"use", "const", "static", "type"}
_ITEM_KIND = re.compile(
    r"\b(mod|fn|struct|enum|trait|impl|union|use|const|static|type|macro_rules!)\b"
)


def _skip_ws_and_attrs(text: str, i: int) -> int:
    """跳过空白与紧随其后的其它属性块（如 `#[allow(...)]`），返回 item 起点。"""
    n = len(text)
    while i < n:
        while i < n and text[i] in " \t\r\n":
            i += 1
        if text.startswith("#[", i):
            depth = 0
            j = i
            while j < n:
                if text[j] == "[":
                    depth += 1
                elif text[j] == "]":
                    depth -= 1
                    if depth == 0:
                        j += 1
                        break
                j += 1
            i = j
            continue
        break
    return i


def _item_end(text: str, start: int) -> int:
    """返回 `#[cfg(test)]` 修饰 item 的结束下标（不含）；无法判定时返回 start。"""
    n = len(text)
    head = text[start:start + 240]
    km = _ITEM_KIND.search(head)
    kind = km.group(1) if km else ""
    stack: list[str] = []
    i = start
    while i < n:
        ch = text[i]
        # block 类 item（mod/fn/impl/struct/...）：首个深度 0 的 `{` 即函数体/
        # 结构体体起点，直接按括号平衡返回。必须在通用压栈分支之前判断，否则
        # `{` 被压栈后 `not stack` 恒假，会一路吞到文件尾。
        if ch == "{" and not stack and kind not in _STMT_KINDS:
            return balanced_end(text, i)
        if ch in "([{":
            stack.append(ch)
        elif ch in ")]}":
            if stack:
                stack.pop()
        elif ch == ";" and not stack:
            return i + 1
        i += 1
    return n


def drop_test_modules(text: str) -> str:
    """先词法掩码注释/字符串，再精确剥离每个 `#[cfg(test)]` 修饰的 item。

    旧实现用 `text.find("#[cfg(test)]")` 命中第一个子串就把文件剩余部分整体换空：
    注释/字符串里出现该文本会误截断，且真实测试模块之后的生产代码也被一起抹掉。
    现在：掩码后逐属性定位，只把该属性修饰的单个 item（`mod tests {..}`、
    `#[cfg(test)] fn/impl/struct/...` 及其前置属性块）换成空格，保留换行以维持
    行号映射，其它生产代码原样保留。
    """
    masked = mask(text)
    out = list(masked)
    covered: list[tuple[int, int]] = []
    for match in TEST_CFG_ATTR.finditer(masked):
        start = match.start()
        if any(cs <= start < ce for cs, ce in covered):
            continue  # 外层测试 item 已整体剥离，嵌套属性不再重复处理
        item_start = _skip_ws_and_attrs(masked, match.end())
        end = _item_end(masked, item_start)
        if end <= start:
            continue
        covered.append((start, end))
        for k in range(start, end):
            if out[k] != "\n":
                out[k] = " "
    return "".join(out)


def balanced_end(text: str, open_index: int) -> int:
    closer = {"{": "}", "(": ")"}[text[open_index]]
    depth = 0
    for index in range(open_index, len(text)):
        if text[index] == text[open_index]:
            depth += 1
        elif text[index] == closer:
            depth -= 1
            if depth == 0:
                return index + 1
    return len(text)


def iter_fns(code: str, pattern: re.Pattern):
    """产出 (函数名, 行号, 签名下标, 体内下标区间)；下标对齐原文，注释也能一起看。"""
    for match in pattern.finditer(code):
        # SYNC_FN 那一路要跳过 `async fn`（含 `async  fn` 多空格/换行）；
        # ASYNC_FN 匹配本身从 `async` 开始，其前缀不会以 `async <空白>` 结尾。
        if match.group(0).startswith("fn") and re.search(
            r"\basync\s+$", code[max(0, match.start() - 64):match.start()]
        ):
            continue
        brace = code.find("{", match.end())
        if brace < 0:
            continue
        yield match.group(1), code[: match.start()].count("\n") + 1, match.start(), (brace, balanced_end(code, brace))


def remove_offloaded(code: str, start: int, end: int) -> str:
    body = code[start:end]
    while True:
        match = OFFLOAD_CALL.search(body)
        if not match:
            return body
        open_index = body.index("(", match.start())
        stop = balanced_end(body, open_index)
        head = match.start()
        while body[:head].rstrip().endswith("."):
            head = len(body[:head].rstrip()) - 1
        body = body[:head] + " " * (stop - head)


def _unsafe_with_tx(body: str) -> bool:
    """存在不在安全 `db().with_tx(` 链上的 `with_tx(` 调用（持有连接/裸调用）。"""
    safe_spans = [m.span() for m in SAFE_DB_WITH_TX.finditer(body)]
    safe_spans.extend(m.span() for m in SAFE_ASYNC_WITH_TX.finditer(body))
    for match in WITH_TX.finditer(body):
        if not any(lo <= match.start() < hi for lo, hi in safe_spans):
            return True
    return False


def direct_lock_violation(body: str, *, skip_primitives: bool = False) -> str:
    # 登记过的“内存锁替身”impl（non_db_impl）只豁免 acquire/with_tx/block_on 这类
    # 通用同步原语（替身操作的是内存 HashMap/锁，不持 SQLite 连接）；连接锁硬形状
    # （db().lock()、.lock()+transaction）一律不豁免——替身哪天接了真库，豁免自动失效
    # （见 non_db_impl_spans 的登记约束与 scan() 里的事后补判）。
    if DB_LOCK.search(body):
        return "体内出现 db().lock()"
    # 新 async 端口：`db().acquire()` 只做 Arc 克隆，返回 owned、Clone、Send+Sync 的
    # StorageConnection 句柄，不取同步锁、不持守卫，跨 .await 安全，故不再判违规。
    lock = ANY_LOCK.search(body)
    if lock and TRANSACTION.search(body[lock.end():]):
        return ".lock() 之后紧跟 transaction()"
    if not skip_primitives:
        if _unsafe_with_tx(body):
            return "体内出现持有连接的同步事务 with_tx(...)"
        if BLOCK_ON.search(body):
            return "async 上下文里调用 block_on(...) 阻塞 worker"
    return ""


def production_files(root: pathlib.Path):
    for rel in SCAN_ROOTS:
        base = root / rel
        if not base.is_dir():
            continue
        for path in sorted(base.rglob("*.rs")):
            posix = path.as_posix()
            if "/tests/" in posix or any(part in posix for part in SKIP_DIR_PARTS):
                continue
            yield path


def code_of(path: pathlib.Path) -> str:
    # 整文件即测试模块（`#![cfg(test)]`，例如由 `#[cfg(test)] mod tests;`
    # 引入的独立文件）按测试代码处理：不参与生产代码的 async/阻塞扫描。
    text = read(path)
    if re.search(r"(?m)^\s*#!\[cfg\(test\)\]", mask(text)):
        return ""
    # drop_test_modules 内部先做词法掩码，再精确剥离 #[cfg(test)] item。
    return drop_test_modules(text)


def read(path: pathlib.Path) -> str:
    return path.read_text(encoding="utf-8")


# 规则 3 的句柄接收者根：async 上下文里被调用的“同步查库/持锁对象”通常是
# Platform 自身（self/this）或显式命名的 DB/连接/仓储句柄。纯 Python 词法无法做
# 类型推断，这里用**有限的、按仓库真实调用形态登记的根名**做第一道精度过滤，
# 第二道防线是与 sync_db_names（持锁同步方法名集合）求交。
# #656：旧白名单只有 self/this/platform/state/p，漏掉 conn/repo/db 等非白名单
# 句柄变量；泄漏检测阶段补齐无歧义的同步 DB 句柄根。
# 刻意**不**纳入 pool/port/store/svc/jobs/ops/client 等根：真实仓库里它们分别是
# sqlx 异步池（pool.acquire().await）、trait 端口（MediaStore/Port，多为 async 或
# 测试 mock）、局部集合（ops: Vec），同名方法（acquire/get/calls/len）会与种子集
# 碰撞产生误报。宁可少覆盖，也不让守卫在真实仓库假红（#657 反 Goodhart）。
HANDLE_ROOTS = frozenset({
    # 原白名单（保持基线行为）
    "self", "this", "platform", "state", "p",
    # #656 补齐：明确的同步 DB / 连接 / 仓储 / 事务守卫变量名
    "db", "conn", "connection", "repo", "tx", "guard",
})
# 种子闭包（sync_db_names）阶段只用窄根：种子是“持锁的 self 方法”，闭包沿
# self/this/platform/state/p 的调用关系传递；放宽到 store/svc/port 等会让泛名
# （post/calls/len/acquire）经闭包膨胀进种子集，反而制造误报。泄漏检测阶段
# （async 体）才用更宽的 HANDLE_ROOTS 覆盖 handler 里的非白名单句柄变量。
SEED_HANDLE_ROOTS = frozenset({"self", "this", "platform", "state", "p"})
# 标准库/常见容器方法名不是“同步查库方法”，不得作为种子闭包的传播边；
# 否则 `Confirmer::prepare` 经 std `len`/`clone` 之类会把同名 async 端口方法
# （如 `Connection::prepare`、`Vec::is_empty`）拖进同步名单造成误报。
STD_PROPAGATION_NAMES = frozenset({
    "len", "is_empty", "clone", "iter", "get", "to_string", "contains", "clear",
})
# 捕获 `root.method(`（root 可为 `a::b` 路径）；方法名在 group(2)。
HANDLE_CALL = re.compile(
    r"(?<![A-Za-z0-9_])([A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)*)"
    r"\s*\.\s*([A-Za-z0-9_]+)\s*\("
)


def handle_calls(
    body: str, roots: frozenset = HANDLE_ROOTS, *, skip_awaited: bool = False
) -> set:
    """体内所有 `句柄根 . 方法(` 的方法名——一次扫描，之后只做集合运算。

    只保留根接收者属于 ``roots`` 的调用，避免 headers.get(..)、
    Vec::is_empty(..)、future.await.map_err(..) 这类同名通用方法混入集合。
    ``skip_awaited``：规则 3 的 await 泄漏检测里，调用后紧跟 `.await` 的
    同名方法已经是异步端口调用（平台 async 化后 admin 与 platform 可能有
    同名同步/异步方法），不能再按同步查库函数误报。
    """
    calls = set()
    for match in HANDLE_CALL.finditer(body):
        root = match.group(1).split("::")[0]
        if root not in roots:
            continue
        if skip_awaited:
            open_index = body.find("(", match.start())
            if open_index >= 0:
                end = balanced_end(body, open_index)
                tail = body[end:].lstrip()
                if tail.startswith(".await"):
                    continue
        calls.add(match.group(2))
    return calls


def sync_db_names(files) -> set:
    """同步上锁的 `Platform` 方法名（种子 + 沿句柄调用的传递闭包），供规则 3 使用。

    种子只取 `crates/platform/src` 里带 `self` 接收者的方法——不然 `get` /
    `is_empty` 这类同名标准库方法会被当成"查库函数"。handler 调同步方法走的
    正是句柄这条路（`friends.rs:408` 就是 `platform.send_friend_request(..)`）。
    """
    bodies, seeds = {}, set()
    for path in files:
        code = code_of(path)
        posix = path.as_posix()
        rel = posix
        for marker in ("/crates/", "/server/", "/ui/"):
            at = posix.find(marker)
            if at >= 0:
                rel = posix[at + 1:]
                break
        skip_spans = non_db_impl_spans(code, rel)
        # 种子来源：platform 与 adminx 的服务方法（带 self 接收者且体内持锁）。
        seed_root = "/platform/src/" in posix or "/admin/src/" in posix
        for name, _, sig, (start, end) in iter_fns(code, SYNC_FN):
            if any(s <= sig < e for s, e in skip_spans):
                continue
            body = code[start:end]
            # 种子闭包用窄根，保持种子集精确（见 SEED_HANDLE_ROOTS 注释）。
            calls = handle_calls(body, SEED_HANDLE_ROOTS) - STD_PROPAGATION_NAMES
            bodies.setdefault(name, []).append(calls)
            # 种子：platform/admin 中带 self 接收者且体内真实持同步锁的方法；
            # 纯内存替身 impl 已在上面按 skip_spans 跳过，不会成为种子。
            locks = ANY_LOCK.search(body) or DB_LOCK.search(body)
            if (
                locks
                and seed_root
                and "self" in code[sig:start]
                and not any(
                    posix.endswith(file) and name == method
                    for file, method in IN_MEMORY_LOCK_METHODS
                )
            ):
                seeds.add(name)
    for _ in range(12):
        grown = {n for n, calls in bodies.items() if any(c & seeds for c in calls)} - seeds
        if not grown:
            break
        seeds |= grown
    return seeds


def is_enforced(rel: str, name: str) -> bool:
    return (
        rel in ENFORCED_FILES
        or name in ENFORCED_FNS.get(rel, ())
        or any(rel.startswith(root + "/") for root in ENFORCED_ROOTS)
    )


def non_db_impl_spans(code: str, rel: str) -> list:
    """登记过的"内存锁替身" impl 块的区间（掩码后代码，下标与原文对齐）。

    块里出现连接锁形状（db().lock() / .lock()+transaction）时**不给豁免**：
    替身哪天真的接了库，豁免自动失效，而不是靠人记得删登记。
    """
    spans = []
    for match in IMPL_TYPE.finditer(code):
        if (rel, match.group(1)) not in NON_DB_IMPL_TYPES:
            continue
        brace = code.find("{", match.end())
        if brace < 0:
            continue
        end = balanced_end(code, brace)
        block = code[brace:end]
        if DB_LOCK.search(block):
            continue
        lock = ANY_LOCK.search(block)
        if lock and TRANSACTION.search(block[lock.end():]):
            continue
        spans.append((brace, end))
    return spans


def check_async_fn(
    rel: str,
    name: str,
    line: int,
    raw_body: str,
    code_body: str,
    sync_names: set,
    in_non_db_impl: bool = False,
):
    """返回违规描述，或 None。"""
    # 豁免只认真实注释里的标记；字符串字面量中的 TODO(ADR-28) 不得豁免整函数。
    has_waiver = WAIVER in mask_literals(raw_body)
    problem = direct_lock_violation(code_body, skip_primitives=in_non_db_impl)
    leaked = ""
    if is_enforced(rel, name) and not problem and not in_non_db_impl:
        leaked = leaked_call(code_body, sync_names)
    if has_waiver:
        if problem or leaked:
            return None
        return f"{rel}:{line}: `{name}` 挂着 {WAIVER} 但体内已无违规——改造完请把标记删掉"
    if problem:
        return f"{rel}:{line}: async fn `{name}`：{problem}（await 上下文里持同步连接锁）"
    if leaked:
        return (f"{rel}:{line}: async fn `{name}`：await 上下文里直接调同步查库函数 "
                f"`{leaked}`，要包进 offload/blocking")
    return None


def leaked_call(body: str, sync_names: set) -> str:
    """挖掉 `offload(..)` / `blocking(..)` 之后，还剩哪些同步查库调用裸在 await 里。"""
    stripped = remove_offloaded(body, 0, len(body))
    # 闭包参数（如 `.filter(|p| !p.is_empty())`）遮蔽同名句柄根时不能当查库调用。
    shadowed = set()
    for m in re.finditer(r"\|([^|]{1,120})\|", stripped):
        for ident in re.findall(r"[A-Za-z_][A-Za-z0-9_]*", m.group(1)):
            shadowed.add(ident)
    hits = set()
    for match in HANDLE_CALL.finditer(stripped):
        root = match.group(1).split("::")[0]
        if root not in HANDLE_ROOTS or root in shadowed:
            continue
        open_index = stripped.find("(", match.start())
        if open_index >= 0:
            tail = stripped[balanced_end(stripped, open_index):].lstrip()
            if tail.startswith(".await"):
                continue
        hits.add(match.group(2))
    hits &= sync_names
    return sorted(hits)[0] if hits else ""


def check_async_block(
    rel: str,
    line: int,
    block_start: int,
    body: str,
    raw_block: str,
    sync_names: set,
    in_non_db_impl: bool,
    code: str,
) -> str | None:
    """检查 `async { .. }` / `async move { .. }` 块（含 tokio::spawn 内）。"""
    # 同 async fn：字符串里的标记不算豁免，只认真实注释。
    has_waiver = WAIVER in mask_literals(raw_block)
    problem = direct_lock_violation(body, skip_primitives=in_non_db_impl)
    leaked = ""
    if is_enforced(rel, "") and not problem and not in_non_db_impl:
        leaked = leaked_call(body, sync_names)
    prefix = code[max(0, block_start - 48):block_start]
    spawned = bool(re.search(r"\bspawn\s*\(\s*$", prefix))
    kind = "tokio::spawn(async block)" if spawned else "async block"
    if has_waiver:
        if problem or leaked:
            return None
        return f"{rel}:{line}: `{kind}` 挂着 {WAIVER} 但体内已无违规——改造完请把标记删掉"
    if problem:
        return f"{rel}:{line}: {kind}：{problem}（async 块里持同步连接锁）"
    if leaked:
        return (f"{rel}:{line}: {kind}：await 上下文里直接调同步查库函数 "
                f"`{leaked}`，要包进 offload/blocking")
    return None


def scan(root: pathlib.Path):
    files = list(production_files(root))
    sync_names = sync_db_names(files)
    findings = []
    for path in files:
        raw = read(path)
        code = code_of(path)
        rel = path.relative_to(root).as_posix()
        non_db_spans = non_db_impl_spans(code, rel)
        async_fn_spans: list[tuple[int, int]] = []
        for name, line, sig, (start, end) in iter_fns(code, ASYNC_FN):
            # drop_test_modules/mask 都不改长度，所以 raw 与 code 下标一一对应：
            # 违规看掩码后的 code，waiver 看保留注释、抹掉字符串的 mask_literals。
            async_fn_spans.append((start, end))
            in_non_db = any(s <= sig < e for s, e in non_db_spans)
            body = code[start:end]
            hit = check_async_fn(
                rel, name, line, raw[sig:end], body, sync_names, in_non_db
            )
            # 替身块里的 async 方法：规则 3 的"调内存锁方法"豁免，但连接锁
            # 形状不豁免——替身哪天在 async 体里直接 db().lock()，照样判红。
            if not hit and in_non_db and WAIVER not in mask_literals(raw[sig:end]):
                if DB_LOCK.search(body):
                    hit = (f"{rel}:{line}: async fn `{name}`：体内出现 db().lock()"
                           "（替身豁免不覆盖连接锁）")
                else:
                    lock = ANY_LOCK.search(body)
                    if lock and TRANSACTION.search(body[lock.end():]):
                        hit = (f"{rel}:{line}: async fn `{name}`：.lock() 之后紧跟 "
                               "transaction()（替身豁免不覆盖连接锁）")
            if hit:
                findings.append(hit)
        # async 块（async move {..} / tokio::spawn(async {..})）：async fn 体内的块
        # 已被函数级扫描覆盖，这里只补 sync fn / 顶层闭包里的漏网形状，避免重复。
        block_spans: list[tuple[int, int]] = []
        for match in ASYNC_BLOCK.finditer(code):
            brace = match.end() - 1
            if any(s <= brace < e for s, e in async_fn_spans):
                continue
            if any(s <= brace < e for s, e in block_spans):
                continue
            end = balanced_end(code, brace)
            block_spans.append((brace, end))
            body = code[brace:end]
            line = code[:match.start()].count("\n") + 1
            in_non_db = any(s <= match.start() < e for s, e in non_db_spans)
            hit = check_async_block(
                rel, line, match.start(), body, raw[match.start():end],
                sync_names, in_non_db, code,
            )
            if hit:
                findings.append(hit)
    return findings


def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description="ADR-28：async 上下文禁持同步连接锁")
    parser.add_argument("--root", default=None, help="扫描根目录（默认仓库根）")
    args = parser.parse_args(argv)
    root = pathlib.Path(args.root).resolve() if args.root else pathlib.Path(__file__).resolve().parents[1]
    if not root.is_dir():
        print(f"目录不存在：{root}", file=sys.stderr)
        return 2
    findings = scan(root)
    for line in findings:
        print(f"ADR-28 违规：{line}", file=sys.stderr)
    print(f"ADR-28 守卫：扫描 {len(list(production_files(root)))} 个生产文件，违规 {len(findings)} 条")
    return 1 if findings else 0


if __name__ == "__main__":
    sys.exit(main())
