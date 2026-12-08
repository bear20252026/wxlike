#!/usr/bin/env bash
# WxLike macOS universal artifact health check — runs on macos-latest after `tauri build`.
#
# 逐项体检，任一 FAIL 则 exit 1（让 workflow job 变红）。只做只读检查，不修改产物。
#
# 用法：
#   bash scripts/mac-verify.sh [BUNDLE_ROOT]
# 也可用环境变量 BUNDLE_ROOT 覆盖；默认指向
#   ui/src-tauri/target/universal-apple-darwin/release/bundle
#
# 检查项：
#   1. .app / .dmg / .app.tar.gz 存在
#   2. .app/Contents/MacOS 主二进制存在且 > 5 MB
#   3. lipo -info 同时含 x86_64 与 arm64（universal）
#   4. codesign -dv 记录 Signature=adhoc（ad-hoc，未公证）
#   5. .app/Contents/Resources 内前端资源（html + assets/）存在
#   6. hdiutil verify 校验 .dmg
set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
BUNDLE_ROOT="${1:-${BUNDLE_ROOT:-$REPO_ROOT/ui/src-tauri/target/universal-apple-darwin/release/bundle}}"

PASS=0
FAIL=0

ok()   { printf '[PASS] %s\n' "$1"; PASS=$((PASS + 1)); }
bad()  { printf '[FAIL] %s\n' "$1"; FAIL=$((FAIL + 1)); }
warn() { printf '[WARN] %s\n' "$1"; }
section() { printf '\n===== %s =====\n' "$1"; }

section "Bundle root: $BUNDLE_ROOT"
if [ ! -d "$BUNDLE_ROOT" ]; then
  echo "::error::bundle root missing: $BUNDLE_ROOT"
  exit 1
fi

APP="$(find "$BUNDLE_ROOT/macos" -maxdepth 1 -name '*.app' -type d 2>/dev/null | head -n1 || true)"
DMG="$(find "$BUNDLE_ROOT/dmg" -maxdepth 1 -name '*.dmg' -type f 2>/dev/null | head -n1 || true)"
TGZ="$(find "$BUNDLE_ROOT" -maxdepth 1 -name '*.app.tar.gz' -type f 2>/dev/null | head -n1 || true)"

# 1) 产物存在性
if [ -n "$APP" ] && [ -d "$APP" ]; then
  ok ".app present: $APP"
else
  bad ".app missing under $BUNDLE_ROOT/macos"
fi

if [ -n "$DMG" ] && [ -f "$DMG" ]; then
  ok ".dmg present: $DMG"
else
  bad ".dmg missing under $BUNDLE_ROOT/dmg"
fi

if [ -n "$TGZ" ] && [ -f "$TGZ" ] && [ -s "$TGZ" ]; then
  ok "app.tar.gz present: $TGZ ($(du -h "$TGZ" | cut -f1))"
else
  bad "app.tar.gz missing or empty under $BUNDLE_ROOT"
fi

# 2) 定位主可执行文件（优先 Info.plist 的 CFBundleExecutable）
EXEC=""
if [ -n "$APP" ] && [ -d "$APP" ]; then
  EXEC="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$APP/Contents/Info.plist" 2>/dev/null || true)"
  if [ -z "$EXEC" ]; then
    EXEC="$(find "$APP/Contents/MacOS" -maxdepth 1 -type f -perm -u+x 2>/dev/null | head -n1 || true)"
    [ -n "$EXEC" ] && EXEC="$(basename "$EXEC")"
  fi
fi
BIN=""
if [ -n "$EXEC" ]; then
  BIN="$APP/Contents/MacOS/$EXEC"
fi

if [ -n "$BIN" ] && [ -f "$BIN" ]; then
  SIZE="$(stat -f%z "$BIN" 2>/dev/null || echo 0)"
  if [ "$SIZE" -gt 5242880 ]; then
    ok "main binary exists and > 5 MB: $BIN ($((SIZE / 1024 / 1024)) MB)"
  else
    bad "main binary too small or missing: $BIN size=$SIZE bytes"
  fi
else
  bad "main executable not found under $APP/Contents/MacOS (CFBundleExecutable='$EXEC')"
fi

# 3) lipo 必须同时含 x86_64 与 arm64
if [ -n "$BIN" ] && [ -f "$BIN" ]; then
  section "lipo -info"
  LIPO_OUT="$(lipo -info "$BIN" 2>&1 || true)"
  echo "$LIPO_OUT"
  if echo "$LIPO_OUT" | grep -q 'x86_64' && echo "$LIPO_OUT" | grep -q 'arm64'; then
    ok "lipo -info contains both x86_64 and arm64 (universal)"
  else
    bad "lipo -info missing x86_64/arm64: $LIPO_OUT"
  fi
else
  bad "skip lipo check: no main binary"
fi

# 4) codesign 必须是 ad-hoc（Signature=adhoc）
if [ -n "$APP" ] && [ -d "$APP" ]; then
  section "codesign -dv (app)"
  CS_OUT="$(codesign -dv "$APP" 2>&1 || true)"
  echo "$CS_OUT"
  if echo "$CS_OUT" | grep -q 'Signature=adhoc'; then
    ok "codesign records Signature=adhoc (ad-hoc; NOT Developer ID, NOT notarized)"
  else
    SIG_LINE="$(echo "$CS_OUT" | grep -i 'Signature=' | head -n1 || true)"
    bad "codesign -dv did not report Signature=adhoc (got: ${SIG_LINE:-<none>})"
  fi
  # --deep --strict 对 ad-hoc 签名有时因资源密封/嵌套代码告警返回非零；本脚本的硬断言是
  # 上面的 Signature=adhoc。这里只记录结果、不计 FAIL，避免对 ad-hoc 误红。
  if codesign --verify --deep --strict "$APP" 2>/dev/null; then
    ok "codesign --verify --deep --strict passes"
  else
    warn "codesign --verify --deep --strict returned non-zero (informational; Signature=adhoc remains the gate)"
  fi
else
  bad "skip codesign check: no .app"
fi

# 5) Contents/Resources 里必须有前端资源（html + assets/）。
#    Tauri v2 通常把 frontendDist 直接放到 Resources 根，这里递归查找以兼容层级差异。
if [ -n "$APP" ] && [ -d "$APP/Contents/Resources" ]; then
  RES="$APP/Contents/Resources"
  HTML_FILE="$(find "$RES" -maxdepth 3 -type f \( -name 'index.html' -o -name 'win.html' \) 2>/dev/null | head -n1 || true)"
  ASSETS_DIR="$(find "$RES" -maxdepth 3 -type d -name assets 2>/dev/null | head -n1 || true)"
  ASSETS_NONEMPTY=0
  if [ -n "$ASSETS_DIR" ] && [ -n "$(find "$ASSETS_DIR" -type f 2>/dev/null | head -n1)" ]; then
    ASSETS_NONEMPTY=1
  fi
  if [ -n "$HTML_FILE" ] && [ "$ASSETS_NONEMPTY" -eq 1 ]; then
    ok "frontend resources present in Contents/Resources (html + assets/)"
    echo "    html: $HTML_FILE"
    echo "    assets: $ASSETS_DIR"
    find "$RES" -maxdepth 2 -type f 2>/dev/null | head -n 20 | sed 's/^/    /'
  else
    bad "frontend resources incomplete under $RES (html='${HTML_FILE:-<none>}', assets=$ASSETS_NONEMPTY)"
  fi
else
  bad "Contents/Resources missing under $APP"
fi

# 6) hdiutil verify 校验 dmg
if [ -n "$DMG" ] && [ -f "$DMG" ]; then
  section "hdiutil verify ($DMG)"
  if hdiutil verify "$DMG"; then
    ok "hdiutil verify passed for .dmg"
  else
    bad "hdiutil verify failed for .dmg"
  fi
else
  bad "skip hdiutil verify: no .dmg"
fi

section "Summary: PASS=$PASS FAIL=$FAIL"
if [ "$FAIL" -ne 0 ]; then
  echo "::error::mac-verify failed with $FAIL check(s)"
  exit 1
fi
echo "ALL MAC ARTIFACT CHECKS PASSED"
