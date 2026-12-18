#!/usr/bin/env bash
#
# enforce-admins.sh —— 恢复/关闭 main 分支保护的 enforce_admins 开关（默认 dry-run）。
#
# 背景与官方语法见：
#   docs/ops/branch-protection-enforce-admins-recovery.md
#
# 官方端点（REST API 2022-11-28，访问日期 2026-12-18）：
#   启用: POST   /repos/{owner}/{repo}/branches/{branch}/protection/enforce_admins
#   停用: DELETE /repos/{owner}/{repo}/branches/{branch}/protection/enforce_admins
#   注意：enforce_admins 子资源用 POST/DELETE；PUT 用于整个 protection 更新。
#
# 安全约定：
#   - 默认只打印将要执行的 gh api 命令，不发写请求（dry-run）。
#   - 只有显式加 --execute 才真正调用 GitHub API。
#   - status 动作只读，始终执行。
#
# 用法：
#   bash scripts/gh-branch-protection/enforce-admins.sh status
#   bash scripts/gh-branch-protection/enforce-admins.sh enable            # dry-run
#   bash scripts/gh-branch-protection/enforce-admins.sh enable --execute  # 真正执行
#   bash scripts/gh-branch-protection/enforce-admins.sh disable           # dry-run
#   bash scripts/gh-branch-protection/enforce-admins.sh disable --execute # 真正执行
#
# 可选环境变量：OWNER / REPO / BRANCH（默认 bear20252026 / wxlike / main）。
# 依赖：gh CLI 已登录且对该仓库有 admin 权限（写操作时）。

set -euo pipefail

OWNER="${OWNER:-bear20252026}"
REPO="${REPO:-wxlike}"
BRANCH="${BRANCH:-main}"
BASE="repos/${OWNER}/${REPO}/branches/${BRANCH}/protection"

ACTION="${1:-status}"
EXECUTE=0
shift || true
for arg in "$@"; do
  case "$arg" in
    --execute) EXECUTE=1 ;;
    -h|--help)
      sed -n '2,30p' "$0"
      exit 0
      ;;
    *)
      echo "未知参数: $arg（支持 --execute）" >&2
      exit 2
      ;;
  esac
done

usage() {
  grep -E '^#( |$)' "$0" | sed 's/^# \{0,1\}//'
}

require_gh() {
  if ! command -v gh >/dev/null 2>&1; then
    echo "ERROR: 未找到 gh CLI，请先安装并 gh auth login。" >&2
    exit 127
  fi
}

show_status() {
  echo "==> GET ${BASE}"
  gh api "${BASE}" --jq '{enforce_admins:.enforce_admins.enabled, required_status_checks:{strict:.required_status_checks.strict, contexts:.required_status_checks.contexts}, required_linear_history:.required_linear_history.enabled}'
}

case "${ACTION}" in
  status)
    require_gh
    show_status
    ;;

  enable)
    require_gh
    # 启用管理员强制：POST 子资源（无请求体；端点本身把 enforce_admins 置 true）。
    CMD=(gh api -X POST "${BASE}/enforce_admins")
    echo "==> 目标：启用 enforce_admins（管理员也受 main 分支保护约束）"
    echo "    端点：POST ${BASE}/enforce_admins"
    if [[ "${EXECUTE}" -ne 1 ]]; then
      echo "    [dry-run] 将执行：${CMD[*]}"
      echo "    确认无误后追加 --execute 真正执行（需要 repo admin/owner 权限）。"
      exit 0
    fi
    echo "    [execute] 发送写请求..."
    "${CMD[@]}" --jq '{enforce_admins:.enabled}'
    echo "    完成。可用 status 复核。"
    ;;

  disable)
    require_gh
    # 关闭管理员强制：DELETE 子资源。
    CMD=(gh api -X DELETE "${BASE}/enforce_admins")
    echo "==> 目标：关闭 enforce_admins（管理员可绕过分支保护；仅建议在明确的文档直推窗口使用）"
    echo "    端点：DELETE ${BASE}/enforce_admins"
    if [[ "${EXECUTE}" -ne 1 ]]; then
      echo "    [dry-run] 将执行：${CMD[*]}"
      echo "    确认无误后追加 --execute 真正执行（需要 repo admin/owner 权限）。"
      exit 0
    fi
    echo "    [execute] 发送写请求..."
    "${CMD[@]}" --jq '{enforce_admins:.enabled}' 2>/dev/null || true
    echo "    完成。可用 status 复核（DELETE 成功通常返回 204 无 body）。"
    ;;

  -h|--help|help)
    usage
    ;;

  *)
    echo "未知动作: ${ACTION}" >&2
    usage >&2
    exit 2
    ;;
esac
