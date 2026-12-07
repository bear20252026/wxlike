#!/usr/bin/env python3
"""Swift 静态一致性检查（不编译）：
1. 每个 .swift 文件的 ()/[]/{} 括号配平（剥离字符串与注释后）。
2. 已知模块符号使用与 import 一致性（启发式，仅防漏 import）。
3. 不允许出现 TODO/FIXME 之外的假成功占位（fatalError 占位、mock 数据）。
退出码非 0 表示发现问题。不声称编译通过。
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SWIFT_DIR = ROOT / "WxlikeMobile"

# 符号前缀 -> 必须 import 的模块
MODULE_NEEDLES = {
    "SwiftUI": ["View", "ObservableObject", "StateObject", "EnvironmentObject",
                "NavigationStack", "ScrollView", "TextField", "Button", "Picker",
                "ProgressView", "Color", "Image", "Text", "VStack", "HStack", "List"],
    "UIKit": ["UIImage", "UIViewControllerRepresentable", "PHPickerViewController",
              "PHPickerConfiguration", "PHPickerResult"],
    "PhotosUI": ["PhotosPicker", "PhotosPickerItem"],
    "CryptoKit": ["SHA256"],
    "CoreImage": ["CIFilter", "CIContext", "CGAffineTransform"],
    "Security": ["SecRandomCopyBytes", "kSecClassGenericPassword", "SecItemAdd"],
}

# 允许的 fatalError：仅 Keychain/Hash 中系统随机源失败这类不可恢复环境错误。
ALLOWED_FATAL = {"Hash.swift"}


def strip_code(text: str) -> str:
    """剥离行注释、块注释、字符串/字符字面量，保留代码骨架用于括号统计。"""
    out: list[str] = []
    i = 0
    n = len(text)
    state = "code"  # code | line | block | string
    while i < n:
        c = text[i]
        nxt = text[i + 1] if i + 1 < n else ""
        if state == "code":
            if c == "/" and nxt == "/":
                state = "line"; i += 2; continue
            if c == "/" and nxt == "*":
                state = "block"; i += 2; continue
            if c == '"':
                state = "string"; i += 1; continue
            out.append(c); i += 1; continue
        if state == "line":
            if c == "\n":
                state = "code"; out.append("\n")
            i += 1; continue
        if state == "block":
            if c == "*" and nxt == "/":
                state = "code"; i += 2; continue
            if c == "\n":
                out.append("\n")
            i += 1; continue
        if state == "string":
            if c == "\\":
                i += 2; continue
            if c == '"':
                state = "code"
            i += 1; continue
    return "".join(out)


def check_braces(path: Path, code: str) -> list[str]:
    errors: list[str] = []
    pairs = {")": "(", "]": "[", "}": "{"}
    stack: list[tuple[str, int]] = []
    for lineno, line in enumerate(code.splitlines(), 1):
        for ch in line:
            if ch in "([{":
                stack.append((ch, lineno))
            elif ch in ")]}":
                if not stack or stack[-1][0] != pairs[ch]:
                    errors.append(f"{path.name}:{lineno} 括号不匹配 '{ch}'")
                else:
                    stack.pop()
    if stack:
        ch, lineno = stack[-1]
        errors.append(f"{path.name}:{lineno} 未闭合 '{ch}'")
    return errors


def check_imports(path: Path, text: str, code: str) -> list[str]:
    errors: list[str] = []
    imports = set(re.findall(r"^\s*import\s+([A-Za-z0-9_]+)", text, re.M))
    # 在剥离注释/字符串后的代码上扫描符号，避免注释里的模块名造成误报。
    for module, needles in MODULE_NEEDLES.items():
        if module in imports:
            continue
        if any(re.search(r"\b" + re.escape(needle) + r"\b", code) for needle in needles):
            errors.append(f"{path.name} 使用了 {module} 符号但缺少 `import {module}`")
    return errors


def check_placeholders(path: Path, text: str) -> list[str]:
    errors: list[str] = []
    if "fatalError(" in text and path.name not in ALLOWED_FATAL:
        errors.append(f"{path.name} 含 fatalError 占位（除 Hash.swift 系统随机源外不允许）")
    for banned in ["mockData", "fakeSuccess", "TODO_MOCK"]:
        if banned in text:
            errors.append(f"{path.name} 含禁止的假数据标识 {banned}")
    return errors


def main() -> int:
    swift_files = sorted(SWIFT_DIR.rglob("*.swift"))
    if not swift_files:
        print("✗ 未找到 Swift 源文件", file=sys.stderr)
        return 1

    all_errors: list[str] = []
    for path in swift_files:
        text = path.read_text(encoding="utf-8")
        code = strip_code(text)
        all_errors += check_braces(path, code)
        all_errors += check_imports(path, text, code)
        all_errors += check_placeholders(path, text)

    print(f"检查 Swift 文件 {len(swift_files)} 个：")
    for path in swift_files:
        print(f"  - {path.relative_to(ROOT)}")

    if all_errors:
        print("\n✗ 静态检查发现问题：", file=sys.stderr)
        for err in all_errors:
            print("  " + err, file=sys.stderr)
        return 1

    print("\n✓ 括号配平、模块 import 启发式、假成功占位检查均通过（不代表编译通过）。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
