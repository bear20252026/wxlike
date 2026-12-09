#!/usr/bin/env bash
# mac-sign-notarize.sh — WxLike macOS 签名 / 公证 / 装订 / Gatekeeper 校验钩子
#
# 用途：
#   在 macos-latest（或真机 macOS）上对 WxLike.app（及重建后的 .dmg）执行
#   Developer ID 签名、Apple 公证（notarytool）、票据装订（stapler）与
#   spctl 校验。脚本本身不产出证书，只消费 CI secret / 本机钥匙串。
#
# 前置条件（真机 macOS，Linux 上只能用 --dry-run 评审命令组装）：
#   1. Xcode Command Line Tools：codesign / xcrun(notarytool,stapler) / spctl。
#   2. APPLE_SIGNING_IDENTITY：Developer ID Application 证书的完整名称，
#      例如 "Developer ID Application: WxLike Ltd (ABCDE12345)"。
#      证书与私钥需已导入钥匙串（CI 上由 APPLE_CERTIFICATE_P12_BASE64 +
#      APPLE_CERTIFICATE_PASSWORD 解码导入；本机已安装时可省略这两个变量）。
#   3. 公证凭据二选一：
#      a) APPLE_ID + APPLE_APP_SPECIFIC_PASSWORD + APPLE_TEAM_ID（Apple ID 专用密码）；
#      b) APPLE_NOTARYTOOL_KEY + APPLE_NOTARYTOOL_KEY_ID + APPLE_NOTARYTOOL_ISSUER
#         （App Store Connect API Key，推荐 CI 使用）。
#
# 失败策略（fail-closed，禁止静默降级）：
#   - 没有 APPLE_SIGNING_IDENTITY 且未显式 --allow-adhoc：打印缺失变量并以退出码 3 退出，
#     绝不偷偷改成 ad-hoc 还返回 0。
#   - --allow-adhoc：显式允许 ad-hoc（codesign --sign -），打印 "AD-HOC，未公证"，
#     不执行 notarytool/stapler/spctl，退出码 0；产物仍属发布阻塞。
#
# 用法：
#   bash scripts/mac-sign-notarize.sh --app <path-to-WxLike.app> [--dmg <path-to.dmg>]
#                                     [--dry-run] [--allow-adhoc]
#
# 退出码：
#   0  签名/公证/校验全部成功；或 --allow-adhoc 显式 ad-hoc；或 --dry-run 仅打印。
#   2  参数错误（缺 --app / 路径不存在 / 未知参数）。
#   3  缺凭据且未允许 ad-hoc（fail-closed）。
#   4  签名 / 公证 / 装订 / 校验任一环节失败。
#
# 示例：
#   # CI（有 secret，真签 + 公证）：
#   bash scripts/mac-sign-notarize.sh --app build/WxLike.app --dmg build/WxLike.dmg
#   # 本地评审（Linux 可跑，只打印命令，不执行、不声称成功）：
#   bash scripts/mac-sign-notarize.sh --app /tmp/x.app --dmg /tmp/x.dmg --dry-run
#   # 显式 ad-hoc（仅内部测试，未公证，发布阻塞）：
#   bash scripts/mac-sign-notarize.sh --app build/WxLike.app --allow-adhoc

set -euo pipefail

APP_PATH=""
DMG_PATH=""
DRY_RUN=0
ALLOW_ADHOC=0

usage() {
  cat <<'EOF'
用法: mac-sign-notarize.sh --app <path-to-.app> [--dmg <path-to-.dmg>]
                           [--dry-run] [--allow-adhoc]

选项:
  --app <path>        待签名的 .app 包路径（必填）。
  --dmg <path>        待签名/公证的 .dmg 路径（可选；提供后执行完整公证流程）。
  --dry-run           只打印将要执行的完整命令，不实际签名/公证（Linux 可跑）。
  --allow-adhoc       显式允许无 Developer ID 时退化为 ad-hoc；打印“AD-HOC，未公证”。
  -h, --help          显示本帮助。

环境变量（真机/CI）:
  APPLE_SIGNING_IDENTITY          Developer ID Application 证书名称（必填，除非 --allow-adhoc）
  APPLE_CERTIFICATE_P12_BASE64    证书 P12 的 base64（CI 导入钥匙串用，可选）
  APPLE_CERTIFICATE_PASSWORD      P12 密码（可选）
  APPLE_ID                        Apple ID（公证凭据方案 a）
  APPLE_APP_SPECIFIC_PASSWORD     Apple ID 专用密码（方案 a）
  APPLE_TEAM_ID                   Apple Team ID（方案 a）
  APPLE_NOTARYTOOL_KEY            App Store Connect API Key 内容（方案 b，可选）
  APPLE_NOTARYTOOL_KEY_ID         API Key ID（方案 b）
  APPLE_NOTARYTOOL_ISSUER         API Key Issuer ID（方案 b）

退出码: 0 成功/显式 ad-hoc/dry-run；2 参数错误；3 缺凭据 fail-closed；4 签名或公证失败。
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --app)
      if [ $# -lt 2 ] || [ -z "${2:-}" ]; then
        echo "ERROR: --app 需要一个路径参数" >&2
        exit 2
      fi
      APP_PATH="$2"
      shift 2
      ;;
    --dmg)
      if [ $# -lt 2 ] || [ -z "${2:-}" ]; then
        echo "ERROR: --dmg 需要一个路径参数" >&2
        exit 2
      fi
      DMG_PATH="$2"
      shift 2
      ;;
    --dry-run)
      DRY_RUN=1
      shift
      ;;
    --allow-adhoc)
      ALLOW_ADHOC=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "ERROR: 未知参数: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [ -z "$APP_PATH" ]; then
  echo "ERROR: 必须提供 --app <path-to-.app>" >&2
  usage >&2
  exit 2
fi

# 统一初始化环境变量，避免 set -u 下 dry-run/缺凭据分支引用未绑定变量。
APPLE_SIGNING_IDENTITY="${APPLE_SIGNING_IDENTITY:-}"
APPLE_CERTIFICATE_P12_BASE64="${APPLE_CERTIFICATE_P12_BASE64:-}"
APPLE_CERTIFICATE_PASSWORD="${APPLE_CERTIFICATE_PASSWORD:-}"
APPLE_ID="${APPLE_ID:-}"
APPLE_APP_SPECIFIC_PASSWORD="${APPLE_APP_SPECIFIC_PASSWORD:-}"
APPLE_TEAM_ID="${APPLE_TEAM_ID:-}"
APPLE_NOTARYTOOL_KEY="${APPLE_NOTARYTOOL_KEY:-}"
APPLE_NOTARYTOOL_KEY_ID="${APPLE_NOTARYTOOL_KEY_ID:-}"
APPLE_NOTARYTOOL_ISSUER="${APPLE_NOTARYTOOL_ISSUER:-}"

# 收集需要在 dry-run 输出中打码的真实 secret 值（必须在占位符替换之前收集）。
SECRET_VALUES=()
for _v in "$APPLE_CERTIFICATE_PASSWORD" "$APPLE_APP_SPECIFIC_PASSWORD" \
          "$APPLE_NOTARYTOOL_KEY"; do
  if [ -n "$_v" ]; then
    SECRET_VALUES+=("$_v")
  fi
done

# dry-run 仅用于评审命令组装：空凭据用占位符展示，避免打印成 ''，也绝不执行。
if [ "$DRY_RUN" -eq 1 ]; then
  APPLE_SIGNING_IDENTITY="${APPLE_SIGNING_IDENTITY:-<APPLE_SIGNING_IDENTITY>}"
  APPLE_ID="${APPLE_ID:-<APPLE_ID>}"
  APPLE_APP_SPECIFIC_PASSWORD="${APPLE_APP_SPECIFIC_PASSWORD:-<APPLE_APP_SPECIFIC_PASSWORD>}"
  APPLE_TEAM_ID="${APPLE_TEAM_ID:-<APPLE_TEAM_ID>}"
  APPLE_NOTARYTOOL_KEY="${APPLE_NOTARYTOOL_KEY:-<APPLE_NOTARYTOOL_KEY>}"
  APPLE_NOTARYTOOL_KEY_ID="${APPLE_NOTARYTOOL_KEY_ID:-<APPLE_NOTARYTOOL_KEY_ID>}"
  APPLE_NOTARYTOOL_ISSUER="${APPLE_NOTARYTOOL_ISSUER:-<APPLE_NOTARYTOOL_ISSUER>}"
fi

is_secret_value() {
  local arg="$1"
  local s
  for s in "${SECRET_VALUES[@]:-}"; do
    if [ -n "$s" ] && [ "$arg" = "$s" ]; then
      return 0
    fi
  done
  return 1
}

# run_step：dry-run 时只打印命令（secret 打码）并返回 0；真实运行时执行并透传退出码。
run_step() {
  if [ "$DRY_RUN" -eq 1 ]; then
    printf '+ '
    local a
    for a in "$@"; do
      if is_secret_value "$a"; then
        printf '%s ' '***'
      elif [[ "$a" == *' '* || "$a" == *'<'* || "$a" == *'>'* ]]; then
        printf "'%s' " "$a"
      else
        printf '%s ' "$a"
      fi
    done
    echo
    return 0
  fi
  "$@"
}

# ---- 模式一：显式 ad-hoc（仅内部测试；未公证，发布阻塞） ----
run_adhoc() {
  echo "[mac-sign] 模式：--allow-adhoc 显式 ad-hoc（AD-HOC，未公证；发布阻塞）"
  run_step codesign --force --deep --sign - "$APP_PATH"
  if [ -n "$DMG_PATH" ]; then
    run_step codesign --force --sign - "$DMG_PATH"
  fi
  if [ "$DRY_RUN" -eq 1 ]; then
    echo "[mac-sign] DRY-RUN：以上为 ad-hoc 计划命令，未实际执行。"
    echo "SIGNING_RESULT=DRY-RUN-adhoc-plan-not-executed"
  else
    echo "[mac-sign] AD-HOC，未公证：产物不能通过 Gatekeeper 分发，仅限内部测试。"
    echo "SIGNING_RESULT=adhoc-not-notarized (release blocker)"
  fi
}

# ---- 模式二：Developer ID 真签 + 公证 + 装订 + 校验 ----
run_real() {
  echo "[mac-sign] 模式：Developer ID 签名 + 公证"

  # 1) 签名 .app（Hardened Runtime + 安全时间戳）。
  run_step codesign --force --deep --options runtime --timestamp \
    --sign "$APPLE_SIGNING_IDENTITY" "$APP_PATH"

  # 2) 签名后立即做严格校验（真机上 codesign --verify 失败即退出 4）。
  run_step codesign --verify --deep --strict --verbose=2 "$APP_PATH"

  if [ -z "$DMG_PATH" ]; then
    if [ "$DRY_RUN" -eq 1 ]; then
      echo "[mac-sign] DRY-RUN：未提供 --dmg，计划仅签名 .app；未实际执行。"
      echo "SIGNING_RESULT=DRY-RUN-sign-only-plan-not-executed"
    else
      echo "[mac-sign] WARN: 未提供 --dmg：仅完成 .app 签名，未公证、未装订。"
      echo "SIGNING_RESULT=signed-only-not-notarized (release blocker until notarized)"
    fi
    return 0
  fi

  # 3) 签名重建后的 .dmg（外层磁盘镜像签名）。
  run_step codesign --force --timestamp --sign "$APPLE_SIGNING_IDENTITY" "$DMG_PATH"

  # 4) 公证：优先 App Store Connect API Key，否则用 Apple ID + 专用密码。
  local -a NOTARY_ARGS
  if [ -n "${APPLE_NOTARYTOOL_KEY:-}" ] && [ -n "${APPLE_NOTARYTOOL_KEY_ID:-}" ] \
     && [ -n "${APPLE_NOTARYTOOL_ISSUER:-}" ]; then
    NOTARY_ARGS=(--key "$APPLE_NOTARYTOOL_KEY" --key-id "$APPLE_NOTARYTOOL_KEY_ID" \
                --issuer "$APPLE_NOTARYTOOL_ISSUER")
  else
    NOTARY_ARGS=(--apple-id "$APPLE_ID" --password "$APPLE_APP_SPECIFIC_PASSWORD" \
                --team-id "$APPLE_TEAM_ID")
  fi
  run_step xcrun notarytool submit "$DMG_PATH" "${NOTARY_ARGS[@]}" --wait

  # 5) 装订公证票据到 .dmg，并校验。
  run_step xcrun stapler staple "$DMG_PATH"
  run_step xcrun stapler validate "$DMG_PATH"

  # 6) Gatekeeper 评估（install 类型覆盖 .app 与 .dmg）。
  run_step spctl -a -vvv -t install "$APP_PATH"
  run_step spctl -a -vvv -t install "$DMG_PATH"

  if [ "$DRY_RUN" -eq 1 ]; then
    echo "[mac-sign] DRY-RUN：以上为真签 + 公证计划命令，未实际执行；不代表产物已签名或已公证。"
    echo "SIGNING_RESULT=DRY-RUN-real-sign-plan-not-executed"
  else
    echo "[mac-sign] 签名 + 公证 + 装订 + spctl 校验完成。"
    echo "SIGNING_RESULT=developer-id-signed-notarized-stapled"
  fi
}

# ---- dry-run：不检查文件存在、不检查凭据，只打印计划命令 ----
if [ "$DRY_RUN" -eq 1 ]; then
  echo "[mac-sign] DRY-RUN：只打印命令，不执行签名/公证；以下命令不代表产物已签名。"
  echo "[mac-sign] APP_PATH=$APP_PATH"
  echo "[mac-sign] DMG_PATH=${DMG_PATH:-<none>}"
  if [ "$ALLOW_ADHOC" -eq 1 ]; then
    run_adhoc
  else
    echo "[mac-sign] 真实运行时若缺少 APPLE_SIGNING_IDENTITY 将 fail-closed 退出 3（除非 --allow-adhoc）。"
    run_real
  fi
  echo "[mac-sign] DRY-RUN 结束：未对任何产物做修改，也未声称签名成功。"
  exit 0
fi

# ---- 真实运行：路径校验 ----
if [ ! -d "$APP_PATH" ]; then
  echo "ERROR: .app 不存在或不是目录: $APP_PATH" >&2
  exit 2
fi
if [ -n "$DMG_PATH" ] && [ ! -f "$DMG_PATH" ]; then
  echo "ERROR: .dmg 不存在或不是文件: $DMG_PATH" >&2
  exit 2
fi

# ---- 真实运行：凭据 fail-closed 闸门 ----
if [ "$ALLOW_ADHOC" -eq 1 ]; then
  if [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
    echo "[mac-sign] WARN: 已设置 APPLE_SIGNING_IDENTITY，但 --allow-adhoc 显式要求 ad-hoc；按显式开关执行。"
  fi
  run_adhoc
  exit 0
fi

if [ -z "${APPLE_SIGNING_IDENTITY:-}" ]; then
  cat >&2 <<'EOF'
ERROR: 缺少 APPLE_SIGNING_IDENTITY（Developer ID Application 证书名称）。
       无凭据时本脚本 fail-closed，不会静默降级为 ad-hoc。
       可选：
         1) 注入 APPLE_SIGNING_IDENTITY（及 APPLE_CERTIFICATE_P12_BASE64 /
            APPLE_CERTIFICATE_PASSWORD）后重试；
         2) 若仅做内部测试，显式加 --allow-adhoc（产物未公证，仍是发布阻塞）。
EOF
  exit 3
fi

# 提供 --dmg 走完整公证流程时，公证凭据也必须齐备（不静默跳过公证）。
if [ -n "$DMG_PATH" ]; then
  HAVE_KEY=0
  if [ -n "${APPLE_NOTARYTOOL_KEY:-}" ] && [ -n "${APPLE_NOTARYTOOL_KEY_ID:-}" ] \
     && [ -n "${APPLE_NOTARYTOOL_ISSUER:-}" ]; then
    HAVE_KEY=1
  fi
  HAVE_APPLE_ID=0
  if [ -n "${APPLE_ID:-}" ] && [ -n "${APPLE_APP_SPECIFIC_PASSWORD:-}" ] \
     && [ -n "${APPLE_TEAM_ID:-}" ]; then
    HAVE_APPLE_ID=1
  fi
  if [ "$HAVE_KEY" -eq 0 ] && [ "$HAVE_APPLE_ID" -eq 0 ]; then
    cat >&2 <<'EOF'
ERROR: 缺少公证凭据。提供 --dmg 时需要以下任一组：
       方案 a: APPLE_ID + APPLE_APP_SPECIFIC_PASSWORD + APPLE_TEAM_ID
       方案 b: APPLE_NOTARYTOOL_KEY + APPLE_NOTARYTOOL_KEY_ID + APPLE_NOTARYTOOL_ISSUER
       或去掉 --dmg 仅做 .app 签名（但产物仍未公证，属发布阻塞）。
EOF
    exit 3
  fi
fi

if ! run_real; then
  echo "ERROR: 签名/公证/装订/校验流程失败（见上方命令输出）。" >&2
  exit 4
fi
