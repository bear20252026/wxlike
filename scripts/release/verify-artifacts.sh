#!/usr/bin/env bash
# scripts/release/verify-artifacts.sh
#
# WxLike 发布产物本地校验器（只读，不改产物；失败 exit 1）。
#
# 用法:
#   bash scripts/release/verify-artifacts.sh <deliverable-dir> [--platform windows|macos]
#                                            [--version x.y.z]
#
# 校验项:
#   1. 根 SHA256SUMS 全部匹配（sha256sum -c，cwd=产物目录）。
#   2. 文件名/清单路径中的版本号与权威版本一致（根 VERSION，可用 --version 覆盖）。
#   3. 根 README.md 存在、非空且包含目标版本号。
#   4. 平台签名声明（必须如实，不得把未签名/未公证说成公开发布）:
#        macos   : 清单内 SIGNING.txt 必须明确 ad-hoc 且明确“未公证 / NOT notarized”。
#        windows : README（或清单内 *.txt）必须明确“未签名 / unsigned”。
#
# 说明: 只校验【根 SHA256SUMS 列出的活动产物】；目录内 DEPRECATED-* 归档子目录
#       不在根清单中，不会被当作当前发布物校验。
#
# 退出码: 0=全部通过; 1=存在 FAIL; 2=用法/目录错误。
set -u

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"

DIR=""
PLATFORM=""
VERSION_OVERRIDE=""

while [ $# -gt 0 ]; do
  case "$1" in
    --platform=*) PLATFORM="${1#--platform=}"; shift ;;
    --platform)   shift; PLATFORM="${1:-}"; shift ;;
    --version=*)  VERSION_OVERRIDE="${1#--version=}"; shift ;;
    --version)    shift; VERSION_OVERRIDE="${1:-}"; shift ;;
    -h|--help)
      sed -n '2,26p' "$0"; exit 0 ;;
    *)
      if [ -z "$DIR" ]; then DIR="$1"; shift; else echo "[FATAL] 多余参数: $1" >&2; exit 2; fi
      ;;
  esac
done

if [ -z "$DIR" ]; then
  echo "用法: verify-artifacts.sh <deliverable-dir> [--platform windows|macos] [--version x.y.z]" >&2
  exit 2
fi
if [ ! -d "$DIR" ]; then
  echo "[FATAL] 产物目录不存在: $DIR" >&2
  exit 2
fi
DIR="$(cd "$DIR" && pwd)"
BASE="$(basename "$DIR")"

# 权威版本：--version > 根 VERSION > 目录名解析。
EXPECTED_VERSION="$VERSION_OVERRIDE"
if [ -z "$EXPECTED_VERSION" ] && [ -f "$ROOT/VERSION" ]; then
  EXPECTED_VERSION="$(grep -Eo '^[0-9]+\.[0-9]+\.[0-9]+' "$ROOT/VERSION" | head -n1)"
fi

# 从目录名 deliverable-<ver>-<platform> 自动识别。
if [ -z "$PLATFORM" ]; then
  if [[ "$BASE" =~ ^deliverable-([0-9]+\.[0-9]+\.[0-9]+)-(windows|macos)$ ]]; then
    EXPECTED_VERSION="${EXPECTED_VERSION:-${BASH_REMATCH[1]}}"
    PLATFORM="${BASH_REMATCH[2]}"
  fi
fi
# 目录名里的版本也作为兜底/交叉核对。
DIR_NAME_VERSION=""
if [[ "$BASE" =~ ([0-9]+\.[0-9]+\.[0-9]+) ]]; then DIR_NAME_VERSION="${BASH_REMATCH[1]}"; fi

if [ -z "$PLATFORM" ]; then
  echo "[FATAL] 无法从目录名识别平台，请用 --platform windows|macos 指定。目录名: $BASE" >&2
  exit 2
fi
case "$PLATFORM" in
  windows|macos) ;;
  *) echo "[FATAL] --platform 仅支持 windows|macos，收到: $PLATFORM" >&2; exit 2 ;;
esac
if [ -z "$EXPECTED_VERSION" ]; then
  echo "[FATAL] 无法确定期望版本：根 VERSION 缺失且未给 --version。" >&2
  exit 2
fi

PASS=0; FAIL=0
ok()   { echo "[PASS] $1"; PASS=$((PASS+1)); }
bad()  { echo "[FAIL] $1"; FAIL=$((FAIL+1)); }
section() { echo; echo "===== $1 ====="; }

echo "== WxLike 产物校验 =="
echo "目录      : $DIR"
echo "平台      : $PLATFORM"
echo "期望版本  : $EXPECTED_VERSION"
echo "目录名版本: ${DIR_NAME_VERSION:-<无>}"

# ---------- 1. SHA256SUMS ----------
section "1. SHA256SUMS 完整性"
MANIFEST="$DIR/SHA256SUMS"
if [ ! -f "$MANIFEST" ]; then
  bad "缺少根 SHA256SUMS: $MANIFEST"
else
  echo "--- sha256sum -c SHA256SUMS（cwd=$DIR）---"
  ( cd "$DIR" && sha256sum -c SHA256SUMS )
  rc=$?
  if [ "$rc" -eq 0 ]; then
    ok "SHA256SUMS 全部匹配"
  else
    bad "sha256sum -c 退出码 $rc（存在不匹配/缺失文件）"
  fi
fi

# 解析清单内相对路径（去掉 hash 与分隔符，兼容 '*' 二进制标记）。
LISTED_PATHS=()
if [ -f "$MANIFEST" ]; then
  while IFS= read -r line; do
    [ -z "$line" ] && continue
    p="$(printf '%s' "$line" | sed -E 's/^[0-9a-fA-F]+[[:space:]]+\*?//')"
    [ -n "$p" ] && LISTED_PATHS+=("$p")
  done < "$MANIFEST"
fi

# ---------- 2. 版本号一致性 ----------
section "2. 文件名/清单版本号一致性（期望 $EXPECTED_VERSION）"
if [ -n "$DIR_NAME_VERSION" ]; then
  if [ "$DIR_NAME_VERSION" = "$EXPECTED_VERSION" ]; then
    ok "顶层目录名版本 $DIR_NAME_VERSION 与期望一致"
  else
    bad "顶层目录名版本 $DIR_NAME_VERSION != 期望 $EXPECTED_VERSION"
  fi
else
  bad "顶层目录名未含语义化版本号: $BASE"
fi

VERSION_DRIFT=0
for p in "${LISTED_PATHS[@]}"; do
  # 抽取路径中所有 x.y.z 版本片段；任一与期望不同即漂移。
  while IFS= read -r v; do
    if [ -n "$v" ] && [ "$v" != "$EXPECTED_VERSION" ]; then
      bad "清单路径版本漂移: $p 含 $v（期望 $EXPECTED_VERSION）"
      VERSION_DRIFT=1
    fi
  done < <(printf '%s' "$p" | grep -Eo '[0-9]+\.[0-9]+\.[0-9]+' || true)
done
[ "$VERSION_DRIFT" -eq 0 ] && ok "清单内全部文件路径版本均为 $EXPECTED_VERSION"

# ---------- 3. README ----------
section "3. README"
README="$DIR/README.md"
if [ ! -f "$README" ]; then
  bad "缺少 README.md: $README"
elif [ ! -s "$README" ]; then
  bad "README.md 为空"
else
  ok "README.md 存在且非空（$(wc -c < "$README") bytes）"
  if grep -qF "$EXPECTED_VERSION" "$README"; then
    ok "README.md 包含目标版本 $EXPECTED_VERSION"
  else
    bad "README.md 未包含目标版本 $EXPECTED_VERSION"
  fi
fi

# ---------- 4. 平台签名声明 ----------
section "4. 平台签名/分发性质声明（$PLATFORM）"
if [ "$PLATFORM" = "macos" ]; then
  SIGNING_FILES=()
  for p in "${LISTED_PATHS[@]}"; do
    case "$(basename "$p")" in
      SIGNING.txt) SIGNING_FILES+=("$p") ;;
    esac
  done
  if [ "${#SIGNING_FILES[@]}" -eq 0 ]; then
    bad "根 SHA256SUMS 未列出任何 SIGNING.txt（macOS 包必须提供签名证据）"
  else
    for sf in "${SIGNING_FILES[@]}"; do
      abs="$DIR/$sf"
      if [ ! -f "$abs" ]; then
        bad "SIGNING.txt 缺失: $sf"
        continue
      fi
      echo "--- $sf ---"
      head -n 6 "$abs"
      if grep -qiE 'Signature=adhoc|ad-hoc|adhoc' "$abs"; then
        ok "$sf 明确记录 ad-hoc 签名"
      else
        bad "$sf 未明确记录 ad-hoc（不得把未签名/其他签名说成 adhoc）"
      fi
      if grep -qiE 'NOT[[:space:]]+notarized|not[[:space:]]+notarized|未公证|notarization' "$abs"; then
        # 必须是“未公证”的否定表述，而不是声称已公证。
        if grep -qiE 'NOT[[:space:]]+notarized|not[[:space:]]+notarized|未公证' "$abs"; then
          ok "$sf 明确声明未公证（NOT notarized）"
        else
          bad "$sf 提到 notarization 但缺少明确“未公证/NOT notarized”表述"
        fi
      else
        bad "$sf 缺少“未公证 / NOT notarized”明确声明"
      fi
      if grep -qiE 'Developer ID' "$abs" && ! grep -qiE 'NOT signed with a Developer ID|not signed with a Developer ID|未使用 Developer ID' "$abs"; then
        bad "$sf 出现 Developer ID 但无“未使用 Developer ID”否定说明，存在误导风险"
      fi
    done
  fi
elif [ "$PLATFORM" = "windows" ]; then
  # Windows 无签名证据文件时，要求 README（或清单内文本）明确写 unsigned/未签名。
  UNSIGNED_HIT=0
  if [ -f "$README" ] && grep -qiE '未签名|未做代码签名|unsigned|no code signing|not signed' "$README"; then
    UNSIGNED_HIT=1
    ok "README.md 明确声明 Windows 包未签名（unsigned）"
  fi
  for p in "${LISTED_PATHS[@]}"; do
    case "$p" in
      *.txt)
        if [ -f "$DIR/$p" ] && grep -qiE '未签名|unsigned|no code signing|not signed' "$DIR/$p"; then
          UNSIGNED_HIT=1
          ok "$p 明确声明未签名"
        fi
        ;;
    esac
  done
  if [ "$UNSIGNED_HIT" -eq 0 ]; then
    bad "Windows 包缺少明确的“未签名/unsigned”声明（README 或清单内 *.txt）"
  fi
fi

# ---------- 汇总 ----------
echo
echo "== 校验汇总 =="
echo "PASS=$PASS FAIL=$FAIL"
if [ "$FAIL" -eq 0 ]; then
  echo "RESULT: PASS — 产物完整性、版本、README 与签名声明均符合内部测试包口径。"
  echo "注意: PASS 仅代表本目录证据自洽；ad-hoc/未签名/未公证包仍不是公开发布物。"
  exit 0
fi
echo "RESULT: FAIL — 请修复上述项后重跑。" >&2
exit 1
