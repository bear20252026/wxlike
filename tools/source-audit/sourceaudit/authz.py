"""授权矩阵：源码路由 ↔ 矩阵 ↔ 越权用例 的三方核对（G17-03）。

这类门禁最容易退化成"一份没人更新的表格"。所以这里不做"人写矩阵、工具读矩阵"，
而是**从源码里扫出路由**，再要求矩阵与之逐条对齐：

* 源码里有、矩阵里没有 → 新端点没经过授权评审（`AUTHZ-UNREGISTERED`）；
* 矩阵里有、源码里没有 → 矩阵过期，读数会骗人（`AUTHZ-STALE`）；
* 两边都有但 `auth` 判定不一致 → 有人在矩阵里手改了鉴权结论（`AUTHZ-AUTH-DRIFT`）；
* 私有端点没有负向用例 → 没有证据证明它真的会拒绝（`AUTHZ-NO-TEST`）；
* 引用的用例在 tests/security 里不存在 → 证据是编的（`AUTHZ-GHOST-TEST`）。

`sync` 只做"把源码的新路由补进矩阵、保留人工字段"，绝不覆盖人写的内容。
"""

from __future__ import annotations

import json
import re
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .model import Report, Severity
from .util import DataError, atomic_write, load_json, read_text, repo_root

MATRIX_SCHEMA = "wxlike.authz-matrix.v1"
DEFAULT_SWEEP_TEST = "unauth_sweep_rejects_every_private_route"
_METHODS = ("get", "post", "put", "delete", "patch", "head", "options")
_METHOD_RE = re.compile(r"\b(" + "|".join(_METHODS) + r")\s*\(")
_NAME_RE = re.compile(r"\s*([A-Za-z_][A-Za-z0-9_]*)\s*\)")
_PATH_PARAM_RE = re.compile(r"\{([^}]+)\}")
_ROUTE_RE = re.compile(r"\.route\s*\(")
_LITERAL_RE = re.compile(r'"([^"]+)"')
_HANDLER_MARKERS = ("State(", "Authed", "AdminAuth", "ApiPath(", "ApiJson(", "Query(", "HeaderMap")

# 提取器 → 鉴权语义的**显式映射表**。不能用 `"Authed" in signature` 子串判定：
# `OptionalAuthed` 也含 "Authed"，会被误判成强制会话。顺序上 OptionalAuthed 必须
# 先于 Authed 匹配。
#   admin      管理面（x-admin-token / require_admin）
#   optional   可选会话提取器：缺失/过期不拒绝，但 handler 必须在函数体调用域权限层强制
#   user       强制会话提取器：缺凭据即 401
EXTRACTOR_AUTH = (
    ("AdminAuth", "admin"),
    ("OptionalAuthed", "optional"),
    ("Authed", "user"),
)

# `optional` 语义的落地证据：OptionalAuthed 只负责"取不取得到会话"，真正的访问决策
# 必须在域权限层（如 `Platform::profile_view`）。handler 函数体里一个都不出现，
# 就是"挂了可选提取器却不鉴权"的漂移，check 必须报 AUTHZ-OPTIONAL-NO-PERMISSION。
PERMISSION_LAYER_CALLS = (
    "profile_view",
    "decide_profile_access",
    "fields_for",
    "require_permission",
    "check_access",
    "authorize",
)

# 路径参数 → 对象类型（授权矩阵里的 `object` 列）
OBJECT_OF = {
    "gid": "group",
    "group_id": "group",
    "id": "object",
    "conv": "conversation",
    "conv_id": "conversation",
    "sid": "session",
    "mid": "media",
    "media_id": "media",
    "fid": "favorite",
    "uid": "user",
    "user": "user",
    "user_id": "user",
    "req_id": "friend_request",
    "msg_id": "message",
    "device_id": "device",
    "comment_id": "comment",
    "moment_id": "moment",
    "video_id": "video",
    "peer": "user",
    "token": "invite_token",
    "channel": "channel",
}


@dataclass(frozen=True)
class Route:
    method: str
    path: str
    handler: str
    module: str
    auth: str


AUTHZ_SCAN_ROOTS = (
    "crates/platform/src",
    "server/src/relations_mount/http",
)


def scan_routes(root: Path) -> list[Route]:
    """扫平台及已迁出 feature 挂载里的生产 `.route(...)`。

    #684 3B-2f：friends/groups/groups_admin/relations 路由从 platform 迁到
    `server/src/relations_mount/http`，路由扫描必须跟随源码迁移，否则矩阵
    只能删除这些端点的授权证据（关系域仍要接受同一套路由 ↔ 矩阵核对）。
    `#[cfg(test)]` 标注的测试项/模块先按 Rust 词法剥掉：测试里用
    `Router::new().route(...)` 造夹具不是生产路由，不能计入矩阵核对。
    """
    routes: list[Route] = []
    sources = []
    for scan_root in AUTHZ_SCAN_ROOTS:
        base = root / scan_root
        if not base.is_dir():
            continue
        sources.extend(
            (path, _strip_cfg_test_items(read_text(path)))
            for path in sorted(base.rglob("*.rs"))
        )
    macro_defs: dict[str, str] = {}
    for _, text in sources:
        macro_defs.update(_macro_definitions(text))
    for path, text in sources:
        module = str(path.relative_to(root)).replace("\\", "/")
        for args in _route_calls(text):
            literal = _LITERAL_RE.search(args)
            if not literal:
                # 动态路径（变量/常量）无法做矩阵对照；静默跳过等于少一条
                # 端点。要求先把路径写成字面量，再登记矩阵。
                raise DataError(
                    f"路由路径不是字符串字面量：{module} 的 .route(...)；"
                    "授权矩阵无法核对动态路径"
                )
            for method, handler, auth in _methods_of(args, text, macro_defs):
                routes.append(Route(method.upper(), literal.group(1), handler, module, auth))
    if not routes:
        raise DataError("没有扫到任何 .route(...)：平台路由结构变了，拒绝对空集合出授权结论")
    return routes


_CFG_TEST_ATTR_RE = re.compile(r"cfg\s*\(\s*test\s*\)\Z")
_RAW_STRING_RE = re.compile(r"(?:br|rb|r)(?P<hashes>#*)\"")
_IDENT_RE = re.compile(r"[A-Za-z0-9_]")


def _strip_cfg_test_items(text: str) -> str:
    """把 `#[cfg(test)]` 标注的项/模块整段替换为空白（保留换行与偏移）。

    仅按 Rust 词法识别真实属性，注释/字符串里的 `#[cfg(test)]` 不算；属性后
    跳过其余属性，定位到该项的 `;` 或配平 `{...}` 结束。无法安全配平时不剥
    （宁可不删生产文本，也不冒险吞代码）。
    """
    n = len(text)
    chars = list(text)
    i = 0
    while i < n:
        skipped = _skip_rust_lexeme(text, i)
        if skipped is not None:
            i = skipped
            continue
        if text[i] == "#" and i + 1 < n and text[i + 1] != "!":
            j = i + 1
            while j < n and text[j] in " \t\r\n":
                j += 1
            if j < n and text[j] == "[":
                attr_end = _matching_delim(text, j, "[", "]")
                if attr_end is not None and _CFG_TEST_ATTR_RE.fullmatch(
                    text[j + 1 : attr_end - 1].strip()
                ):
                    item_end = _cfg_test_item_end(text, attr_end)
                    if item_end is not None:
                        for k in range(i, item_end):
                            if chars[k] != "\n":
                                chars[k] = " "
                        i = item_end
                        continue
        i += 1
    return "".join(chars)


def _cfg_test_item_end(text: str, start: int) -> int | None:
    """从 `#[cfg(test)]` 之后找到该测试项的结尾（含 `;` 或配平的 `{...}`）。"""
    n = len(text)
    i = start
    # 跳过同一项上的其余属性（例如 #[allow(...)]）与空白/注释
    while True:
        while i < n and text[i] in " \t\r\n":
            i += 1
        skipped = _skip_rust_lexeme(text, i)
        if skipped is not None:
            i = skipped
            continue
        if i < n and text[i] == "#":
            j = i + 1
            while j < n and text[j] in " \t\r\n":
                j += 1
            if j < n and text[j] == "[":
                end = _matching_delim(text, j, "[", "]")
                if end is not None:
                    i = end
                    continue
        break
    paren = bracket = 0
    while i < n:
        skipped = _skip_rust_lexeme(text, i)
        if skipped is not None:
            i = skipped
            continue
        ch = text[i]
        if ch == "(":
            paren += 1
        elif ch == ")":
            paren = max(0, paren - 1)
        elif ch == "[":
            bracket += 1
        elif ch == "]":
            bracket = max(0, bracket - 1)
        elif ch == "{" and paren == 0 and bracket == 0:
            return _matching_delim(text, i, "{", "}")
        elif ch == ";" and paren == 0 and bracket == 0:
            return i + 1
        i += 1
    return None


def _matching_delim(text: str, open_at: int, open_ch: str, close_ch: str) -> int | None:
    """返回从 `open_at` 处开括号开始、配平闭括号之后的下标。"""
    n = len(text)
    depth = 1
    i = open_at + 1
    while i < n:
        skipped = _skip_rust_lexeme(text, i)
        if skipped is not None:
            i = skipped
            continue
        ch = text[i]
        if ch == open_ch:
            depth += 1
        elif ch == close_ch:
            depth -= 1
            if depth == 0:
                return i + 1
        i += 1
    return None


def _skip_rust_lexeme(text: str, i: int) -> int | None:
    """若 `i` 处是注释/字符串/字符字面量起点，返回其之后下标；否则 None。"""
    n = len(text)
    if text.startswith("//", i):
        j = text.find("\n", i + 2)
        return n if j < 0 else j + 1
    if text.startswith("/*", i):
        depth = 1
        j = i + 2
        while j < n and depth:
            if text.startswith("//", j):
                k = text.find("\n", j + 2)
                j = n if k < 0 else k + 1
            elif text.startswith("/*", j):
                depth += 1
                j += 2
            elif text.startswith("*/", j):
                depth -= 1
                j += 2
            else:
                j += 1
        return j
    prev_ident = i > 0 and _IDENT_RE.match(text[i - 1]) is not None
    if not prev_ident:
        raw = _RAW_STRING_RE.match(text, i)
        if raw:
            closing = '"' + raw.group("hashes")
            end = text.find(closing, raw.end())
            return n if end < 0 else end + len(closing)
    if text[i] == "b" and i + 1 < n and text[i + 1] == '"':
        return _skip_quoted_string(text, i + 1)
    if text[i] == '"':
        return _skip_quoted_string(text, i)
    if text[i] == "'":
        if i + 1 < n and text[i + 1] == "\\":
            j = i + 1
            while j < n and text[j] != "\n":
                if text[j] == "\\":
                    j += 2
                    continue
                if text[j] == "'":
                    return j + 1
                j += 1
            return None
        if i + 2 < n and text[i + 2] == "'":
            return i + 3
    return None


def _skip_quoted_string(text: str, quote_at: int) -> int:
    n = len(text)
    j = quote_at + 1
    while j < n:
        if text[j] == "\\":
            j += 2
            continue
        if text[j] == '"':
            return j + 1
        j += 1
    return n


def _route_calls(text: str) -> list[str]:
    """取出每个 `.route( ... )` 的实参文本（括号配平，支持换行与链式）。"""
    out: list[str] = []
    for m in _ROUTE_RE.finditer(text):
        depth = 1
        i = start = m.end()
        while i < len(text) and depth:
            ch = text[i]
            if ch == "(":
                depth += 1
            elif ch == ")":
                depth -= 1
            i += 1
        out.append(text[start : i - 1])
    return out


def _methods_of(
    args: str, file_text: str, macro_defs: dict[str, str] | None = None
) -> list[tuple[str, str, str]]:
    """一条 `.route(...)` 里可能有多个方法（`get(a).post(b)`），也可能内联闭包。

    内联闭包（`get(|State(..), authed: Authed| async move {...})`）没有名字可查，
    但它**恰恰最容易被漏掉**——按名字扫路由的工具会视而不见。
    """
    hits = list(_METHOD_RE.finditer(args))
    out: list[tuple[str, str, str]] = []
    for idx, hit in enumerate(hits):
        end = hits[idx + 1].start() if idx + 1 < len(hits) else len(args)
        segment = args[hit.end() : end]
        named = _NAME_RE.match(segment)
        if named:
            handler = named.group(1)
            out.append((hit.group(1), handler, _handler_auth(file_text, handler, macro_defs)))
            continue
        if "admin_ok(" in segment or "x-admin-token" in segment:
            auth = "admin"
        elif "OptionalAuthed" in segment:
            auth = "optional"
        elif "Authed" in segment:
            auth = "user"
        else:
            auth = "public"
        out.append((hit.group(1), "<inline>", auth))
    return out


def _handler_auth(
    file_text: str, handler: str, macro_defs: dict[str, str] | None = None
) -> str:
    """从处理函数签名判定鉴权：`Authed` 提取器 = 用户态；`AdminAuth` 提取器
    或 `admin_ok(` = 管理面（#245 起管理面鉴权走提取器，签名即证据）。

    同名陷阱：`Platform` 上常有同名的业务方法（`send_channel_message`、
    `mention_all` …），它们也写成 `pub async fn xxx(`。只按第一个同名签名匹配会把
    **方法**当成**路由处理器**，于是私有端点被误判成公开——这比漏扫更危险，
    因为"公开"会被写进矩阵，看起来还像是评审过的结论。
    所以这里收集所有同名签名，优先选带 axum 提取器的那个。
    """
    candidates = list(re.finditer(r"\basync fn " + re.escape(handler) + r"\s*\(", file_text))
    if not candidates:
        # 宏生成的 handler（`delete_endpoint!(remove, ...)`）在源码里没有签名，
        # 但宏体里的提取器就是它的签名。只认“宏体确实声明了 async fn $name
        # 且带 Authed/AdminAuth”的形态，避免把任意同名宏当成鉴权证据。
        return _macro_handler_auth(file_text, handler, macro_defs)
    signatures = [_signature_at(file_text, m.end()) for m in candidates]
    handler_shaped = [item for item in signatures if any(marker in item[0] for marker in _HANDLER_MARKERS)]
    signature, end = (handler_shaped or signatures)[0]
    body = file_text[end : _next_fn(file_text, end)]
    if "AdminAuth" in signature:
        return "admin"
    if "require_admin(" in body or "admin_ok(" in body or "x-admin-token" in body:
        return "admin"
    extractor = _extractor_auth(signature)
    if extractor is not None:
        return extractor
    return "public"


def _extractor_auth(signature: str) -> str | None:
    """按显式映射表把 handler 签名里的提取器映射成鉴权语义；无提取器返回 None。"""
    for marker, auth in EXTRACTOR_AUTH:
        if marker in signature:
            return auth
    return None


def _optional_body_uses_permission_layer(body: str) -> bool:
    """OptionalAuthed 处理器的函数体必须调用域权限层（profile_view 之类）。

    只在签名里放 OptionalAuthed 而函数体不做任何访问决策，等于"可选会话 + 不鉴权"，
    必须被 check 抓到，而不是被当成公开端点悄悄放过。
    """
    return any(
        re.search(r"\b" + re.escape(name) + r"\s*\(", body) for name in PERMISSION_LAYER_CALLS
    )


def _named_handler_body(root: Path, module: str, handler: str) -> str | None:
    """按模块文件 + 处理器名取回函数体；同名业务方法陷阱与 `_handler_auth` 一致处理。"""
    path = root / module
    if not path.is_file():
        return None
    file_text = read_text(path)
    candidates = list(re.finditer(r"\basync fn " + re.escape(handler) + r"\s*\(", file_text))
    if not candidates:
        return None
    signatures = [_signature_at(file_text, m.end()) for m in candidates]
    handler_shaped = [
        item for item in signatures if any(marker in item[0] for marker in _HANDLER_MARKERS)
    ]
    signature, end = (handler_shaped or signatures)[0]
    return file_text[end : _next_fn(file_text, end)]


def _signature_at(text: str, start: int) -> tuple[str, int]:
    depth = 1
    i = start
    while i < len(text) and depth:
        ch = text[i]
        if ch == "(":
            depth += 1
        elif ch == ")":
            depth -= 1
        i += 1
    return text[start : i - 1], i


def _next_fn(text: str, start: int) -> int:
    m = re.search(r"\n(?:pub )?(?:async )?fn ", text[start:])
    return start + m.start() if m else min(len(text), start + 8000)


def _matrix_path(root: Path) -> Path:
    return root / "security/threat-model/authz-matrix.json"


def load_matrix(root: Path) -> dict[str, Any]:
    data = load_json(_matrix_path(root))
    if data.get("schema") != MATRIX_SCHEMA:
        raise DataError(f"authz-matrix schema 必须是 {MATRIX_SCHEMA}")
    return data


def sync(root: Path, write: bool) -> Report:
    """补新路由、删失效路由，保留人工字段（object/scope/tests/notes/exempt）。"""
    report = Report("authz-sync")
    try:
        matrix = load_matrix(root)
        rows = list(matrix.get("routes", []))
    except DataError:
        matrix = {"schema": MATRIX_SCHEMA, "generated_from": "crates/platform/src", "routes": []}
        rows = []
    existing = {(r["method"], r["path"]): r for r in rows}
    routes = scan_routes(root)
    added = updated = 0
    new_rows = []
    for route in routes:
        row = existing.pop((route.method, route.path), None)
        if row is None:
            added += 1
            row = _default_row(route)
        elif row.get("handler") != route.handler or row.get("auth") != route.auth:
            updated += 1
            row.update({"handler": route.handler, "module": route.module, "auth": route.auth})
        new_rows.append(row)
    stale = list(existing.values())
    matrix["routes"] = sorted(new_rows, key=lambda r: (r["path"], r["method"]))
    changed = atomic_write(_matrix_path(root), _dump(matrix)) if write else False
    report.ok(
        "AUTHZ-SYNC",
        "routes",
        f"源码 {len(routes)} 条；新增 {added}、更新 {updated}、失效 {len(stale)}；写入={changed}",
    )
    report.meta.update(
        {"source_routes": len(routes), "added": added, "updated": updated, "stale": len(stale), "written": changed}
    )
    return report


def _default_row(route: Route) -> dict[str, Any]:
    params = _PATH_PARAM_RE.findall(route.path)
    obj = OBJECT_OF.get(params[-1], "object") if params else "endpoint"
    row: dict[str, Any] = {
        "method": route.method,
        "path": route.path,
        "handler": route.handler,
        "module": route.module,
        "auth": route.auth,
        "object": obj,
        "scope": "self" if not params else "owner",
        "tests": [] if route.auth == "public" else [DEFAULT_SWEEP_TEST],
    }
    if route.auth == "public":
        row["public_reason"] = "TODO：未填理由的公开端点在 check 时会失败"
    return row


def _dump(matrix: dict[str, Any]) -> str:
    return json.dumps(matrix, ensure_ascii=False, indent=2) + "\n"


def check(root: Path | None = None) -> Report:
    root = root or repo_root()
    matrix = load_matrix(root)
    rows = matrix.get("routes", [])
    report = Report("authz", meta={"matrix_rows": len(rows)})
    routes = scan_routes(root)
    by_key = {(r["method"], r["path"]): r for r in rows}
    if len(by_key) != len(rows):
        report.fail(
            "AUTHZ-DUPLICATE",
            "matrix",
            f"矩阵有 {len(rows)} 行，但只有 {len(by_key)} 个唯一 (method,path)：重复行会互相覆盖",
            Severity.HIGH,
        )
    source_keys = {(r.method, r.path) for r in routes}
    if len(source_keys) != len(routes):
        report.fail(
            "AUTHZ-DUPLICATE",
            "source",
            f"源码扫出 {len(routes)} 条路由，但只有 {len(source_keys)} 个唯一 (method,path)",
            Severity.HIGH,
        )

    for route in routes:
        row = by_key.get((route.method, route.path))
        if row is None:
            report.fail(
                "AUTHZ-UNREGISTERED",
                f"{route.method} {route.path}",
                f"新端点未登记授权矩阵（{route.module}:{route.handler}）：先 sync 再补 tests",
                Severity.HIGH,
            )
            continue
        if row.get("auth") != route.auth:
            report.fail(
                "AUTHZ-AUTH-DRIFT",
                f"{route.method} {route.path}",
                f"矩阵写 auth={row.get('auth')!r}，源码是 {route.auth!r}（handler={route.handler}）",
                Severity.CRITICAL,
            )
        # optional = 可选会话提取器 + 域层强制：签名只证明"取到了可选 token"，
        # 函数体必须真的调用权限层，否则就是挂着 OptionalAuthed 的公开端点。
        if route.auth == "optional" and route.handler != "<inline>":
            body = _named_handler_body(root, route.module, route.handler)
            if body is None or not _optional_body_uses_permission_layer(body):
                report.fail(
                    "AUTHZ-OPTIONAL-NO-PERMISSION",
                    f"{route.method} {route.path}",
                    "OptionalAuthed 是可选会话提取器，handler 必须在函数体调用域权限层"
                    f"（如 profile_view）完成强制；未发现 {PERMISSION_LAYER_CALLS} 调用",
                    Severity.CRITICAL,
                )
    for key in by_key:
        if key not in source_keys:
            report.fail("AUTHZ-STALE", f"{key[0]} {key[1]}", "矩阵里有、源码里没有：矩阵过期", Severity.MEDIUM)

    tests = _test_names(root)
    for row in rows:
        subject = f"{row['method']} {row['path']}"
        if row.get("auth") == "public":
            reason = str(row.get("public_reason", ""))
            if not reason.strip() or "TODO" in reason:
                report.fail("AUTHZ-PUBLIC", subject, "公开端点必须写 public_reason（为什么不需要鉴权）", Severity.HIGH)
            continue
        exempt = row.get("exempt")
        if exempt:
            if not exempt.get("reason") or not exempt.get("issue"):
                report.fail("AUTHZ-EXEMPT", subject, "豁免必须写 reason + issue", Severity.MEDIUM)
            continue
        referenced = row.get("tests") or []
        if not referenced:
            report.fail("AUTHZ-NO-TEST", subject, "私有端点没有负向用例：无法证明它会拒绝", Severity.HIGH)
            continue
        for ghost in [t for t in referenced if t not in tests]:
            report.fail("AUTHZ-GHOST-TEST", subject, f"引用的用例 {ghost!r} 在 tests/security 里不存在", Severity.HIGH)

    kinds: dict[str, int] = {}
    for row in rows:
        kinds[row.get("auth", "unknown")] = kinds.get(row.get("auth", "unknown"), 0) + 1
    report.meta.update({"source_routes": len(routes), "kinds": kinds, "test_fns": len(tests)})
    if not report.blocking:
        report.ok(
            "AUTHZ-COVER",
            "routes",
            f"{kinds.get('user', 0)} 用户态 / {kinds.get('optional', 0)} 可选会话+域层强制 / "
            f"{kinds.get('admin', 0)} 管理 / {kinds.get('public', 0)} 公开，全部有证据",
        )
    return report


def _test_names(root: Path) -> set[str]:
    """矩阵 `tests` 字段可引用 tests/security 与各 crate 集成测试里的用例。

    同时登记裸函数名（兼容既有矩阵引用）与 `相对路径::函数名` 限定标识，
    这样 `crates/platform/tests/api.rs::anonymous_profile_enumeration_is_uniform`
    这类跨 workspace 证据引用不会被误判成 AUTHZ-GHOST-TEST。
    """
    names: set[str] = set()
    test_roots = (
        root / "tests/security/tests",
        root / "crates/platform/tests",
        root / "server/tests",
    )
    for base in test_roots:
        if not base.is_dir():
            continue
        for path in base.rglob("*.rs"):
            rel = path.relative_to(root).as_posix()
            for fn in re.findall(r"\bfn\s+([a-z0-9_]+)\s*\(", read_text(path)):
                names.add(fn)
                names.add(f"{rel}::{fn}")
    return names

def _macro_handler_auth(
    file_text: str, handler: str, definitions: dict[str, str] | None = None
) -> str:
    """handler 由 `foo!(handler, ...)` 生成时，从 `macro_rules! foo` 的宏体判定。

    典型形态是 `delete_endpoint!`：宏体里有 `async fn $name(... authed: Authed ...)`。
    没有这个声明就不猜——返回 `unknown`，让矩阵漂移照常报出来。
    """
    definitions = dict(definitions or {})
    definitions.update(_macro_definitions(file_text))
    for m in re.finditer(r"\b([A-Za-z_][A-Za-z0-9_]*)!\s*\(\s*" + re.escape(handler) + r"\b", file_text):
        body = definitions.get(m.group(1), "")
        if "async fn" not in body or "$name" not in body:
            continue
        if "AdminAuth" in body or "require_admin(" in body:
            return "admin"
        if "Authed" in body:
            return "user"
    return "unknown"


def _balanced_braces(text: str, start: int) -> str:
    """从 `{` 之后开始，返回到配对 `}` 之前的宏体文本。"""
    depth = 1
    i = start
    while i < len(text) and depth:
        ch = text[i]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
        i += 1
    return text[start : i - 1]

def _macro_definitions(text: str) -> dict[str, str]:
    """收集一段源码里的 `macro_rules!` 名字 → 宏体。"""
    definitions: dict[str, str] = {}
    for m in re.finditer(r"\bmacro_rules!\s*([A-Za-z_][A-Za-z0-9_]*)\s*{", text):
        definitions[m.group(1)] = _balanced_braces(text, m.end())
    return definitions

