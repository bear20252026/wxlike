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
#   5. 前端随包发布：松散资源（html+assets/）或 Tauri v2 默认的二进制嵌入标记 + icon.icns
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

# 5) 前端资源随包发布校验。
#    Tauri v2 在 macOS 上默认把 frontendDist 嵌入主二进制（运行时经 tauri:// 自定义协议提供），
#    Contents/Resources 通常只放 icon.icns；因此兼容两种布局：
#      (a) 松散资源：Contents/Resources 下存在 html + 非空 assets/；
#      (b) 嵌入布局（Tauri v2 默认）：Contents/Resources/icon.icns 存在，且主二进制内含入口 HTML
#          与 Tauri 注入的桥 CSP（ipc.localhost）标记，证明打包的不是空壳。
if [ -n "$APP" ] && [ -d "$APP/Contents/Resources" ]; then
  RES="$APP/Contents/Resources"
  ICON="$RES/icon.icns"
  ICON_OK=0
  if [ -f "$ICON" ] && [ -s "$ICON" ]; then ICON_OK=1; fi

  LOOSE_HTML="$(find "$RES" -maxdepth 3 -type f \( -name 'index.html' -o -name 'win.html' \) 2>/dev/null | head -n1 || true)"
  LOOSE_ASSETS="$(find "$RES" -maxdepth 3 -type d -name assets 2>/dev/null | head -n1 || true)"
  LOOSE_ASSETS_NONEMPTY=0
  if [ -n "$LOOSE_ASSETS" ] && [ -n "$(find "$LOOSE_ASSETS" -type f 2>/dev/null | head -n1)" ]; then
    LOOSE_ASSETS_NONEMPTY=1
  fi

  EMBED_OK=0
  EMBED_WHY=""
  if [ -n "$BIN" ] && [ -f "$BIN" ]; then
    HAS_ENTRY=0; HAS_BRIDGE=0
    if grep -a -q -E 'win\.html|index\.html' "$BIN" 2>/dev/null; then HAS_ENTRY=1; fi
    if grep -a -q 'ipc\.localhost' "$BIN" 2>/dev/null; then HAS_BRIDGE=1; fi
    if [ "$HAS_ENTRY" -eq 1 ] && [ "$HAS_BRIDGE" -eq 1 ]; then
      EMBED_OK=1
      EMBED_WHY="entry HTML + ipc.localhost CSP embedded in main binary"
    fi
  fi

  if [ -n "$LOOSE_HTML" ] && [ "$LOOSE_ASSETS_NONEMPTY" -eq 1 ]; then
    ok "loose frontend resources present in Contents/Resources (html + assets/)"
    echo "    html: $LOOSE_HTML"
    echo "    assets: $LOOSE_ASSETS"
    find "$RES" -maxdepth 2 -type f 2>/dev/null | head -n 20 | sed 's/^/    /'
  elif [ "$ICON_OK" -eq 1 ] && [ "$EMBED_OK" -eq 1 ]; then
    ok "frontend embedded in main binary (Tauri v2 layout); Contents/Resources/icon.icns present"
    echo "    icon: $ICON ($(stat -f%z "$ICON" 2>/dev/null || echo 0) bytes)"
    echo "    embedded markers: $EMBED_WHY"
    echo "    Contents/Resources listing:"
    ls -la "$RES" | sed 's/^/      /'
  else
    bad "frontend not found: loose(html='${LOOSE_HTML:-<none>}',assets=$LOOSE_ASSETS_NONEMPTY) icon.icns=$ICON_OK embedded=$EMBED_OK"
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
