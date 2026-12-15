#!/usr/bin/env bash
# 阶段一真实测试链（只读验证，不提交）。顺序执行以避免默认 target 锁争抢。
# 环境：共享 4 核 VM 上有并行 agent；OPENSSL_NO_VENDOR=1 避开 vendored openssl C 编译
# （根分区 / 曾被并行 agent 的 /tmp/wxlike-target 占满，TMPDIR 重定向到大盘）。
set -u
cd /home/user/Doubao/chats/38455306599034882/wt/prefill || exit 99
export PATH="$HOME/.cargo/bin:$PATH"
export OPENSSL_NO_VENDOR=1
export TMPDIR=/home/user/.doubao/agent_mode/workspace/.sessions/38455306599034882/agents/s_000B738pAOj/tmp
mkdir -p "$TMPDIR"
L=artifacts/agent-reports/logs
rm -f "$L/CHAIN_DONE.marker"

echo "=== [1/5] cargo test -p wxlike-server --lib ==="
cargo test -p wxlike-server --lib > "$L/server-lib-test.log" 2>&1
echo "SERVER_LIB_EXIT=$?" >> "$L/server-lib-test.log"

echo "=== [2/5] cargo test -p wxlike-server --test discovery_mount ==="
cargo test -p wxlike-server --test discovery_mount > "$L/server-discovery-test.log" 2>&1
echo "DISCOVERY_EXIT=$?" >> "$L/server-discovery-test.log"

echo "=== [3/5] cargo test -p wxlike-identity ==="
cargo test -p wxlike-identity > "$L/identity-test.log" 2>&1
echo "IDENTITY_EXIT=$?" >> "$L/identity-test.log"

echo "=== [4/5] cargo test -p wxlike-platform --test friends ==="
cargo test -p wxlike-platform --test friends > "$L/platform-friends-test.log" 2>&1
echo "FRIENDS_EXIT=$?" >> "$L/platform-friends-test.log"

echo "=== [5/5] cargo test -p wxlike-platform --test account_surfaces ==="
cargo test -p wxlike-platform --test account_surfaces > "$L/platform-prefs-test.log" 2>&1
echo "PREFS_EXIT=$?" >> "$L/platform-prefs-test.log"

echo "ALL_DONE $(date '+%F %T')" > "$L/CHAIN_DONE.marker"
