# 本地最小服务端启动（开发用）

> **历史实施记录（非现行计划）**：现行架构与执行计划以 [architecture/current-state.md](../architecture/current-state.md) 与 [architecture/roadmap.md](../architecture/roadmap.md) 为准；本文保留作模块契约/证据参考。

> 目标：开发者在本机用**一条命令**起一个能用的最小服务端——SQLite 初始化、
> HTTP + QUIC 回环监听、健康检查——并真跑验证过。
>
> **这不是正式服务端。** 它只绑回环、用内存 MQ、用本地 SQLite 文件、
> 靠 `WXLIKE_DEV_INSECURE=1` 放行开发密钥；不部署、不打包、不碰 PG/运维。
> 正式部署仍走 `deploy/`、`docker-compose.yml` 与 `server/src/main.rs` 头部
> 记录的环境变量口径，本脚本不替代它们。

- 仓库：`wxlike-audit`，验证时 HEAD `985d08d`
- 验证环境：Linux x86_64（云主机），`cargo` 位于 `~/.cargo/bin`
- 新增入口：`scripts/dev-local-server.sh`（可执行）
- 配套改动：`.gitignore` 增加 `/.local-dev/`（本地运行目录不进仓库）
- **未改任何 Rust 业务逻辑**：脚本只设置环境变量，启动路径复用既有
  `server/src/main.rs` 的 `run()`/`resolve()`/`check_secrets()` 与
  `wxlike_server::start_stack`（HTTP axum + QUIC hub + `/health` `/endpoints` `/metrics`）。

---

## 1. 快速开始

```bash
cd /home/user/Doubao/chats/38455306599034882/wxlike-audit
export PATH="$HOME/.cargo/bin:$PATH"   # cargo 不在默认 PATH 时

# 前台启动（Ctrl-C 停止；首次会编译 wxlike-server，约数分钟）
bash scripts/dev-local-server.sh
```

启动成功后日志末尾应出现：

```text
[wxlike-server] QUIC hub on 127.0.0.1:9443
[wxlike-server] platform db = /home/user/Doubao/chats/38455306599034882/wxlike-audit/.local-dev/wxlike.db
[wxlike-server] HTTP  on 127.0.0.1:8099  (GET /health /endpoints /metrics, /api/*)
[wxlike-server] 前台运行中，等待 SIGTERM/SIGINT
```

另开终端验证：

```bash
curl -sS --noproxy '*' http://127.0.0.1:8099/health
curl -sS --noproxy '*' -H 'x-admin-token: dev-local-admin-token' \
  http://127.0.0.1:8099/metrics
ss -lun | grep 9443
```

> `--noproxy '*'` 用于绕过本机 HTTP 代理；没有代理时可省略。

后台运行（日志落 `.local-dev/dev-server.log`）：

```bash
mkdir -p .local-dev
nohup bash scripts/dev-local-server.sh > .local-dev/dev-server.log 2>&1 &
# 脚本 exec 后服务进程即二进制；用 pgrep 取 PID 最稳妥：
pgrep -af 'target/debug/wxlike-server'
```

只看解析后的配置、不绑定端口：

```bash
bash scripts/dev-local-server.sh --check
```

---

## 2. 脚本收敛的本地默认配置

所有默认值都可被同名环境变量覆盖（用户已设置的优先）：

| 环境变量 | 脚本默认值 | 作用 |
|---|---|---|
| `WXLIKE_HTTP` | `127.0.0.1:8099` | HTTP/axum 监听，**仅回环**；与 desktop 端默认连接地址一致（`ui/src-tauri/src/lib.rs` 里 `http://127.0.0.1:8099`） |
| `WXLIKE_QUIC` | `127.0.0.1:9443` | QUIC hub（UDP，ALPN `wxlike/1`），**仅回环** |
| `WXLIKE_DB` | `<仓库>/.local-dev/wxlike.db` | SQLite 文件路径（显式本地文件，非 `:memory:`） |
| `WXLIKE_MEDIA_DIR` | `<仓库>/.local-dev/media` | 媒体对象目录 |
| `WXLIKE_MQ` | `memory` | 内存 MQ，不连 Redis/NATS |
| `WXLIKE_HUB_ID` | `dev-local-hub` | 本地 hub 标识 |
| `WXLIKE_DEV_INSECURE` | `1` | 开发放行：缺 `WXLIKE_LIVE_INGEST_SECRET` / `WXLIKE_MEDIA_SECRET` / `WXLIKE_PAYMENT_WEBHOOK_SECRET` 时用**本次启动随机密钥**放行；**仅限本机单进程** |
| `WXLIKE_ADMIN_TOKEN` | `dev-local-admin-token` | 本地 `/metrics` 运维面令牌（未配 admin token 时 `/metrics` 一律 404） |
| `WXLIKE_LOG` | `info` | 日志级别 |

说明：

- 启动硬闸 `check_secrets()` **没有被拆掉**：`WXLIKE_DEV_INSECURE=1` 是既有设计里
  唯一的开发放行开关，正式部署绝不能带它。
- media 域在放行后由平台 `normalize_options` 把空密钥随机化为 64 hex，
  再经 `media_mount::assemble` 的长度闸（≥32 字节），因此单进程开发可正常装配；
  随机密钥重启即失效、多实例互不认。
- 存储后端默认就是 SQLite（`crates/platform/src/storage.rs` 中
  `WXLIKE_STORAGE` 缺省 `sqlite`）；脚本不设置 `WXLIKE_STORAGE`/`WXLIKE_PG_URL`，
  因此完全不碰 PostgreSQL。

### 2.1 回环硬约束

脚本在启动前校验 `WXLIKE_HTTP`/`WXLIKE_QUIC` 的 host 必须是 `127.0.0.1` 或 `::1`，
否则直接退出（exit 1），不会绑定非回环地址：

```text
[dev-local] 拒绝启动：WXLIKE_HTTP=0.0.0.0:8099 不是回环地址。
[dev-local] 本脚本只用于本机开发（127.0.0.1/::1）；正式绑定请用部署配置。
```

### 2.2 端口占用与自动换口

- 默认口 `8099/tcp`、`9443/udp` 空闲：直接使用。
- 默认口被占用**且用户没有显式设置**对应变量：脚本用 python3 向内核申请空闲
  回环端口并打印 `NOTICE`，随后用新地址启动（实测见 4.6）。
- 用户显式设置了 `WXLIKE_HTTP`/`WXLIKE_QUIC` 但端口被占：报错退出，
  不擅自改用户指定值：

```text
[dev-local] WXLIKE_HTTP=127.0.0.1:8099 已被占用；请释放该端口或用 WXLIKE_HTTP/WXLIKE_QUIC 换口。
```

---

## 3. 数据落盘位置

```text
<仓库>/.local-dev/
├── wxlike.db            # SQLite 主库（WAL 模式，运行期另有 wxlike.db-wal/-shm）
├── media/               # 媒体对象目录（WXLIKE_MEDIA_DIR）
└── quic/                # QUIC 证书（首次启动生成，随数据目录固定，重启不变）
```

`.local-dev/` 已加入 `.gitignore`，不会被提交。想完全重置本地环境：停服后删除
整个 `.local-dev/`，下次启动自动重建（注意：QUIC 证书重建后，已 pin 旧证书的
桌面端需要重新信任，开发环境可接受）。

---

## 4. 真跑验证记录（2026-12-05，HEAD 985d08d）

以下输出均为本次实跑真实抓取（运行期日志另存于 `.local-dev/dev-server.log`、
`.local-dev/verify-running.txt`、`.local-dev/verify-shutdown.txt`，均被 gitignore）。

### 4.1 启动与 `/health`

后台启动脚本，轮询到 `HTTP  on` 后：

```bash
curl -sS -i --noproxy '*' http://127.0.0.1:8099/health
```

真实响应体（HTTP 200）：

```http
HTTP/1.1 200 OK
content-type: application/json
content-length: 55
date: Sat, 05 Dec 2026 08:37:54 GMT

{"ok":true,"service":"wxlike-server","version":"0.1.0"}
```

### 4.2 `/metrics`（带本地 admin token）

```bash
curl -sS -i --noproxy '*' -H 'x-admin-token: dev-local-admin-token' \
  http://127.0.0.1:8099/metrics
```

真实响应（HTTP 200，Prometheus 文本格式）：

```http
HTTP/1.1 200 OK
content-type: text/plain; version=0.0.4
cache-control: no-store
content-length: 85
date: Sat, 05 Dec 2026 08:37:54 GMT

# TYPE wxlike_hub_info gauge
wxlike_hub_info{hub="dev-local-hub",version="0.1.0"} 1
```

不带 token 时 `/metrics` 按既有口径返回 404（不暴露运维面）：

```text
$ curl -sS -o /dev/null -w 'HTTP %{http_code}\n' --noproxy '*' http://127.0.0.1:8099/metrics
HTTP 404
```

> `/endpoints` 同样存在但要求登录 Bearer（匿名返回 401 `{"error":"login required"}`）；
> 本地验证选用免登录态的 `/metrics`（脚本已配 admin token）。

### 4.3 SQLite 文件确实建出来了

```bash
ls -l .local-dev/wxlike.db*
file .local-dev/wxlike.db
python3 - <<'PY'
import sqlite3
con = sqlite3.connect('.local-dev/wxlike.db')
rows = [r[0] for r in con.execute(
    "select name from sqlite_master where type='table' order by name")]
print("table count:", len(rows))
for t in rows:
    print(" -", t)
PY
```

真实输出（运行期 WAL 未 checkpoint，主库 4096 字节、WAL 约 1.9 MB 属正常）：

```text
-rw-r--r-- 1 user user    4096 Dec  5 16:37 .local-dev/wxlike.db
-rw-r--r-- 1 user user   32768 Dec  5 16:37 .local-dev/wxlike.db-shm
-rw-r--r-- 1 user user 1940552 Dec  5 16:37 .local-dev/wxlike.db-wal
.local-dev/wxlike.db: SQLite 3.x database, last written using SQLite version 3054001, writer version 2, read version 2, file counter 1, database pages 1, cookie 0, schema 0, unknown 0 encoding, version-valid-for 1
table count: 125
 - article_reactions
 - article_reads
 - article_versions
 - articles
 - audit_log
 - blocks
 - captcha
 - channel_role
 - channels
 - communities
 - community_members
 - contact_log
 - content_index
 - content_media_refs
 - conv_owner
 - conversation_clear
 - conversation_event
 - conversation_pref
 - conversation_projection
 - conversations
 - delivery_outbox
 - delivery_task
 - device_cursor
 - devices
 - ephemeral
 - favorites
 - friend_acs
 - friend_policy
 - friend_requests
 - friend_tag
 - friends
 - group_announcement
 - group_governance_audit
 - group_invites
 - group_join_requests
 - group_member_acs
 - group_members
 - group_meta
 - group_mutes
 - groups
 - idempotency
 - identity_challenge
 - identity_consent
 - identity_device
 - identity_export_link
 - identity_governance_audit
 - identity_governance_label
 - identity_job
 - identity_pref
 - identity_qr
 - identity_refresh
 - identity_reset_token
 - identity_retry
 - identity_session_meta
 - identity_session_token
 - identity_step_up
 - identity_throttle
 - identity_token_serial
 - identity_user_governance
 - ledger
 - live_sessions
 - live_viewers
 - mailbox
 - mailbox_change
 - media
 - media_backup
 - media_backup_entry
 - media_file
 - media_job
 - media_object
 - media_ref
 - media_share
 - media_upload
 - media_upload_chunk
 - member_log
 - member_snapshot
 - message_requests
 - message_submit
 - messages
 - moderation_queue
 - moment_comments
 - moment_drafts
 - moment_likes
 - moments
 - msg_user_state
 - note_versions
 - notes
 - notification_settings
 - notifications
 - offline_inbox
 - owner_seq
 - prekey_bundles
 - publisher_follows
 - publishers
 - push_device
 - qr_ticket_creator
 - read_cursor
 - reconcile_runs
 - recovery_codes
 - redpackets
 - relations_audit
 - reports
 - schema_migrations
 - secret_settings
 - secret_verifications
 - sessions
 - sqlite_sequence
 - status_background_drafts
 - status_reactions
 - statuses
 - sticker_packs
 - stickers
 - thread_messages
 - thread_subs
 - threads
 - user_settings
 - user_stickers
 - users
 - video_comments
 - video_follows
 - video_likes
 - video_posts
 - video_refs
 - wallet_idem
 - wallets
```

125 张表由既有迁移链幂等创建，含 `schema_migrations`、`users`、`sessions`、
`messages`、`mailbox`、`media_object`、`ledger` 等核心表。本机没有 `sqlite3` CLI，
用 python3 标准库 `sqlite3` 完成等价检查；有 CLI 时也可直接
`sqlite3 .local-dev/wxlike.db .tables`。

### 4.4 HTTP 与 QUIC 端口都在监听（且只在回环）

```bash
ss -ltnp | grep 8099
ss -lunp | grep 9443
```

真实输出（`-p` 需要同用户权限才能看到 pid；本机以同一用户运行，可见）：

```text
LISTEN 0      128        127.0.0.1:8099       0.0.0.0:*    users:(("wxlike-server",pid=10398,fd=30))
UNCONN 0      0          127.0.0.1:9443      0.0.0.0:*    users:(("wxlike-server",pid=10398,fd=24))
```

启动日志中的实际绑定地址一致：

```text
[wxlike-server] QUIC hub on 127.0.0.1:9443
[wxlike-server] HTTP  on 127.0.0.1:8099  (GET /health /endpoints /metrics, /api/*)
```

`ss` 输出的本地地址列均为 `127.0.0.1`，没有 `0.0.0.0`/`*` 对外监听。

### 4.5 SIGTERM 优雅退出

```bash
kill -TERM 10398     # 10398 为 pgrep -af 'target/debug/wxlike-server' 取到的 PID
```

进程约 2 秒退出，停机日志（真实抓取）：

```text
2026-12-05T08:38:16.884895Z  INFO wxlike_server: 收到 SIGTERM
[wxlike-server] graceful shutdown 开始（排空上限 10s）
2026-12-05T08:38:16.885526Z  INFO wxlike_server::stack: http 已排空并停止
[wxlike-server] graceful shutdown 完成
```

停机后：

```text
TCP 8099 已释放
UDP 9443 已释放
-rw-r--r-- 1 user user 1363968 Dec  5 16:38 .local-dev/wxlike.db
-rw-r--r-- 1 user user   32768 Dec  5 16:38 .local-dev/wxlike.db-shm
-rw-r--r-- 1 user user       0 Dec  5 16:38 .local-dev/wxlike.db-wal
无残留 wxlike-server 进程
```

WAL 在优雅停机时 checkpoint（主库由 4096 字节增长到 1,363,968 字节，`-wal` 归零），
HTTP 排空、hub 注销与 SQLite 落盘均走既有 `Stack::shutdown` 路径。

### 4.6 附加验证：默认口被占时自动换口并真启动

用占位进程占用 `127.0.0.1:8099/tcp` 与 `127.0.0.1:9443/udp` 后启动脚本，
脚本自动选了空闲回环口并成功起服：

```text
[dev-local] NOTICE: WXLIKE_HTTP 默认 127.0.0.1:8099 被占用，自动改用 127.0.0.1:42349（仅回环）
[dev-local] NOTICE: WXLIKE_QUIC 默认 127.0.0.1:9443 被占用，自动改用 127.0.0.1:52459（仅回环）
[dev-local] HTTP    : 127.0.0.1:42349  (GET /health；/metrics 需 x-admin-token)
[dev-local] QUIC    : 127.0.0.1:52459  (UDP，ALPN wxlike/1)
```

新端口上健康检查与 QUIC 监听均真实通过：

```http
HTTP/1.1 200 OK
content-type: application/json
content-length: 55

{"ok":true,"service":"wxlike-server","version":"0.1.0"}
```

```text
UNCONN 0      0          127.0.0.1:52459      0.0.0.0:*    users:(("wxlike-server",pid=11723,fd=24))
```

SIGTERM 同样优雅退出（`收到 SIGTERM` → `http 已排空并停止` → `graceful shutdown 完成`）。
占位进程与测试进程随后全部清理，端口释放。

---

## 5. 怎么停

- **前台运行**：`Ctrl-C`（SIGINT），走同一套优雅退出。
- **后台运行**：

  ```bash
  kill -TERM "$(pgrep -f 'target/debug/wxlike-server' | head -1)"
  ```

  脚本 `exec` 后服务进程就是 `target/debug/wxlike-server` 本身，信号直达；
  日志出现 `graceful shutdown 完成` 即已排空并落盘。不要用 `kill -9`，
  那会跳过 HTTP 排空与 WAL checkpoint。

---

## 6. 启动脚本全文

文件路径：`scripts/dev-local-server.sh`（可执行，`chmod +x`）。

```bash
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

: "${WXLIKE_HTTP:=127.0.0.1:8099}"
: "${WXLIKE_QUIC:=127.0.0.1:9443}"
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

export WXLIKE_HTTP WXLIKE_QUIC WXLIKE_MQ WXLIKE_HUB_ID WXLIKE_DEV_INSECURE \
       WXLIKE_ADMIN_TOKEN WXLIKE_DB WXLIKE_MEDIA_DIR WXLIKE_LOG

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
      echo "[dev-local] $name=$addr 已被占用；请释放该端口或用 WXLIKE_HTTP/WXLIKE_QUIC 换口。" >&2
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
WXLIKE_HTTP="$(ensure_port WXLIKE_HTTP "$WXLIKE_HTTP" tcp "$HTTP_USER_SET")"
WXLIKE_QUIC="$(ensure_port WXLIKE_QUIC "$WXLIKE_QUIC" udp "$QUIC_USER_SET")"
export WXLIKE_HTTP WXLIKE_QUIC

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
```

---

## 7. 边界说明（这不是正式服务端）

1. **只绑回环**：脚本层拒绝任何非 `127.0.0.1`/`::1` 绑定；本机之外不可达。
   二进制本身仍支持 `0.0.0.0`，那是正式部署路径，不由本脚本提供。
2. **开发密钥**：`WXLIKE_DEV_INSECURE=1` 让三个密钥闸退化为"本次启动随机密钥"，
   重启即失效、多实例互不认；**禁止**在公网/共享环境使用。
3. **存储与 MQ 最小化**：SQLite 文件库 + 内存 MQ；不连 PostgreSQL、Redis、NATS，
   不做迁移割接、备份、PITR 等运维动作。
4. **不部署、不打包**：不写 systemd/launchd/容器编排，不打安装包；
   正式部署见 `deploy/`、`docker-compose.yml`、`Dockerfile` 与
   `server/src/main.rs` 头部的环境变量文档。
5. **不改业务逻辑与质量阈值**：本次只新增脚本、文档与一条 `.gitignore` 规则；
   `server/src/**`、`crates/**` 零改动，未跑也未放宽任何质量门禁。
6. **不提交、不推送**：改动保留在工作树，未执行 `git commit` / `git push`。

## 8. 故障排查

- **`cargo: command not found`**：`export PATH="$HOME/.cargo/bin:$PATH"` 后重试。
- **端口被占**：默认口被占且未显式指定时脚本会自动换口并打印 `NOTICE`；
  若显式指定了端口则按报错释放端口或换 `WXLIKE_HTTP`/`WXLIKE_QUIC`。
- **curl 走代理失败**：加 `--noproxy '*'`。
- **没有 `sqlite3` CLI**：用 `python3 -c "import sqlite3; ..."` 或
  `python3 - <<'PY'` 查 `sqlite_master`（见 4.3）。
- **`/metrics` 返回 404**：未带 `x-admin-token: dev-local-admin-token`，
  或自行覆盖了 `WXLIKE_ADMIN_TOKEN`；`/endpoints` 需登录 Bearer。
- **想彻底重置**：停服后删除 `.local-dev/`（含 SQLite、媒体、QUIC 证书），
  下次启动自动重建。
- **启动失败在密钥闸**：确认带了 `WXLIKE_DEV_INSECURE=1`（脚本默认已带）；
  正式启动不要带它，而应显式配置 `WXLIKE_LIVE_INGEST_SECRET`、
  `WXLIKE_MEDIA_SECRET`（≥32 字节）、`WXLIKE_PAYMENT_WEBHOOK_SECRET`。

## 9. 本次改动清单

| 文件 | 类型 | 说明 |
|---|---|---|
| `scripts/dev-local-server.sh` | 新增 | 本机最小服务端启动入口（回环默认、SQLite 文件、自动换口、前台 exec） |
| `docs/plan/desktop-local-server.md` | 新增 | 本说明，含真实验证输出与脚本全文 |
| `.gitignore` | 修改 | 追加 `/.local-dev/`，忽略本地运行目录 |

未改动：`server/src/**`、`crates/**`、`deploy/**`、`docker-compose.yml` 等任何业务或部署文件。
