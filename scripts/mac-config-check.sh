#!/usr/bin/env bash
# Read-only validation of ui/src-tauri/tauri.macos.conf.json (M1 owns this file).
#
# 非致命设计：CI 不修改 M1 的配置；字段不符只在 job 日志里打 ::warning:: 并在最终报告指出，
# 不让构建 job 变红（CI 侧无法替 M1 改这个文件）。文件缺失时直接 notice 并 exit 0。
#
# 用法：bash scripts/mac-config-check.sh [path/to/tauri.macos.conf.json]
set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
CFG="${1:-$REPO_ROOT/ui/src-tauri/tauri.macos.conf.json}"

if [ ! -f "$CFG" ]; then
  echo "::notice::$CFG not present yet (M1 owns it); first toolchain run used base tauri.conf.json. Will validate bundle.targets / minimumSystemVersion once it lands."
  exit 0
fi

python3 - "$CFG" <<'PY'
import json
import sys

path = sys.argv[1]
try:
    with open(path, encoding="utf-8") as fh:
        cfg = json.load(fh)
except Exception as exc:  # noqa: BLE001 - report any parse problem as a non-fatal warning
    print(f"::warning::{path} is not valid JSON: {exc}")
    print("[mac-config] WARN (non-fatal; M1 owns tauri.macos.conf.json)")
    sys.exit(0)

bundle = cfg.get("bundle", {}) or {}
targets = bundle.get("targets")
min_version = (bundle.get("macOS", {}) or {}).get("minimumSystemVersion")

print(f"[mac-config] bundle.targets = {targets}")
print(f"[mac-config] bundle.macOS.minimumSystemVersion = {min_version}")

ok = True
if targets is not None and not ("app" in targets and "dmg" in targets):
    print("::warning::tauri.macos.conf.json bundle.targets should include both 'app' and 'dmg'")
    ok = False
if min_version != "11.0":
    print(f"::warning::bundle.macOS.minimumSystemVersion expected '11.0', got {min_version!r}")
    ok = False

if ok:
    print("[mac-config] PASS")
else:
    print("[mac-config] WARN (non-fatal; M1 owns tauri.macos.conf.json, CI does not modify it)")
PY
