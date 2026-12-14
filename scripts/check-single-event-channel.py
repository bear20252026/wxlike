#!/usr/bin/env python3
"""Task6 双轨守卫：同一语义（入站消息 / 断流 / 出箱统计）只允许一条通道。

0.6.0 双轨清理删除了桌面壳里零订阅的旧旁路事件 `im-in` / `im-down` /
`im-outbox`（前端只听 `core://event`，入站由 `core_bridge::forward_inbound`
下发）。本脚本在本机直接做静态断言，不依赖 tauri 链接；Rust 侧同语义守卫在
`ui/src-tauri/tests/store_orphan_events.rs::no_orphan_legacy_im_channel_events`
（桌面 Rust 测试以 CI 为权威）。

断言：
  1. ui/src-tauri/src 下不得再 emit 三个旧事件（含多行 emit(\\n "name"）；
  2. apps/desktop-web/src 下不得订阅这三个旧事件（listen / onHostEvent）；
  3. 入站唯一桥 forward_inbound 仍在收包泵中被调用；
  4. 断流状态记账 record_hub_disconnected 与 outbox 真实刷盘 flush_with 保留。

退出码：0=全部通过；1=发现双轨复活或关键路径被误删；2=用法/环境错误。
"""

from __future__ import annotations

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BACKEND_SRC = ROOT / "ui" / "src-tauri" / "src"
FRONTEND_SRC = ROOT / "apps" / "desktop-web" / "src"

LEGACY_EVENTS = ("im-in", "im-down", "im-outbox")
RS_EXTS = (".rs",)
FRONTEND_EXTS = (".ts", ".tsx", ".js", ".jsx", ".vue")

# emit( 后允许空白/换行再出现事件名字面量（覆盖多行 app.emit(\n "im-outbox", ...)）。
EMIT_RE = re.compile(r"emit\s*\(\s*[\"'](im-in|im-down|im-outbox)[\"']", re.DOTALL)
LISTEN_RE = re.compile(
    r"(?:listen|onHostEvent)\s*\(\s*[\"'](im-in|im-down|im-outbox)[\"']", re.DOTALL
)


def iter_files(base: Path, exts: tuple[str, ...]):
    if not base.is_dir():
        return
    for path in base.rglob("*"):
        if not path.is_file() or path.suffix not in exts:
            continue
        if any(part in {"target", "node_modules", ".git"} for part in path.parts):
            continue
        yield path


def main() -> int:
    failures: list[str] = []
    checks = 0

    # 1. 后端不得再发射旧事件。
    for path in iter_files(BACKEND_SRC, RS_EXTS):
        text = path.read_text(encoding="utf-8", errors="replace")
        for match in EMIT_RE.finditer(text):
            line = text[: match.start()].count("\n") + 1
            failures.append(f"[emit] {path.relative_to(ROOT)}:{line} 仍发射旧事件 {match.group(1)}")
        checks += 1

    # 2. 前端不得订阅旧事件。
    for path in iter_files(FRONTEND_SRC, FRONTEND_EXTS):
        text = path.read_text(encoding="utf-8", errors="replace")
        for match in LISTEN_RE.finditer(text):
            line = text[: match.start()].count("\n") + 1
            failures.append(f"[listen] {path.relative_to(ROOT)}:{line} 仍订阅旧事件 {match.group(1)}")
        checks += 1

    # 3. 入站唯一桥仍在收包泵中。
    events_rs = BACKEND_SRC / "app_state" / "events.rs"
    events_text = events_rs.read_text(encoding="utf-8") if events_rs.is_file() else ""
    if "forward_inbound(" not in events_text:
        failures.append("[bridge] app_state/events.rs 缺少 forward_inbound( 调用，入站通道可能被误删")
    else:
        checks += 1
    if EMIT_RE.search(events_text):
        failures.append("[bridge] events.rs 仍含旧 im-* emit")

    # 4. 断流记账与 outbox 刷盘必须保留（清理的是旁路事件，不是状态/发送路径）。
    if "record_hub_disconnected(" not in events_text:
        failures.append("[state] events.rs 缺少 record_hub_disconnected(，断流离线记账被误删")
    else:
        checks += 1
    hub_rs = BACKEND_SRC / "app_state" / "hub.rs"
    hub_text = hub_rs.read_text(encoding="utf-8") if hub_rs.is_file() else ""
    if "flush_with(" not in hub_text:
        failures.append("[outbox] app_state/hub.rs 缺少 flush_with(，真实重发路径被误删")
    else:
        checks += 1

    print(f"[single-event-channel] scanned {checks} source files/checks")
    if failures:
        for item in failures:
            print(f"  FAIL {item}")
        print("[single-event-channel] FAIL: 旧双通道事件复活或关键路径缺失")
        return 1
    print("[single-event-channel] PASS: im-in/im-down/im-outbox 零发射零订阅，"
          "入站唯一走 core://event，断流记账与 outbox 刷盘保留")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
