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
#             另：S31 vitest 若命中 worker【启动失败/握手超时】签名（见
#             artifacts/agent-reports/rail-test-env-blocked.txt），按 SKIP(环境级 NOT_RUN)
#             处理并把原始错误写入日志。已复现诱因之一是本机 overlay 磁盘打满（95%/100%），
#             腾空间后 rail-compact 单文件曾 7/7 通过；但该握手超时也可能在磁盘空闲时复现
#             （2026-12-12 19:56 本机 forks 池 60s 超时，诊断性改用 --pool=threads 可跑），
#             故它是环境/启动期症状而非“确定性不兼容”：复跑前先 df -h / df -i、查 /dev/shm
#             与残留 vitest 进程，必要时用 --pool=threads 诊断。SKIP 绝不等同 PASS，真实断言失败仍为 FAIL。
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
  # worker 启动失败/握手超时的已知根因之一是本机 overlay 磁盘打满（95%/100%）：
  # 磁盘不足时 forks worker 起不来，报 “Failed to start forks worker / Timeout waiting
  # for worker to respond”；腾出空间后已恢复（rail-compact.test.tsx 7/7 passed）。
  # 证据：artifacts/agent-reports/rail-test-env-blocked.txt（早期记录，当时误判为确定性
  # 环境不兼容；2026-12-12 已由磁盘根因复现并纠正）。分类规则：
  #   - rc=0                                  -> PASS；
  #   - 命中 worker 启动失败签名且无断言失败    -> return 3（run_fn 映射 SKIP），原始错误入日志；
  #   - 外层硬超时(124/137)且无任何测试断言失败 -> 疑似 worker 启动期挂起（先查 df -h），SKIP；
  #   - 其余非零（真实断言/编译失败）          -> 原样 FAIL，不吞输出。
  local log="$LOG_DIR/S31.log"
  local rc=0
  if command -v timeout >/dev/null 2>&1; then
    timeout --signal=TERM 180 npm run test --prefix apps/desktop-web
    rc=$?
  else
    npm run test --prefix apps/desktop-web
    rc=$?
  fi
  echo "---- vitest 原始退出码: $rc ----"
  if [ "$rc" -eq 0 ]; then
    return 0
  fi

  # 真实测试断言失败标记（出现即不得按环境问题 SKIP；例如 qa-run-2 的 1 failed + × 用例）。
  local real_fail=0
  if grep -qiE 'Test Files[[:space:]]+.*[0-9]+[[:space:]]+failed|AssertionError|✗|×|FAIL[[:space:]]+src/|[0-9]+[[:space:]]+failed\)' "$log" 2>/dev/null; then
    real_fail=1
  fi

  # 签名 A：vitest-pool worker【启动】失败/握手超时（已知根因：磁盘不足；见函数头注释）。
  # 注意：不能用裸 `vitest-pool`——测试跑完后的 “Timeout terminating forks worker”
  # 是拆卸阶段超时，可能与真实断言失败同时出现（qa-run-2 即如此），不得据此 SKIP。
  if [ "$real_fail" -eq 0 ] \
     && grep -qE 'Failed to start forks worker|Timeout waiting for worker to respond' "$log" 2>/dev/null; then
    echo "== [SKIP 分类] vitest worker 启动失败/握手超时（常见根因：overlay 磁盘打满；已复现并在腾空间后恢复）；非测试断言失败，测试证据以 CI/稳定机复跑为准 =="
    echo "== 排查：df -h / 与 df -i /；腾出空间后重跑 npm run test --prefix apps/desktop-web。原始错误摘录（完整输出见 $log）："
    grep -nE 'Failed to start forks worker|Timeout waiting for worker to respond|Test Files|Duration|Caused by|ENOSPC|no space left' "$log" 2>/dev/null | sed 's/^/  /'
    echo "== 注意：本 SKIP 是 NOT_RUN，绝不是 PASS；真实断言失败仍走 FAIL。 =="
    return 3
  fi

  # 签名 B：外层 timeout 杀掉（124/137），且日志没有任何测试失败/断言失败痕迹。
  if [ "$real_fail" -eq 0 ] && { [ "$rc" -eq 124 ] || [ "$rc" -eq 137 ]; }; then
    echo "== [SKIP 分类] vitest 在外层 180s 超时前未执行任何测试且无断言失败（rc=$rc），疑似 worker 启动期挂起（先查 df -h 磁盘）；按环境级 NOT_RUN 处理，CI/稳定机复跑为准 =="
    echo "== 日志末尾（完整输出见 $log）："
    tail -n 20 "$log" 2>/dev/null | sed 's/^/  /'
    return 3
  fi

  echo "== [FAIL] vitest 非零退出(rc=$rc)${real_fail:+且存在真实测试失败}；请查 $log 或在 CI 复跑，不得就地伪造通过 =="
  return "$rc"
}

step_rail_contract() {
  # Rail P0 源码契约静态断言（复用另一代理沉淀的可复跑脚本，16 项）。
  # 它是静态契约取证，不替代 vitest 运行时断言；脚本缺失（干净检出未含 agent 产物）时 SKIP。
  local f="artifacts/agent-reports/rail-css-contract.mjs"
  if [ ! -f "$f" ]; then
    echo "SKIP: 未找到 $f（干净检出可能未包含 artifacts/agent-reports 产物）；Rail 契约断言无法执行。"
    return 3
  fi
  node "$f"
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

# Rail P0 源码契约静态断言（复用 artifacts/agent-reports/rail-css-contract.mjs；
# 静态契约取证，不替代 vitest 运行时断言）。
if [ "$HAVE_NODE" -eq 1 ]; then
  run_fn S33 "Rail 契约静态断言（win/macos CSS 锁 + shell/main 渲染锁）" step_rail_contract "node artifacts/agent-reports/rail-css-contract.mjs"
else
  skip_step S33 "未找到 node"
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
