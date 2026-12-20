#!/usr/bin/env bash
# ui/src-tauri 独立 workspace 的 Rust 守卫对齐脚本（rust 线，批次 1）。
#
# 背景：ui/src-tauri 被根 Cargo.toml `exclude = ["ui"]`，是**独立 Cargo workspace**
# （自有 Cargo.lock、自有 .cargo/config.toml）。根 workspace 的 clippy / cargo deny
# 不覆盖它；CI 现状对它只跑：
#   - audit 作业：`cargo metadata --locked`（working-directory: ui/src-tauri）
#   - audit 作业：`cargo audit`（working-directory: ui/src-tauri）
#   - desktop 作业：`cargo test --locked --manifest-path ui/src-tauri/Cargo.toml`
# 本脚本补齐与根 workspace 同类型的两道闸（clippy、cargo deny），并复跑 lock 闭合，
# 供本地验证与 gov 线把它接进 ci/jobs/desktop 或 audit 作业（ci/** 归 gov 域，
# 本脚本不自行改 CI）。
#
# 用法：
#   bash ui/src-tauri/scripts/verify-rust.sh            # metadata + clippy + deny
#   SKIP_CLIPPY=1 bash ...                               # 只跑 metadata + deny
#   SKIP_DENY=1 bash ...                                 # 只跑 metadata + clippy
#
# 系统依赖（Linux，与 ci/jobs/desktop/job.yml 一致，ubuntu-24.04）：
#   libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf libgtk-3-dev
# 缺这些库时 clippy/check 会在 webkit2gtk-sys 的 pkg-config 阶段失败——这是环境限制，
# 不是代码问题；CI desktop 作业（ubuntu-24.04 + apt）是权威验证。
#
# 注意：cargo deny 复用仓库根 deny.toml（唯一策略源）。ui 是独立 lock，
# `--config` 显式指定，避免 cargo-deny 在 ui/src-tauri 下找不到配置而回退默认。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
UI_MANIFEST_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
REPO_ROOT="$(cd "${UI_MANIFEST_DIR}/../.." && pwd)"
DENY_CONFIG="${REPO_ROOT}/deny.toml"

# 4 vCPU / 7GB 机器默认 -j2；CI 可通过 CARGO_BUILD_JOBS 覆盖。
JOBS="${CARGO_BUILD_JOBS:-2}"
export CARGO_BUILD_JOBS="${JOBS}"

echo "==> [1/3] cargo metadata --locked（ui/src-tauri lock 闭合）"
cargo metadata --locked --manifest-path "${UI_MANIFEST_DIR}/Cargo.toml" --format-version 1 >/dev/null
echo "    OK"

if [[ "${SKIP_CLIPPY:-0}" != "1" ]]; then
  echo "==> [2/3] cargo clippy --locked --all-targets -D warnings（ui/src-tauri）"
  cargo clippy --locked --manifest-path "${UI_MANIFEST_DIR}/Cargo.toml" \
    --jobs "${JOBS}" --all-targets -- -D warnings
  echo "    OK"
  # #681：生产目标 unwrap/expect 硬阻断，与 ci/jobs/desktop/job.yml 的
  # C11 步骤同源。刻意不带 --all-targets：#[cfg(test)] 模块与 tests 目标不编译，
  # 避免测试代码里合法的 .unwrap() 被 restriction lint 误伤；上方 all-targets
  # 常规 clippy 步骤保留，不削弱测试目标的 -D warnings。
  echo "==> [2/3] cargo clippy production unwrap/expect（ui/src-tauri）"
  cargo clippy --locked --manifest-path "${UI_MANIFEST_DIR}/Cargo.toml" \
    --jobs "${JOBS}" -- -D clippy::unwrap_used -D clippy::expect_used -D warnings
  echo "    OK"
else
  echo "==> [2/3] SKIP_CLIPPY=1，跳过 clippy"
fi

if [[ "${SKIP_DENY:-0}" != "1" ]]; then
  echo "==> [3/3] cargo deny check advisories bans sources（复用根 deny.toml）"
  if command -v cargo-deny >/dev/null 2>&1; then
    cargo deny --manifest-path "${UI_MANIFEST_DIR}/Cargo.toml" \
      --config "${DENY_CONFIG}" check advisories bans sources
    echo "    OK"
  else
    echo "    SKIP: 未安装 cargo-deny（CI audit 作业经 taiki-e/install-action 提供）"
  fi
else
  echo "==> [3/3] SKIP_DENY=1，跳过 cargo deny"
fi

echo "==> ui/src-tauri Rust 守卫对齐完成"
