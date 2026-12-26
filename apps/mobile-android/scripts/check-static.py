#!/usr/bin/env python3
"""apps/mobile-android 静态一致性自检（本机无 Android SDK/NDK，不做编译）。

检查项：
1. Kotlin 中出现的点分 action id（"domain.verb"）逐一与统一权威源
   contracts/actions/registry.yaml（#685 起合并 cmd + bridge 两面）核对；
   并标注是否在 client-core router 中可路由。实时事件 kind（realtime.*）不是命令，排除。
2. WxlikeCore 调用的 client.<method> 是否都存在于生成的 Kotlin 绑定（绑定缺失时跳过并提示）。
3. 每个 .kt 文件的 ()/[]{}/ 括号平衡（剥离字符串与注释后）。
4. import 行格式基本校验。

退出码：任一硬错误（未知 action / 缺失 client 方法 / 括号不平衡）=> 1。
结果同时写入 apps/mobile-android/docs/action-id-check.md。
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

SCRIPT_DIR = Path(__file__).resolve().parent
ANDROID_ROOT = SCRIPT_DIR.parent
REPO_ROOT = ANDROID_ROOT.parent.parent
KT_ROOT = ANDROID_ROOT / "app" / "src" / "main" / "java"
# #685：action id 的唯一权威源是 contracts/actions/registry.yaml（cmd + bridge 合并集）。
REGISTRY_YAML = REPO_ROOT / "contracts" / "actions" / "registry.yaml"
ROUTER_RS = REPO_ROOT / "crates" / "client-core" / "src" / "runtime" / "router.rs"
BINDING_KT = REPO_ROOT / "crates" / "ffi" / "generated" / "kotlin" / "uniffi" / "wxlike_ffi" / "wxlike_ffi.kt"
REPORT = ANDROID_ROOT / "docs" / "action-id-check.md"

ACTION_RE = re.compile(r'"([a-z_][a-z0-9_]*(?:\.[a-z0-9_]+)+)"')
REGISTRY_ID_RE = re.compile(r"^- id:\s*([A-Za-z0-9_.]+)\s*$", re.M)
CLIENT_CALL_RE = re.compile(r"\bclient\.([a-zA-Z_][A-Za-z0-9_]*)\s*\(")
FUN_RE = re.compile(r"fun\s+`?([A-Za-z_][A-Za-z0-9_]*)`?\s*\(")
IMPORT_RE = re.compile(r"^import\s+([\w.]+)(?:\s+as\s+\w+)?$")


def strip_comments_and_strings(code: str) -> str:
    """把 // 行注释、/* */ 块注释、字符串/字符字面量替换为空格，保留换行与括号。"""
    out: list[str] = []
    i, n = 0, len(code)
    state = "code"  # code | line | block | string | char
    while i < n:
        c = code[i]
        nxt = code[i + 1] if i + 1 < n else ""
        if state == "code":
            if c == "/" and nxt == "/":
                state = "line"; i += 2; continue
            if c == "/" and nxt == "*":
                state = "block"; i += 2; continue
            if c == '"':
                state = "string"; out.append(" "); i += 1; continue
            if c == "'":
                state = "char"; out.append(" "); i += 1; continue
            out.append(c); i += 1; continue
        if state == "line":
            if c == "\n":
                state = "code"; out.append("\n")
            else:
                out.append(" ")
            i += 1; continue
        if state == "block":
            if c == "*" and nxt == "/":
                state = "code"; i += 2; continue
            out.append("\n" if c == "\n" else " "); i += 1; continue
        if state == "string":
            if c == "\\":
                i += 2; continue
            if c == '"':
                state = "code"; out.append(" "); i += 1; continue
            out.append("\n" if c == "\n" else " "); i += 1; continue
        if state == "char":
            if c == "\\":
                i += 2; continue
            if c == "'":
                state = "code"; out.append(" "); i += 1; continue
            out.append(" "); i += 1; continue
    return "".join(out)


def load_registry_ids() -> set[str]:
    """从统一权威源 registry.yaml 抽取全部 action id（cmd + bridge 两面）。"""
    if not REGISTRY_YAML.exists():
        return set()
    return set(REGISTRY_ID_RE.findall(REGISTRY_YAML.read_text(encoding="utf-8")))


def check_action_ids() -> tuple[list[tuple[str, str, str]], list[str]]:
    catalog = load_registry_ids()
    router_text = ROUTER_RS.read_text(encoding="utf-8", errors="replace") if ROUTER_RS.exists() else ""

    used: dict[str, str] = {}
    for kt in sorted(KT_ROOT.rglob("*.kt")):
        raw = kt.read_text(encoding="utf-8", errors="replace")
        # 字符串字面量已被剥离，需在原文上抽取，但要先去注释避免注释里的引号样例。
        no_comments = re.sub(r"/\*.*?\*/", "", raw, flags=re.S)
        no_comments = re.sub(r"//[^\n]*", "", no_comments)
        for aid in ACTION_RE.findall(no_comments):
            # realtime.connected/message/disconnected/... 是 EventSink 事件 kind，
            # 不是可派发命令，不进 action registry 核对。
            if aid.startswith("realtime."):
                continue
            used.setdefault(aid, str(kt.relative_to(ANDROID_ROOT)))

    rows: list[tuple[str, str, str]] = []
    errors: list[str] = []
    for aid in sorted(used):
        if aid in catalog:
            routable = "router" if f'"{aid}"' in router_text else "registry 已登记（router 未显式路由）"
            rows.append((aid, "OK", routable))
        else:
            rows.append((aid, "MISSING", "不在 contracts/actions/registry.yaml"))
            errors.append(f"action id 未在统一注册表登记：{aid}（{used[aid]}）")
    return rows, errors


def check_client_methods() -> tuple[list[tuple[str, str]], list[str], str, list[str]]:
    """返回 (方法行, 硬错误, 跳过说明, 检测到的 client 方法)。

    无论绑定是否存在都先扫描 WxlikeCore.kt 的 ``client.<method>`` 调用并计数，
    避免缺绑定时报告谎称“未检测到调用”。绑定未生成时按模块文档约定跳过方法级
    parity（不算硬错误），但必须如实写出检测到的调用数；绑定存在时逐一核对，
    缺失方法仍是硬错误。
    """
    errors: list[str] = []
    rows: list[tuple[str, str]] = []
    wxlike_core = KT_ROOT / "com" / "wxlike" / "mobile" / "core" / "WxlikeCore.kt"
    detected: list[str] = []
    if wxlike_core.exists():
        text = wxlike_core.read_text(encoding="utf-8", errors="replace")
        detected = sorted(set(CLIENT_CALL_RE.findall(text)))

    if not BINDING_KT.exists():
        if detected:
            note = (
                f"跳过 WxlikeClient 方法核对：检测到 {len(detected)} 个 client.<method> 调用"
                f"（{', '.join(detected)}），但 Kotlin 绑定文件缺失"
                f"（{BINDING_KT.relative_to(REPO_ROOT)}）；需先跑 crates/ffi/regenerate.sh "
                "生成绑定后再做方法级 parity 核对。"
            )
        else:
            note = (
                "跳过 WxlikeClient 方法核对：Kotlin 绑定文件缺失，且 WxlikeCore.kt "
                "未检测到 client.<method> 调用（先跑 crates/ffi/regenerate.sh）。"
            )
        print(f"NOTE {note}")
        return rows, errors, note, detected

    binding = BINDING_KT.read_text(encoding="utf-8", errors="replace")
    available = set(FUN_RE.findall(binding))
    for method in detected:
        if method in available:
            rows.append((method, "OK"))
        else:
            rows.append((method, "MISSING"))
            errors.append(f"WxlikeCore 调用了绑定中不存在的方法：client.{method}")
    return rows, errors, "", detected


def check_brackets_and_imports() -> list[str]:
    errors: list[str] = []
    pairs = {")": "(", "]": "[", "}": "{"}
    for kt in sorted(KT_ROOT.rglob("*.kt")):
        code = strip_comments_and_strings(kt.read_text(encoding="utf-8", errors="replace"))
        stack: list[str] = []
        for ch in code:
            if ch in "([{":
                stack.append(ch)
            elif ch in ")]}":
                if not stack or stack[-1] != pairs[ch]:
                    errors.append(f"{kt.relative_to(ANDROID_ROOT)}: 括号不匹配（遇到 {ch}）")
                    break
                stack.pop()
        else:
            if stack:
                errors.append(f"{kt.relative_to(ANDROID_ROOT)}: 未闭合括号 {stack[-1]}")
        for line in kt.read_text(encoding="utf-8", errors="replace").splitlines():
            s = line.strip()
            if s.startswith("import ") and not IMPORT_RE.match(s):
                errors.append(f"{kt.relative_to(ANDROID_ROOT)}: 非法 import 行：{s}")
    return errors


def main() -> int:
    action_rows, action_errors = check_action_ids()
    client_rows, client_errors, client_note, client_detected = check_client_methods()
    bracket_errors = check_brackets_and_imports()

    lines: list[str] = ["# 静态自检结果（scripts/check-static.py 生成）", ""]
    lines.append("## 1. Kotlin 中的 action id 核对（事实源 contracts/actions/registry.yaml）")
    lines.append("")
    lines.append("| action id | 结果 | client-core 路由 |")
    lines.append("|---|---|---|")
    for aid, status, note in action_rows:
        lines.append(f"| `{aid}` | {status} | {note} |")
    if not action_rows:
        lines.append("| （Kotlin 中未出现点分 action 字符串） | - | - |")
    lines.append("")
    lines.append("> 说明：业务动作（登录/会话/消息/媒体/outbox/群管理）走 WxlikeClient 类型化方法；"
                 "CoreHandle 通用 JSON 通道已删除，realtime.* 事件 kind 不属于 action。")
    lines.append("")
    lines.append("## 2. WxlikeCore -> 生成绑定方法核对")
    lines.append("")
    lines.append("| client 方法 | 结果 |")
    lines.append("|---|---|")
    for m, status in client_rows:
        lines.append(f"| `{m}` | {status} |")
    if client_note:
        # 绑定缺失：如实给出检测到的调用数与跳过原因，不得谎称“未检测到调用”。
        lines.append(
            f"| （绑定缺失，跳过方法级 parity；检测到 {len(client_detected)} 个 "
            "client.<method> 调用） | SKIP |"
        )
    elif not client_rows:
        lines.append("| （WxlikeCore.kt 未检测到 client.<method> 调用） | - |")
    if client_note:
        lines.append("")
        lines.append(f"> {client_note}")
    lines.append("")

    all_errors = action_errors + client_errors + bracket_errors
    lines.append("## 3. 括号 / import 平衡")
    lines.append("")
    if bracket_errors:
        for e in bracket_errors:
            lines.append(f"- ERROR: {e}")
    else:
        lines.append("- 所有 .kt 文件括号平衡，import 行格式正常。")
    lines.append("")
    lines.append("## 4. 结论")
    lines.append("")
    if all_errors:
        lines.append("**存在硬错误：**")
        for e in all_errors:
            lines.append(f"- {e}")
    else:
        lines.append("静态检查通过（未做 Kotlin 编译/APK 构建，本机无 Android SDK/NDK）。")

    REPORT.parent.mkdir(parents=True, exist_ok=True)
    REPORT.write_text("\n".join(lines) + "\n", encoding="utf-8")

    print("\n".join(lines))
    if all_errors:
        print("\ncheck-static: FAILED", file=sys.stderr)
        return 1
    print("\ncheck-static: OK")
    return 0


if __name__ == "__main__":
    sys.exit(main())
