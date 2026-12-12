#!/usr/bin/env bash
# =============================================================================
# scripts/qa/verify-all.sh
#
# 可复跑的本地验证汇总（只读验证，不改业务代码、不做任何 git 写操作、不连生产）。
#
# 用法：
#   bash scripts/qa/verify-all.sh              # 全量跑一遍，日志写临时目录
#   QA_LOG_DIR=/path/to/logs bash scripts/qa/verify-all.sh   # 持久化日志目录
#   bash scripts/qa/verify-all.sh --help
#
# 设计口径（与 docs/full-platform-delivery/completion-matrix-2026-12-12.md 一致）：
#   - PASS  : 该步真实命令退出码 0（输出由命令本身产生，不是 echo 出来的）。
#   - FAIL  : 命令真实执行但退出码非 0（构建/类型/测试失败等）；失败输出完整保留在
#             日志并直接回显，不吞输出。FAIL 会让脚本退出码为 1。
#   - SKIP  : 前置条件不满足（缺 cargo/node/python、生成绑定缺失等），属于 NOT_RUN，
#             不是代码失败，也不是假绿；SKIP 不改变脚本退出码。
#   - 静态盘点（WxMock 计数、wx 引用、wrapper、jniLibs 等）是“测量”而非门禁：
#             只读命令本身成功即 PASS，测量值与已知缺口（如 wrapper 缺失）原样打印，
#             缺口是否关闭以完成矩阵为准，脚本不把“已知未建”伪装成 FAIL 或 PASS。
#
# 退出码：0 = 无 FAIL（允许 SKIP/测量缺口）；1 = 存在 FAIL；2 = 用法错误。
#
# 本脚本只调用仓库既有工具：cargo、node、npm、python3、git（只读子命令）、grep/find。
# 不执行 git add/commit/push/checkout/reset/stash，不 curl/ssh 任何主机。
# =============================================================================

set -u

usage() {
  sed -n '2,24p' "$0"
}

case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  "") ;;
  *) echo "未知参数: $1" >&2; usage >&2; exit 2 ;;
esac

# ---- 仓库根定位（脚本位于 <root>/scripts/qa/） -----------------------------
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd)"
cd "$ROOT" || { echo "FATAL: 无法进入仓库根 $ROOT" >&2; exit 2; }

# ---- 日志目录 ---------------------------------------------------------------
if [ -n "${QA_LOG_DIR:-}" ]; then
  LOG_DIR="$QA_LOG_DIR"
  mkdir -p "$LOG_DIR" || { echo "FATAL: 无法创建 QA_LOG_DIR=$LOG_DIR" >&2; exit 2; }
else
  LOG_DIR="$(mktemp -d /tmp/wxlike-qa-XXXXXX)"
fi
SUMMARY_FILE="$LOG_DIR/summary.txt"
: > "$SUMMARY_FILE"

# ---- 工具链 PATH（cargo 常见安装位置；不修改任何 shell 配置） ----------------
if [ -d "$HOME/.cargo/bin" ]; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi

# ---- 计数器与汇总 -----------------------------------------------------------
PASS_COUNT=0; FAIL_COUNT=0; SKIP_COUNT=0
SUMMARY_LINES=()

record() { # status id title rc command log
  local status="$1" id="$2" title="$3" rc="$4" cmd="$5" log="$6"
  SUMMARY_LINES+=("[$status] $id | rc=$rc | $title | cmd: $cmd | log: $log")
  echo "[$status] $id — $title (rc=$rc)" | tee -a "$SUMMARY_FILE"
}

# run_fn <id> <title> <function-name> [原始命令说明]
# 执行一个函数体（函数内是真实命令），输出同时回显并写入日志。
run_fn() {
  local id="$1" title="$2" fn="$3" cmd="${4:-$fn}"
  local log="$LOG_DIR/${id}.log"
  if ! declare -F "$fn" >/dev/null 2>&1; then
    echo "FATAL: 步骤函数不存在: $fn" >&2
    exit 2
  fi
  echo
  echo "================================================================"
  echo "== [$id] $title"
  echo "== 原始命令: $cmd"
  echo "== 日志文件: $log"
  echo "================================================================"
  local rc=0
  "$fn" 2>&1 | tee "$log"
  rc="${PIPESTATUS[0]}"
  if [ "$rc" -eq 0 ]; then
    PASS_COUNT=$((PASS_COUNT + 1))
    record PASS "$id" "$title" "$rc" "$cmd" "$log"
  elif [ "$rc" -eq 3 ]; then
    # verify-bindings.mjs 用 3 表示前置不满足（NOT_RUN），映射为 SKIP。
    SKIP_COUNT=$((SKIP_COUNT + 1))
    record SKIP "$id" "$title" "$rc" "$cmd" "$log"
  else
    FAIL_COUNT=$((FAIL_COUNT + 1))
    record FAIL "$id" "$title" "$rc" "$cmd" "$log"
  fi
  return "$rc"
}

skip_step() { # id title reason
  local id="$1" title="$2" reason="$3"
  local log="$LOG_DIR/${id}.log"
  echo
  echo "================================================================"
  echo "== [$id] $title"
  echo "== [SKIP] $reason"
  echo "================================================================"
  echo "[SKIP] $reason" > "$log"
  SKIP_COUNT=$((SKIP_COUNT + 1))
  record SKIP "$id" "$title" "SKIP" "（未执行：$reason）" "$log"
}

# ---- 前置探测 ---------------------------------------------------------------
HAVE_CARGO=0; HAVE_NODE=0; HAVE_PYTHON=0; HAVE_DESKTOP_TSC=0
command -v cargo >/dev/null 2>&1 && HAVE_CARGO=1
command -v node  >/dev/null 2>&1 && HAVE_NODE=1
command -v python3 >/dev/null 2>&1 && HAVE_PYTHON=1
[ -x "apps/desktop-web/node_modules/.bin/tsc" ] && HAVE_DESKTOP_TSC=1

# =============================================================================
# 步骤函数（每个函数只做只读验证；命令输出即证据）
# =============================================================================

step_env() {
  echo "date(UTC): $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "host: $(uname -s -r -m 2>/dev/null || echo unknown)"
  echo "repo root: $ROOT"
  echo "HEAD: $(git rev-parse HEAD 2>/dev/null || echo 'git unavailable')"
  echo "branch: $(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo unknown)"
  echo "node: $(node --version 2>/dev/null || echo MISSING)"
  echo "npm:  $(npm --version 2>/dev/null || echo MISSING)"
  echo "python3: $(python3 --version 2>&1 || echo MISSING)"
  echo "cargo: $(cargo --version 2>/dev/null || echo MISSING)"
  echo "desktop-web tsc: $([ "$HAVE_DESKTOP_TSC" -eq 1 ] && echo present || echo MISSING)"
}

step_git_snapshot() {
  echo "## git rev-parse HEAD / branch"
  git rev-parse HEAD
  git rev-parse --abbrev-ref HEAD
  git log -1 --oneline
  echo
  echo "## git status --short（只读；本脚本不做任何暂存/提交）"
  git status --short
  echo
  echo "## git diff --stat（工作区未提交改动）"
  git diff --stat
  echo
  echo "## git diff --cached --stat（暂存区；预期为空，仅快照）"
  git diff --cached --stat
}

step_rust_build() {
  # 任务指定：cargo build -p wxlike-ffi
  cargo build -p wxlike-ffi
}

step_rust_test() {
  # 相关 crate 测试（ffi 含 core_handle/event_sink/round2_gaps 集成测试）。
  cargo test -p wxlike-ffi
}

step_bindings_selftest() {
  # 内置合成夹具自测，不碰 cargo（verify-bindings.mjs --self-test）。
  node scripts/mobile/verify-bindings.mjs --self-test
}

step_bindings_exports() {
  # 普查真实生成绑定中的 Round2 关键导出；需要 kotlin+swift 生成产物。
  node scripts/mobile/verify-bindings.mjs --check-exports
}

step_bindings_static() {
  # 绑定已生成时的静态交叉校验（--skip-build，避免重复构建）。
  node scripts/mobile/verify-bindings.mjs --skip-build
}

step_desktop_typecheck() {
  # 直接调用本地 tsc，避免 npm pretypecheck 钩子重写 apps/desktop-web/src/generated
  # （该文件未被 git 跟踪）；等价于 npm run typecheck 的编译器检查。
  apps/desktop-web/node_modules/.bin/tsc --noEmit -p apps/desktop-web/tsconfig.json
}

step_desktop_test() {
  # apps/desktop-web: vitest run（package.json scripts.test）。
  npm run test --prefix apps/desktop-web
}

step_desktop_lint() {
  # apps/desktop-web: eslint . --max-warnings 0（package.json scripts.lint）。
  npm run lint --prefix apps/desktop-web
}

step_ci_tests() {
  # 优先 pytest（任务指定）；本机未装 pytest 时回退 ci/jobs/README.md:215 记载的
  # 仓库既有 unittest 入口。两者都是真实测试运行，不跳过。
  if python3 -m pytest --version >/dev/null 2>&1; then
    echo "使用 pytest: $(python3 -m pytest --version 2>&1)"
    python3 -m pytest ci/jobs/tests -q
  else
    echo "pytest 不可用（python3 -m pytest 无模块）；回退仓库既有入口："
    echo "python3 -m unittest discover -s ci/jobs/tests -p 'test_*.py'"
    python3 -m unittest discover -s ci/jobs/tests -p 'test_*.py'
  fi
}

# ---- Android 静态盘点（只读测量；命令本身成功即 PASS，缺口原样打印） --------

step_android_wxmock() {
  local f="apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/data/WxMock.kt"
  echo "文件: $f"
  if [ ! -f "$f" ]; then echo "ABSENT: WxMock.kt 不存在"; return 0; fi
  local n
  n="$(grep -cE '^val wx[A-Z]' "$f" || true)"
  echo "顶层演示 val（^val wx[A-Z]，即演示数据列表声明）数量: $n"
  echo "声明清单:"
  grep -oE '^val wx[A-Z][A-Za-z0-9_]*' "$f" | sed 's/^/  /'
  echo "说明: 该计数是测量值，不是门禁期望值；演示数据是否被真实链路替换见完成矩阵 A 域。"
}

step_android_wxrefs() {
  local d="apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages"
  echo "扫描目录: $d"
  if [ ! -d "$d" ]; then echo "ABSENT: 目录不存在"; return 0; fi
  local total
  total="$(grep -rEo 'wx[A-Z][A-Za-z0-9_]*' "$d" 2>/dev/null | wc -l | tr -d ' ')"
  echo "wx[A-Z] 标识符出现总次数（含演示数据引用）: $total"
  echo "Top 15 标识符:"
  grep -rEo 'wx[A-Z][A-Za-z0-9_]*' "$d" 2>/dev/null | sed 's/^.*://' \
    | sort | uniq -c | sort -rn | head -15 | sed 's/^/  /'
}

step_android_pagesd() {
  local f="apps/mobile-android/app/src/main/java/com/wxlike/mobile/ui/v2/pages/PagesD.kt"
  echo "文件: $f"
  if [ ! -f "$f" ]; then echo "ABSENT: PagesD.kt 不存在"; return 0; fi
  local s n
  for s in REAL PARTIAL DEMO; do
    n="$(grep -oE "RouteStatus\(WxPage\.[A-Z_]+, \"$s\"" "$f" | wc -l | tr -d ' ')"
    echo "PagesD 状态表 RouteStatus $s 行数: $n"
  done
  echo "说明: 状态表为源码内自报分类；REAL 仍需构建+端到端证据，见完成矩阵 A 域。"
}

step_android_wrapper() {
  local a="apps/mobile-android"
  echo "检查 Gradle wrapper（G2 缺口测量；ABSENT 不改变脚本退出码）:"
  local p
  for p in gradlew gradlew.bat gradle/wrapper/gradle-wrapper.jar gradle/wrapper/gradle-wrapper.properties; do
    if [ -e "$a/$p" ]; then echo "  PRESENT $p"; else echo "  ABSENT  $p"; fi
  done
}

step_android_jnilibs() {
  local d="apps/mobile-android/app/src/main/jniLibs"
  echo "jniLibs 目录: $d"
  local n
  n="$(find "$d" -name '*.so' 2>/dev/null | wc -l | tr -d ' ')"
  echo "*.so 数量: $n"
  echo "目录内现有文件:"
  find "$d" -type f 2>/dev/null | sed 's/^/  /'
}

step_android_tests() {
  local d="apps/mobile-android/app/src/test"
  echo "Android 单元测试源码目录: $d"
  if [ -d "$d" ]; then
    find "$d" -type f 2>/dev/null | sort | sed 's/^/  /'
    echo "注意: 本机无 Gradle wrapper/Android SDK，这些测试未在本脚本编译运行（见 G1/G2/G4）。"
  else
    echo "ABSENT: 无 src/test 目录"
  fi
}

step_ios_presence() {
  echo "iOS 壳静态盘点（G3/G4 测量；本机为 Linux，不做 xcodebuild）:"
  echo "  *.xcodeproj 数量: $(find apps/mobile-ios -maxdepth 2 -name '*.xcodeproj' 2>/dev/null | wc -l | tr -d ' ')"
  echo "  Package.swift 数量: $(find apps/mobile-ios -maxdepth 2 -name 'Package.swift' 2>/dev/null | wc -l | tr -d ' ')"
  echo "  *Tests*.swift 数量: $(find apps/mobile-ios -name '*Tests*.swift' 2>/dev/null | wc -l | tr -d ' ')"
  echo "  xcframework 数量: $(find apps/mobile-ios -maxdepth 3 -name '*.xcframework' 2>/dev/null | wc -l | tr -d ' ')"
}

# =============================================================================
# 执行顺序（一条命令串起；每步独立记录，失败不中断后续步骤）
# =============================================================================

echo "############################################################################"
echo "# wxlike 全平台可复跑验证  $(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "# ROOT=$ROOT"
echo "# LOG_DIR=$LOG_DIR"
echo "############################################################################"

run_fn S00 "环境与版本快照" step_env "env / node --version / python3 --version / cargo --version"
run_fn S01 "git 状态与 diff 快照（只读）" step_git_snapshot "git rev-parse/status/diff"

if [ "$HAVE_CARGO" -eq 1 ]; then
  run_fn S10 "Rust: cargo build -p wxlike-ffi" step_rust_build "cargo build -p wxlike-ffi"
  RUST_BUILD_RC=$?
  if [ "$RUST_BUILD_RC" -eq 0 ]; then
    run_fn S11 "Rust: cargo test -p wxlike-ffi" step_rust_test "cargo test -p wxlike-ffi"
  else
    skip_step S11 "cargo build 未通过（rc=$RUST_BUILD_RC），跳过 cargo test；构建失败见 S10 日志"
  fi
else
  skip_step S10 "未找到 cargo（可 export PATH=\"\$HOME/.cargo/bin:\$PATH\"）"
  skip_step S11 "cargo 缺失，跳过"
fi

if [ "$HAVE_NODE" -eq 1 ]; then
  run_fn S20 "绑定校验: --self-test" step_bindings_selftest "node scripts/mobile/verify-bindings.mjs --self-test"
  if [ -d "crates/ffi/generated/kotlin" ] && [ -f "crates/ffi/generated/swift/wxlike_ffi.swift" ]; then
    run_fn S21 "绑定校验: --check-exports" step_bindings_exports "node scripts/mobile/verify-bindings.mjs --check-exports"
    run_fn S22 "绑定校验: --skip-build 静态交叉核对" step_bindings_static "node scripts/mobile/verify-bindings.mjs --skip-build"
  else
    skip_step S21 "生成绑定不完整（缺 crates/ffi/generated/kotlin 或 swift 产物）；先运行 bash crates/ffi/regenerate.sh debug"
    skip_step S22 "生成绑定不完整（同上）；先运行 bash crates/ffi/regenerate.sh debug"
  fi
else
  skip_step S20 "未找到 node"
  skip_step S21 "未找到 node"
  skip_step S22 "未找到 node"
fi

if [ "$HAVE_NODE" -eq 1 ] && [ "$HAVE_DESKTOP_TSC" -eq 1 ]; then
  run_fn S30 "desktop-web: TypeScript 类型检查" step_desktop_typecheck "apps/desktop-web/node_modules/.bin/tsc --noEmit -p apps/desktop-web/tsconfig.json"
else
  skip_step S30 "缺 node 或 apps/desktop-web/node_modules/.bin/tsc（node_modules 未就绪）"
fi
if [ "$HAVE_NODE" -eq 1 ] && [ -d "apps/desktop-web/node_modules" ]; then
  run_fn S31 "desktop-web: vitest run" step_desktop_test "npm run test --prefix apps/desktop-web"
  run_fn S32 "desktop-web: eslint --max-warnings 0" step_desktop_lint "npm run lint --prefix apps/desktop-web"
else
  skip_step S31 "缺 node 或 apps/desktop-web/node_modules"
  skip_step S32 "缺 node 或 apps/desktop-web/node_modules"
fi

if [ "$HAVE_PYTHON" -eq 1 ]; then
  run_fn S40 "CI 作业测试（pytest 或 unittest 回退）" step_ci_tests "python3 -m pytest ci/jobs/tests -q（或 python3 -m unittest discover -s ci/jobs/tests）"
else
  skip_step S40 "未找到 python3"
fi

# Android / iOS 静态盘点（只读测量，始终执行；不依赖 SDK）
run_fn S50 "Android 静态: WxMock.kt 顶层演示 val 计数" step_android_wxmock "grep -cE '^val wx[A-Z]' WxMock.kt"
run_fn S51 "Android 静态: ui/v2/pages 内 wx[A-Z] 引用计数" step_android_wxrefs "grep -rEo 'wx[A-Z][A-Za-z0-9_]*' .../ui/v2/pages"
run_fn S52 "Android 静态: PagesD.kt RouteStatus 计数" step_android_pagesd "grep -oE 'RouteStatus\\(WxPage\\.[A-Z_]+, \"(REAL|PARTIAL|DEMO)\"' PagesD.kt"
run_fn S53 "Android 静态: Gradle wrapper 是否存在" step_android_wrapper "test -e gradlew / gradle-wrapper.jar"
run_fn S54 "Android 静态: jniLibs .so 计数" step_android_jnilibs "find jniLibs -name '*.so'"
run_fn S55 "Android 静态: src/test 测试文件清单" step_android_tests "find apps/mobile-android/app/src/test -type f"
run_fn S56 "iOS 静态: 工程/测试/xcframework 盘点" step_ios_presence "find apps/mobile-ios ..."

# =============================================================================
# 汇总（可粘贴结论）
# =============================================================================
echo
echo "############################################################################"
echo "# 汇总结论  $(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "# PASS=$PASS_COUNT  FAIL=$FAIL_COUNT  SKIP=$SKIP_COUNT"
echo "# 日志目录: $LOG_DIR"
echo "############################################################################"
for line in "${SUMMARY_LINES[@]}"; do echo "$line"; done

{
  echo "wxlike QA verify-all summary"
  echo "time_utc=$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "head=$(git rev-parse HEAD 2>/dev/null || echo unknown)"
  echo "branch=$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo unknown)"
  echo "PASS=$PASS_COUNT FAIL=$FAIL_COUNT SKIP=$SKIP_COUNT"
  echo "log_dir=$LOG_DIR"
  echo "---"
  for line in "${SUMMARY_LINES[@]}"; do echo "$line"; done
} >> "$SUMMARY_FILE"

if [ "$FAIL_COUNT" -gt 0 ]; then
  echo
  echo "结论: 存在 $FAIL_COUNT 个 FAIL（真实失败，见对应日志）；SKIP 为前置缺失，不计失败。"
  exit 1
fi
echo
echo "结论: 无 FAIL（PASS=$PASS_COUNT，SKIP=$SKIP_COUNT）。SKIP/测量缺口不代表功能完成，"
echo "完成状态以 docs/full-platform-delivery/completion-matrix-2026-12-12.md 为准。"
exit 0
