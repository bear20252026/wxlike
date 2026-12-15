"""产品依赖锁的共享扫描面；独立安全测试工程不随产品分发。

**扫描面必须穷举。** 这里列的是会进入产品/SBOM 的锁文件；只写死几份再
`if not is_file(): continue`，锁一搬家就会静默少扫一整套依赖。`validate()`
把“登记的锁都在”和“仓库里发现的锁都登记了”都变成阻断项；新增 package/
workspace 时，先在这里登记，再让 SBOM/advisories 覆盖到。
"""

from __future__ import annotations

import os
from pathlib import Path

from .util import DataError

CARGO_LOCKS = (
    ("Cargo.lock", "rust-root"),
    ("ui/src-tauri/Cargo.lock", "desktop"),
    # 以下三份是随仓库提交的 crate 级 Cargo.lock（扫描面穷举，发现即必须登记；
    # 它们与根 workspace 锁并存，SBOM 按 purl 去重、advisories 按面合并）。
    ("crates/favorites/Cargo.lock", "favorites"),
    ("crates/features/content/Cargo.lock", "features-content"),
    ("crates/features/messaging/Cargo.lock", "features-messaging"),
)
NPM_LOCKS = (
    ("apps/desktop-web/package-lock.json", "desktop-web"),
    ("packages/mini-sdk/package-lock.json", "mini-sdk"),
    ("design/ui-v2/prototype/package-lock.json", "design"),
    ("apps/admin/package-lock.json", "admin"),
)
PUBSPEC_LOCKS = (("apps/mobile/pubspec.lock", "mobile"),)

SURFACE_ECOSYSTEM = {
    **{surface: "crates.io" for _, surface in CARGO_LOCKS},
    **{surface: "npm" for _, surface in NPM_LOCKS},
    **{surface: "Pub" for _, surface in PUBSPEC_LOCKS},
}

# 独立安全回归工程：不属于产品依赖图，也不随发布物分发。显式豁免而不是
# 让发现器“碰巧没扫到”，这样删除/搬家时仍会有人看见。
EXEMPT_LOCKS = {
    "tests/security/Cargo.lock": "独立安全回归 workspace，不随产品分发",
}

_LOCK_NAMES = {"Cargo.lock", "package-lock.json", "pubspec.lock"}
_SKIP_DIRS = {".git", "node_modules", "target", ".venv", "venv", "__pycache__"}


def registered_locks() -> dict[str, str]:
    """相对路径 → surface；产品锁的唯一权威清单。"""
    out: dict[str, str] = {}
    for rel, surface in (*CARGO_LOCKS, *NPM_LOCKS, *PUBSPEC_LOCKS):
        if rel in out:
            raise DataError(f"锁文件重复登记：{rel}")
        out[rel] = surface
    return out


def discover_locks(root: Path) -> set[str]:
    """仓库内所有产品锁（排除依赖目录、构建目录与显式豁免项）。"""
    found: set[str] = set()
    for dirpath, dirnames, filenames in os.walk(root):
        # 必须在原地裁剪：node_modules/target 下可能有几万份锁，走进去再过滤
        # 会让门禁从秒级变成分钟级。
        dirnames[:] = sorted(d for d in dirnames if d not in _SKIP_DIRS)
        for name in filenames:
            if name not in _LOCK_NAMES:
                continue
            rel = (Path(dirpath) / name).relative_to(root).as_posix()
            if rel in EXEMPT_LOCKS:
                continue
            found.add(rel)
    return found


def validate(root: Path) -> None:
    """阻断“登记的锁缺失”与“仓库里有未登记的产品锁”。"""
    registered = registered_locks()
    problems: list[str] = []
    for rel in sorted(registered):
        if not (root / rel).is_file():
            problems.append(f"登记的锁文件不存在：{rel}（surface={registered[rel]}）")
    for rel in sorted(discover_locks(root) - set(registered)):
        problems.append(
            f"发现未登记的产品锁：{rel}——先加入 inventory.py，再重生成 SBOM/advisories"
        )
    if problems:
        raise DataError("依赖锁扫描面不完整：\n  - " + "\n  - ".join(problems))
