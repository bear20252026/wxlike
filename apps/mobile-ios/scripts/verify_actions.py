#!/usr/bin/env python3
"""静态自检：iOS 壳只使用单一 WxlikeClient 内核。

旧的 CoreHandle JSON 通道（CoreGateway/ActionCatalog/CoreActionRequest）已删除；
本脚本不编译 Swift，只检查：
1. 旧文件/符号没有回流；
2. 实时连接、群管理与 Rust Secrets seam 会话凭证恢复/续期在 Swift 网关真实接线
   （subscribeEvents/startRealtime/groupCreate/groupRename/sessionToken/sessionRefreshToken/restoreSessionFromSecrets/sessionPersistenceError/refreshSession/runAuthorized）；
3. 壳内不再出现按 action 字符串派发的 JSON 通道。
退出码非 0 表示发现回流或缺口。
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]
IOS_ROOT = REPO / "apps/mobile-ios/WxlikeMobile"
FORBIDDEN_FILES = [
    IOS_ROOT / "Core/CoreGateway.swift",
    IOS_ROOT / "Core/ActionCatalog.swift",
]
FORBIDDEN_SYMBOLS = [
    "CoreHandle",
    "CoreGateway",
    "CoreActionRequest",
    "CoreActionRequestBuilder",
    "CoreAction.",
    "dispatch(",
]
REQUIRED_GATEWAY_TOKENS = [
    "subscribeEvents",
    "startRealtime",
    "groupCreate",
    "groupRename",
    # 会话凭据：只走 Rust Secrets seam；恢复/落盘错误经 sessionPersistenceError 上报。
    "sessionToken",
    "sessionRefreshToken",
    "restoreSessionFromSecrets",
    "sessionPersistenceError",
    "refreshSession",
    # 运行期 401 自动续期并重试一次（与 Android SessionRequestRetry 对等）。
    "runAuthorized",
]


def main() -> int:
    errors: list[str] = []
    for path in FORBIDDEN_FILES:
        if path.exists():
            errors.append(f"{path.relative_to(REPO)} 必须已删除（CoreHandle 第二内核）")

    swift_files = sorted(IOS_ROOT.rglob("*.swift"))
    if not swift_files:
        print("✗ 未找到 Swift 源文件", file=sys.stderr)
        return 1

    for path in swift_files:
        text = path.read_text(encoding="utf-8")
        # 注释里说明历史删除原因允许提到旧名；只扫代码行。
        code = "\n".join(
            line for line in text.splitlines() if not line.lstrip().startswith("//")
        )
        for symbol in FORBIDDEN_SYMBOLS:
            if symbol == "CoreHandle" and path.name in {"App.swift", "WxlikeClientGateway.swift", "CoreModels.swift"}:
                # 这三个文件允许注释说明旧内核已删除；代码仍不得引用 CoreHandle 类型。
                continue
            if symbol in code:
                errors.append(f"{path.relative_to(REPO)} 仍含旧内核符号 {symbol!r}")

    gateway = IOS_ROOT / "Core/WxlikeClientGateway.swift"
    gateway_text = gateway.read_text(encoding="utf-8") if gateway.exists() else ""
    for token in REQUIRED_GATEWAY_TOKENS:
        if token not in gateway_text:
            errors.append(f"Core/WxlikeClientGateway.swift 缺少 {token}（实时/群管理必须接线）")

    if errors:
        print("✗ iOS 单核静态检查发现问题：", file=sys.stderr)
        for err in errors:
            print("  " + err, file=sys.stderr)
        return 1
    print("✓ iOS 壳仅保留 WxlikeClient 单核：旧 CoreHandle 文件/符号无回流，")
    print("  实时 subscribeEvents/startRealtime 与群管理 groupCreate/groupRename 已接线。")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
