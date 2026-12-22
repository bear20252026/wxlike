#!/usr/bin/env bash
#
# dev-local-server.sh —— 本机最小服务端一键启动（开发用，不是正式服务端）。
#
# 做的事只有四件：
#   1. 把配置收敛到"本机回环 + 本地 SQLite 文件 + 内存 MQ + 开发放行"；
#   2. 检查默认端口，被占用且用户没显式指定时自动换一个空闲回环端口；
#   3. 编译 wxlike-server（已最新时 cargo 秒回）；
#   4. 前台 exec 运行二进制，Ctrl-C / SIGTERM 走既有优雅退出路径。
#
# 不做的事（硬边界）：
#   * 不绑 0.0.0.0 / 任何非回环地址（脚本层直接拒绝）；
#   * 不部署、不打包、不写 systemd/launchd/容器编排；
#   * 不碰 PostgreSQL / Redis / NATS（MQ 固定 memory，存储固定 SQLite）；
#   * 不改任何业务逻辑——本脚本只设环境变量，启动路径全在 server/src/main.rs
#     与 server/src/stack/ 里，与正式部署同一条二进制。
#
# 用法：
#   scripts/dev-local-server.sh                 # 用默认回环配置启动
#   WXLIKE_HTTP=127.0.0.1:18099 scripts/dev-local-server.sh   # 覆盖 HTTP 端口
#   scripts/dev-local-server.sh --check         # 只打印解析后的配置，不绑定端口
#
# 停止：前台运行时 Ctrl-C；后台运行时 `kill -TERM <pid>`（优雅排空后退出）。
#
# 验证命令（启动后另开终端）：
#   curl -sS --noproxy '*' http://127.0.0.1:8099/health
#   curl -sS --noproxy '*' -H 'x-admin-token: dev-local-admin-token' \
#     http://127.0.0.1:8099/metrics
#   ss -lun | grep 9443
#
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$REPO_ROOT"

# cargo 不在默认 PATH 时补上（本机约定：~/.cargo/bin）。
if [ -d "$HOME/.cargo/bin" ]; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi

# ---- 1. 本地开发默认值（用户已设置的环境变量优先）-------------------------
HTTP_USER_SET=0; [ -n "${WXLIKE_HTTP+x}" ] && HTTP_USER_SET=1
QUIC_USER_SET=0; [ -n "${WXLIKE_QUIC+x}" ] && QUIC_USER_SET=1
ADMIN_HTTP_USER_SET=0; [ -n "${WXLIKE_ADMIN_HTTP+x}" ] && ADMIN_HTTP_USER_SET=1

: "${WXLIKE_HTTP:=127.0.0.1:8099}"
: "${WXLIKE_QUIC:=127.0.0.1:9443}"
# #683 嵌入式 admin 只监听回环内部端口，不进公网 router。
: "${WXLIKE_ADMIN_HTTP:=127.0.0.1:8090}"
: "${WXLIKE_MQ:=memory}"
: "${WXLIKE_HUB_ID:=dev-local-hub}"
# 开发放行唯一开关：缺三个密钥时用"本次启动随机密钥"放行，仅本机单进程。
# 正式部署绝不能带这个变量（见 server/src/main.rs check_secrets 注释）。
: "${WXLIKE_DEV_INSECURE:=1}"
# 本地 /metrics 运维面令牌（/metrics 没配 admin token 时一律 404）。
: "${WXLIKE_ADMIN_TOKEN:=dev-local-admin-token}"
# SQLite 落在仓库内明确的本地文件；.local-dev/ 已在 .gitignore 忽略。
: "${WXLIKE_DB:=$REPO_ROOT/.local-dev/wxlike.db}"
: "${WXLIKE_MEDIA_DIR:=$REPO_ROOT/.local-dev/media}"
: "${WXLIKE_LOG:=info}"
# 本机开发脚本显式 opt-in 非持久化 content 后端（PG action 割接完成前，仅开发/测试用）。
: "${WXLIKE_ALLOW_NONPERSISTENT_CONTENT:=1}"

export WXLIKE_HTTP WXLIKE_QUIC WXLIKE_ADMIN_HTTP WXLIKE_MQ WXLIKE_HUB_ID WXLIKE_DEV_INSECURE \
       WXLIKE_ADMIN_TOKEN WXLIKE_DB WXLIKE_MEDIA_DIR WXLIKE_LOG \
       WXLIKE_ALLOW_NONPERSISTENT_CONTENT

# ---- 2. 回环硬约束 + 端口占用处理 ------------------------------------------
# 本开发脚本只允许回环地址；二进制本身仍支持 0.0.0.0（正式部署走 deploy/）。
assert_loopback() {
  local name="$1" addr="$2" host
  host="${addr%:*}"
  case "$host" in
    127.0.0.1|::1|\[::1\]) ;;
    *)
      echo "[dev-local] 拒绝启动：$name=$addr 不是回环地址。" >&2
      echo "[dev-local] 本脚本只用于本机开发（127.0.0.1/::1）；正式绑定请用部署配置。" >&2
      exit 1
      ;;
  esac
}

port_of() { echo "${1##*:}"; }

port_is_busy_tcp() {
  # ss 不可用时跳过检查（不阻塞启动，由 bind 报错兜底）。
  command -v ss >/dev/null 2>&1 || return 1
  ss -ltn 2>/dev/null | awk '{print $4}' | grep -qE "[:.]$1\$"
}

port_is_busy_udp() {
  command -v ss >/dev/null 2>&1 || return 1
  ss -lun 2>/dev/null | awk '{print $4}' | grep -qE "[:.]$1\$"
}

pick_free_loopback_port() {
  # 用 python3 向内核要一个空闲回环端口（TCP/UDP 各试一次，竞态可忽略）。
  command -v python3 >/dev/null 2>&1 || return 1
  python3 - "$1" <<'PY'
import socket, sys
kind = sys.argv[1]
sock = socket.socket(
    socket.AF_INET, socket.SOCK_STREAM if kind == "tcp" else socket.SOCK_DGRAM
)
sock.bind(("127.0.0.1", 0))
print(sock.getsockname()[1])
sock.close()
PY
}

# ensure_port <变量名> <地址> <tcp|udp> <用户是否显式设置 0/1>
# 输出最终地址到 stdout；NOTICE 走 stderr，避免污染命令替换。
ensure_port() {
  local name="$1" addr="$2" proto="$3" user_set="$4"
  local port busy=0 new_port new_addr
  port="$(port_of "$addr")"
  case "$port" in
    ''|*[!0-9]*)
      echo "[dev-local] $name=$addr 端口非法（应为 host:port）" >&2; exit 1 ;;
  esac
  if [ "$proto" = "tcp" ]; then
    port_is_busy_tcp "$port" && busy=1
  else
    port_is_busy_udp "$port" && busy=1
  fi
  if [ "$busy" = "1" ]; then
    if [ "$user_set" = "1" ]; then
      echo "[dev-local] $name=$addr 已被占用；请释放该端口或用 WXLIKE_HTTP/WXLIKE_QUIC/WXLIKE_ADMIN_HTTP 换口。" >&2
      exit 1
    fi
    if ! new_port="$(pick_free_loopback_port "$proto")"; then
      echo "[dev-local] 默认端口 $port 被占用，且找不到 python3 自动换口；" >&2
      echo "[dev-local] 请手动指定，例如 WXLIKE_HTTP=127.0.0.1:18099 $0" >&2
      exit 1
    fi
    new_addr="127.0.0.1:$new_port"
    echo "[dev-local] NOTICE: $name 默认 $addr 被占用，自动改用 $new_addr（仅回环）" >&2
    echo "$new_addr"
  else
    echo "$addr"
  fi
}

assert_loopback WXLIKE_HTTP "$WXLIKE_HTTP"
assert_loopback WXLIKE_QUIC "$WXLIKE_QUIC"
assert_loopback WXLIKE_ADMIN_HTTP "$WXLIKE_ADMIN_HTTP"
WXLIKE_HTTP="$(ensure_port WXLIKE_HTTP "$WXLIKE_HTTP" tcp "$HTTP_USER_SET")"
WXLIKE_QUIC="$(ensure_port WXLIKE_QUIC "$WXLIKE_QUIC" udp "$QUIC_USER_SET")"
WXLIKE_ADMIN_HTTP="$(ensure_port WXLIKE_ADMIN_HTTP "$WXLIKE_ADMIN_HTTP" tcp "$ADMIN_HTTP_USER_SET")"
export WXLIKE_HTTP WXLIKE_QUIC WXLIKE_ADMIN_HTTP

# ---- 3. 本地数据目录（SQLite 文件 + 媒体目录）------------------------------
if [ "$WXLIKE_DB" != ":memory:" ]; then
  mkdir -p "$(dirname "$WXLIKE_DB")"
fi
mkdir -p "$WXLIKE_MEDIA_DIR"

# ---- 4. 编译并前台运行（exec 后本 shell 即服务进程，信号直达）---------------
echo "[dev-local] 仓库根 : $REPO_ROOT"
echo "[dev-local] HTTP    : $WXLIKE_HTTP  (GET /health；/metrics 需 x-admin-token)"
echo "[dev-local] QUIC    : $WXLIKE_QUIC  (UDP，ALPN wxlike/1)"
echo "[dev-local] SQLite  : $WXLIKE_DB"
echo "[dev-local] 媒体目录: $WXLIKE_MEDIA_DIR"
echo "[dev-local] MQ      : $WXLIKE_MQ（内存，不连 Redis/NATS）"
echo "[dev-local] 开发放行: WXLIKE_DEV_INSECURE=1（随机密钥，仅本机单进程）"
echo "[dev-local] 停止    : Ctrl-C 或 kill -TERM <pid>（优雅排空后退出）"
echo "[dev-local] 编译 wxlike-server ..."

cargo build -p wxlike-server

echo "[dev-local] 启动中 ..."
exec "$REPO_ROOT/target/debug/wxlike-server" "$@"
