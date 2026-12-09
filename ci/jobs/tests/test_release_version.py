#!/usr/bin/env python3
"""发布版本单一真相源自测。

0.4.0 那轮出现过的漂移：`ui/src-tauri/tauri*.conf.json` 已经是 0.4.0，而
`apps/desktop-web/package.json` 还停在 0.1.0，安装包里塞的前端包版本号与壳版本
对不上，发出去也没法从产物反查版本。这里把四个必须一致的来源钉在一起：

1. `ui/src-tauri/tauri.conf.json`（Windows/Linux 壳版本，也是安装包版本来源）
2. `ui/src-tauri/tauri.macos.conf.json`（macOS 壳版本）
3. `apps/desktop-web/package.json`（前端包版本）
4. `apps/desktop-web/package-lock.json` 的根版本与 `packages[""].version`

另钉两件与发布相关的事：

5. 两个安装包 workflow 的 artifact 名必须从 `artifact_meta` 步骤的输出派生，
   不允许再把版本号写死在 workflow 里（0.3.0 时代的做法）。
6. 仓库里不允许再出现 `0.3.0` 这种旧版本硬编码（`.github/` 范围内）。
"""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
TAURI_WIN = ROOT / "ui" / "src-tauri" / "tauri.conf.json"
TAURI_MAC = ROOT / "ui" / "src-tauri" / "tauri.macos.conf.json"
PKG = ROOT / "apps" / "desktop-web" / "package.json"
LOCK = ROOT / "apps" / "desktop-web" / "package-lock.json"


def load(path: Path) -> dict:
    with path.open(encoding="utf-8") as handle:
        return json.load(handle)


class ReleaseVersionTest(unittest.TestCase):
    def test_all_version_sources_agree(self) -> None:
        versions = {
            "tauri.conf.json": load(TAURI_WIN)["version"],
            "tauri.macos.conf.json": load(TAURI_MAC)["version"],
            "desktop-web/package.json": load(PKG)["version"],
            "package-lock.json": load(LOCK)["version"],
            "package-lock.json packages['']": load(LOCK)["packages"][""]["version"],
        }
        distinct = set(versions.values())
        self.assertEqual(
            len(distinct),
            1,
            f"版本号出现漂移，应当只有一个真相源：{versions}",
        )

    def test_version_looks_like_a_release(self) -> None:
        version = load(PKG)["version"]
        self.assertRegex(version, r"^\d+\.\d+\.\d+$")

    def test_installer_artifacts_derive_version_from_step_output(self) -> None:
        for name in ("macos-installer.yml", "windows-installer.yml"):
            text = (ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8")
            self.assertIn("artifact_meta", text, f"{name} 缺少 artifact_meta 步骤")
            self.assertRegex(
                text,
                r"name:.*artifact_meta\.outputs\.(version|name)",
                f"{name} 的 artifact 名没有从步骤输出派生",
            )

    def test_no_stale_hardcoded_version(self) -> None:
        github = ROOT / ".github"
        offenders = []
        for path in github.rglob("*"):
            if not path.is_file() or path.suffix not in {".yml", ".yaml"}:
                continue
            for lineno, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if "0.3.0" in line and not re.search(r"v0\.3\.0", line):
                    offenders.append(f"{path.relative_to(ROOT)}:{lineno}")
        self.assertEqual(offenders, [], f"workflow 里仍有旧版本硬编码：{offenders}")


if __name__ == "__main__":
    unittest.main()
