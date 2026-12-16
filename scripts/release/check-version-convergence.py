#!/usr/bin/env python3
"""0.6.0 版本收敛结构守卫（本机可跑，不依赖 node 之外的工具链）。

version-lint.mjs 负责"值一致"；本脚本负责"结构与策略"：
  1. version-lint.sh 必须 exit 0（桌面主轨 + Android 分轨强制源一致）；
  2. 桌面主轨 desktop.enforce=true 且覆盖五处源（package.json / 两个 tauri.conf /
     ui Cargo.toml / 关于页机制），Cargo.lock 为可选生成源；
  3. Android 是**有意分轨**：android.enforce=true、versionRef 指向平台自有
     version/versionCode，build.gradle.kts 两处与 platforms.json 一致；
  4. 已退役但仍被 CI 构建的 Flutter 旧树 apps/mobile 必须以 enforce=false
     盘点源显式登记（不允许版本源完全无人校验）；
  5. Android 分轨策略有书面文档（docs/release/version-tracks.md）。

退出码：0=通过；1=结构漂移/文档缺失；2=环境错误。
"""

from __future__ import annotations

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
PLATFORMS = ROOT / "scripts" / "release" / "platforms.json"
GRADLE = ROOT / "apps" / "mobile-android" / "app" / "build.gradle.kts"
TRACKS_DOC = ROOT / "docs" / "release" / "version-tracks.md"

DESKTOP_REQUIRED_IDS = {
    "desktop-package-json",
    "desktop-tauri-conf",
    "desktop-tauri-macos-conf",
    "desktop-tauri-cargo",
    "desktop-about-mechanism",
}


def fail(message: str, failures: list[str]) -> None:
    failures.append(message)


def main() -> int:
    failures: list[str] = []

    # 1. version-lint 必须通过。
    # 显式 UTF-8 + errors=replace：Windows 上 version-lint.sh 的 stderr 可能含非 UTF-8
    # 字节（如 cp936/GBK 输出），默认 strict 解码会在取尾部时抛 UnicodeDecodeError。
    lint = subprocess.run(
        ["bash", str(ROOT / "scripts" / "release" / "version-lint.sh")],
        cwd=str(ROOT),
        capture_output=True,
        encoding="utf-8",
        errors="replace",
    )
    if lint.returncode != 0:
        # stderr/stdout 在极端情况下可能为 None，用 `or ""` 兜底，避免切片抛 TypeError。
        fail(
            f"version-lint.sh exit={lint.returncode}:\n"
            f"{(lint.stdout or '')[-1500:]}\n{(lint.stderr or '')[-800:]}",
            failures,
        )

    doc = json.loads(PLATFORMS.read_text(encoding="utf-8"))
    platforms = doc.get("platforms", {})

    # 2. 桌面主轨结构。
    desktop = platforms.get("desktop")
    if not desktop or desktop.get("enforce") is not True:
        fail("desktop 平台必须 enforce=true", failures)
    else:
        if desktop.get("versionRef") != "VERSION":
            fail("desktop.versionRef 必须为 VERSION（根 VERSION 权威）", failures)
        ids = {s.get("id") for s in desktop.get("sources", [])}
        missing = DESKTOP_REQUIRED_IDS - ids
        if missing:
            fail(f"desktop 缺少强制源: {sorted(missing)}", failures)

    # 3. Android 有意分轨。
    android = platforms.get("android")
    if not android or android.get("enforce") is not True:
        fail("android 平台必须 enforce=true（有意分轨，不是漏改）", failures)
    else:
        if android.get("versionRef") != "platform:android.version":
            fail("android.versionRef 必须指向 platform:android.version", failures)
        expected_name = android.get("version")
        expected_code = android.get("versionCode")
        if not expected_name or not isinstance(expected_code, int):
            fail("android 必须声明 version 与整数 versionCode", failures)
        gradle = GRADLE.read_text(encoding="utf-8") if GRADLE.is_file() else ""
        name_match = re.search(r'versionName\s*=\s*"([^"]+)"', gradle)
        code_match = re.search(r"versionCode\s*=\s*(\d+)", gradle)
        if not name_match or name_match.group(1) != expected_name:
            fail(f"build.gradle.kts versionName 与 platforms.json 不一致: "
                 f"{name_match.group(1) if name_match else None} != {expected_name}", failures)
        if not code_match or int(code_match.group(1)) != expected_code:
            fail(f"build.gradle.kts versionCode 与 platforms.json 不一致: "
                 f"{code_match.group(1) if code_match else None} != {expected_code}", failures)
        if "分轨" not in android.get("note", ""):
            fail("android.note 必须写明『有意分轨』语义", failures)

    # 4. Flutter 旧树显式盘点（enforce=false，不静默放过）。
    flutter = platforms.get("flutter-legacy")
    if not flutter or flutter.get("enforce") is not False:
        fail("flutter-legacy 必须以 enforce=false 盘点登记（退役但 CI 仍构建，待主代理决策）", failures)
    else:
        if not any(s.get("file") == "apps/mobile/pubspec.yaml" for s in flutter.get("sources", [])):
            fail("flutter-legacy 必须登记 apps/mobile/pubspec.yaml 版本源", failures)

    # 5. 分轨文档。
    if not TRACKS_DOC.is_file() or "Android" not in TRACKS_DOC.read_text(encoding="utf-8"):
        fail("缺少 docs/release/version-tracks.md 或未说明 Android 分轨", failures)

    if failures:
        for item in failures:
            print(f"  FAIL {item}")
        print("[version-convergence] FAIL")
        return 1
    print("[version-convergence] PASS: desktop 五源收敛于 VERSION；Android 0.5.2/7 有意分轨；"
          "Flutter 旧树 enforce=false 显式盘点；分轨文档齐备")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
