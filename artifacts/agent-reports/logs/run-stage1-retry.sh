#!/usr/bin/env bash
# 阶段一重试守护：共享 worktree 中并行 agent 的 crates/platform 临时编译破损
# （未跟踪新文件 domain/conversations.rs 引用了不匹配的 MailError::BadOwner）会
# 连带阻塞 wxlike-server / wxlike-platform 测试。本脚本在 platform 恢复可编译后
# 自动补跑 server lib + discovery 集成 + platform friends/preferences 证据。
# 只读验证，不修改任何源码，不提交。
set -u
cd /home/user/Doubao/chats/38455306599034882/wt/prefill || exit 99
export PATH="$HOME/.cargo/bin:$PATH"
export OPENSSL_NO_VENDOR=1
export TMPDIR=/home/user/.doubao/agent_mode/workspace/.sessions/38455306599034882/agents/s_000B738pAOj/tmp
mkdir -p "$TMPDIR"
L=artifacts/agent-reports/logs
rm -f "$L/WATCH_DONE.marker"
for attempt in $(seq 1 30); do
  echo "=== attempt $attempt $(date '+%F %T') ===" >> "$L/retry-watch.log"
  cargo test -p wxlike-server --lib > "$L/server-lib-test.log" 2>&1
  ec=$?
  echo "SERVER_LIB_EXIT=$ec" >> "$L/server-lib-test.log"
  if [ "$ec" -eq 0 ]; then
    cargo test -p wxlike-server --test discovery_mount > "$L/server-discovery-test.log" 2>&1
    echo "DISCOVERY_EXIT=$?" >> "$L/server-discovery-test.log"
    cargo test -p wxlike-platform --test friends > "$L/platform-friends-test.log" 2>&1
    echo "FRIENDS_EXIT=$?" >> "$L/platform-friends-test.log"
    cargo test -p wxlike-platform --test account_surfaces > "$L/platform-prefs-test.log" 2>&1
    echo "PREFS_EXIT=$?" >> "$L/platform-prefs-test.log"
    echo "WATCH_ALL_DONE $(date '+%F %T')" > "$L/WATCH_DONE.marker"
    exit 0
  fi
  sleep 45
done
echo "WATCH_GIVEUP $(date '+%F %T')" > "$L/WATCH_DONE.marker"
