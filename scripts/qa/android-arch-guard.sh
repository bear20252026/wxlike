#!/usr/bin/env bash
# =============================================================================
# scripts/qa/android-arch-guard.sh
#
# C-1..C-4 Android 架构守卫（可复跑、只读、不做任何 git 写操作）。
#
# 用法：
#   bash scripts/qa/android-arch-guard.sh
#
# 退出码：
#   0 = 五条检查全部通过；1 = 至少一条违规（每条违规打印 file:line）；2 = 环境/路径错误。
#
# 检查项：
#   1. apps/mobile-android/**/ui/** 内 `^import uniffi` 计数必须为 0（FFI 类型不得进入 ui 树）。
#   2. ui/v2/pages/ 下单个 .kt 文件 ≤ 600 行（一屏一文件，超限需拆分）。
#   3. WxNav.kt 内不允许出现裸 `navigate("` 字面量路由（路由唯一入口 = WxDestination）。
#   4. WxIcons.kt 之外不得再出现 public（含默认可见性）级别的图标集合导出；
#      WxIconsV4 / WxBrandIcons 必须降为 internal。
#   5. app/build.gradle.kts 的 versionName 必须仍是 0.5.2（版本号冻结，不许顺手改）。
#
# 本脚本只依赖 bash + grep + find + wc，可在本地与 ubuntu CI 复跑。
# =============================================================================

set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
cd "$ROOT" || { echo "FATAL: 无法进入仓库根 $ROOT" >&2; exit 2; }

ANDROID_UI="apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui"
PAGES_DIR="${ANDROID_UI}/v2/pages"
WXNAV="${ANDROID_UI}/v2/WxNav.kt"
WXICONS="${ANDROID_UI}/v2/components/WxIcons.kt"
BUILD_GRADLE="apps/mobile-android/app/build.gradle.kts"
MAX_PAGE_LINES=600
# 版本号冻结标记：随正式发版同步更新（0.5.2 → 0.6.0，见 PR「release(android): 0.6.0 安装包」）。
# 目的是拦住「顺手改版本号」的顺带提交，不是禁止发版；发版时此常量与
# scripts/release/platforms.json 的 android.version 必须一起改。
EXPECTED_VERSION="0.6.1"

errors=0

fail() {
    # 统一打印 file:line 形式，便于 CI 定位。
    echo "[FAIL] $*" >&2
    errors=$((errors + 1))
}

ok() {
    echo "[PASS] $*"
}

echo "== Android 架构守卫（C-1..C-4）root=$ROOT =="

# ---- 检查 1：ui 树禁止 import uniffi ---------------------------------------
echo "-- 1. ui/** 内 ^import uniffi 必须为 0"
if [ ! -d "$ANDROID_UI" ]; then
    fail "UI 目录不存在: $ANDROID_UI"
else
    uniffi_hits="$(grep -rnE '^import uniffi' "$ANDROID_UI" || true)"
    if [ -n "$uniffi_hits" ]; then
        printf '%s\n' "$uniffi_hits" >&2
        fail "ui 树仍存在 import uniffi（FFI 类型不得进入 ui/，请改走 domain 模型 + data 层 mapper）"
    else
        ok "ui/** 无 import uniffi"
    fi
fi

# ---- 检查 2：ui/v2/pages 单文件 ≤ 600 行 -----------------------------------
echo "-- 2. ui/v2/pages/** 单个 .kt 文件 ≤ ${MAX_PAGE_LINES} 行"
page_violations=0
if [ -d "$PAGES_DIR" ]; then
    while IFS= read -r f; do
        [ -z "$f" ] && continue
        lines="$(wc -l < "$f" | tr -d '[:space:]')"
        if [ "$lines" -gt "$MAX_PAGE_LINES" ]; then
            fail "${f}:${lines}: 文件 ${lines} 行，超过 ${MAX_PAGE_LINES} 行上限，请按一页一文件拆分"
            page_violations=$((page_violations + 1))
        fi
    done < <(find "$PAGES_DIR" -type f -name '*.kt' | sort)
    if [ "$page_violations" -eq 0 ]; then
        ok "ui/v2/pages 下所有 .kt 文件均 ≤ ${MAX_PAGE_LINES} 行"
    fi
else
    fail "pages 目录不存在: $PAGES_DIR"
fi

# ---- 检查 3：WxNav.kt 禁止裸 navigate(" 字面量 ------------------------------
echo "-- 3. WxNav.kt 禁止裸 navigate(\" 字面量路由"
if [ ! -f "$WXNAV" ]; then
    fail "WxNav.kt 不存在: $WXNAV"
else
    nav_hits=0
    while IFS= read -r line; do
        [ -z "$line" ] && continue
        fail "${WXNAV}:${line}"
        nav_hits=$((nav_hits + 1))
    done < <(grep -nE 'navigate[[:space:]]*\([[:space:]]*"' "$WXNAV" || true)
    if [ "$nav_hits" -eq 0 ]; then
        ok "WxNav.kt 无裸 navigate(\" 字面量路由（路由唯一入口 = WxDestination）"
    fi
fi

# ---- 检查 4：WxIcons 之外不得有 public 图标集合导出 --------------------------
echo "-- 4. WxIcons.kt 之外不得出现 public 级图标集合导出"
icon_violations=0
if [ ! -f "$WXICONS" ]; then
    fail "WxIcons.kt 不存在: $WXICONS"
else
    while IFS= read -r f; do
        [ -z "$f" ] && continue
        # WxIcons.kt 是唯一允许的 public 图标门面，跳过。
        if [ "$f" -ef "$WXICONS" ]; then
            continue
        fi
        # 命中：行首可选空白 + 可选 public + object/class + 名字含 Icon。
        # 无修饰符（默认 public）与显式 public 都算违规；internal/private 不匹配。
        while IFS= read -r line; do
            [ -z "$line" ] && continue
            fail "${f}:${line}（WxIcons 之外不得导出 public 图标集合；请降为 internal 或收敛进 WxIcons）"
            icon_violations=$((icon_violations + 1))
        done < <(grep -nE '^[[:space:]]*(public[[:space:]]+)?(object|class)[[:space:]]+[A-Za-z0-9_]*Icon[A-Za-z0-9_]*' "$f" || true)
    done < <(find "$ANDROID_UI" -type f -name '*.kt' | sort)
    if [ "$icon_violations" -eq 0 ]; then
        ok "除 WxIcons.kt 外无 public 级图标集合导出（WxIconsV4/WxBrandIcons 已 internal）"
    fi
fi

# ---- 检查 5：versionName 冻结为 0.5.2 ---------------------------------------
echo "-- 5. versionName 必须仍是 ${EXPECTED_VERSION}"
if [ ! -f "$BUILD_GRADLE" ]; then
    fail "构建文件不存在: $BUILD_GRADLE"
else
    # 同时兼容 Kotlin DSL（versionName = "0.5.2"）与 Groovy DSL（versionName "0.5.2"）。
    if grep -qE "versionName[[:space:]]*=[[:space:]]*[\"']${EXPECTED_VERSION}[\"']" "$BUILD_GRADLE" \
       || grep -qE "versionName[[:space:]]+[\"']${EXPECTED_VERSION}[\"']" "$BUILD_GRADLE"; then
        ok "versionName = ${EXPECTED_VERSION}"
    else
        actual="$(grep -nE 'versionName' "$BUILD_GRADLE" | head -n 1 || true)"
        fail "${BUILD_GRADLE}: versionName 不是 ${EXPECTED_VERSION}（实际：${actual:-未找到}）；版本号冻结，禁止顺手修改"
    fi
fi

# ---- 汇总 -------------------------------------------------------------------
if [ "$errors" -ne 0 ]; then
    echo "RESULT: FAIL —— ${errors} 条架构守卫违规" >&2
    exit 1
fi
echo "RESULT: PASS —— 5 条架构守卫全部通过"
exit 0
