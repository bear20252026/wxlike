#!/usr/bin/env bash
#
# 生成 mobile 侧 Dart FFI 绑定（crates/ffi -> apps/mobile/lib/src/rust）。
#
# 诚实口径（硬性）：
# * 本脚本只在本机具备 Rust toolchain 且能拉取/编译 uniffi-bindgen-dart 0.2.0 时
#   真正运行生成；任何前置缺失都打印原因与安装指引并以非 0 退出，**不伪造生成物**。
# * 生成目录 apps/mobile/lib/src/rust/ 已 gitignore（见 apps/mobile/.gitignore），
#   不提交、不手改；生成器退役/版本不兼容时以本脚本与 docs/ffi-binding-contract.md 为准。
# * 本脚本不产出 APK/IPA，也不声称 flutter analyze/build 通过——那需要 Flutter SDK
#   与 Android SDK/NDK/签名，属另一组前置（见 README 第 0 节与 build_android.sh）。
#
# 用法：
#   apps/mobile/tool/gen-bindings.sh                 # 构建 host cdylib 并生成
#   FFI_CDYLIB=/path/to/libwxlike_ffi.so apps/mobile/tool/gen-bindings.sh  # 跳过构建
#
# 生成器参数以 crates/ffi/src/bin/uniffi-bindgen-dart.rs 文档为准：
#   generate <cdylib> --out-dir <dir>
# （第三方 Dart 后端固定输出 Dart，故不传 --language；若固定版本的 --help 有差异，
#   只允许在本脚本内对齐，不得在 Dart 侧手写假绑定冒充生成结果。）
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
MOBILE_DIR="$(cd "${SCRIPT_DIR}/.." && pwd)"
REPO_ROOT="$(cd "${MOBILE_DIR}/../.." && pwd)"

FFI_CRATE_DIR="${REPO_ROOT}/crates/ffi"
FFI_MANIFEST="${FFI_CRATE_DIR}/Cargo.toml"
FFI_BINDGEN_BIN="${FFI_CRATE_DIR}/src/bin/uniffi-bindgen-dart.rs"
OUT_DIR="${MOBILE_DIR}/lib/src/rust"
TARGET_DIR="${CARGO_TARGET_DIR:-${REPO_ROOT}/target}"
BINDGEN_VERSION_PIN="0.2.0"

log() { printf '[gen-bindings] %s\n' "$*"; }
die() { printf '[gen-bindings][ERROR] %s\n' "$*" >&2; exit "${2:-1}"; }

# 1) Rust toolchain：cargo 缺失直接给 rustup 安装指引（exit 2）。
if ! command -v cargo >/dev/null 2>&1; then
  cat >&2 <<'EOF'
[gen-bindings][ERROR] 未找到 cargo（Rust toolchain）。
  安装：curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
  安装后重开 shell 或执行：source "$HOME/.cargo/env"
  生成绑定还需要 crates/ffi 能在本机编译（host target 即可，不需要 Android NDK）。
EOF
  exit 2
fi
log "cargo: $(cargo --version)"

# 2) 仓库布局与生成器源码/可选依赖必须存在（exit 3）。
[[ -f "${FFI_MANIFEST}" ]] || die "找不到 ${FFI_MANIFEST}；请在 wxlike-audit 仓库内运行本脚本。" 3
[[ -f "${FFI_BINDGEN_BIN}" ]] || die "找不到 Dart 生成器入口 ${FFI_BINDGEN_BIN}（crates/ffi 布局已变？）。" 3
if ! grep -q "uniffi-bindgen-dart = { version = \"${BINDGEN_VERSION_PIN}\"" "${FFI_MANIFEST}"; then
  die "crates/ffi/Cargo.toml 未固定 uniffi-bindgen-dart ${BINDGEN_VERSION_PIN}（可选依赖 dart feature）。" 3
fi
if ! grep -q '^dart = \["dep:uniffi-bindgen-dart"\]' "${FFI_MANIFEST}"; then
  die "crates/ffi/Cargo.toml 缺少 feature：dart = [\"dep:uniffi-bindgen-dart\"]。" 3
fi

# 3) 输出目录（生成物 gitignored）。
mkdir -p "${OUT_DIR}"
log "输出目录：${OUT_DIR}"

# 4) 定位 host cdylib；允许 FFI_CDYLIB 覆盖以跳过构建。
host_cdylib_name() {
  case "$(uname -s)" in
    Linux*)  printf 'libwxlike_ffi.so' ;;
    Darwin*) printf 'libwxlike_ffi.dylib' ;;
    MINGW*|MSYS*|CYGWIN*) printf 'wxlike_ffi.dll' ;;
    *) die "不支持的 host 平台：$(uname -s)（可设 FFI_CDYLIB 指向已构建的 cdylib）。" 3 ;;
  esac
}

if [[ -n "${FFI_CDYLIB:-}" ]]; then
  CDYLIB="${FFI_CDYLIB}"
  [[ -f "${CDYLIB}" ]] || die "FFI_CDYLIB 指定的文件不存在：${CDYLIB}" 3
  log "使用外部 cdylib：${CDYLIB}"
else
  CDYLIB="${TARGET_DIR}/debug/$(host_cdylib_name)"
  if [[ ! -f "${CDYLIB}" ]]; then
    log "未发现 host cdylib（${CDYLIB}），先 cargo build -p wxlike-ffi …"
    if ! (cd "${REPO_ROOT}" && cargo build -p wxlike-ffi); then
      die "cargo build -p wxlike-ffi 失败；请先修复 host 编译错误（不需要 Android target）。" 4
    fi
  fi
  [[ -f "${CDYLIB}" ]] || die "构建后仍找不到 cdylib：${CDYLIB}" 4
fi

# 5) 真跑 Dart 生成器（cargo run 会按需编译 bindgen 二进制与可选依赖）。
#    缺网络拉取 uniffi-bindgen-dart、feature 未开、生成器参数不符等都会非 0 退出。
log "运行：cargo run -p wxlike-ffi --features bindgen,dart --bin uniffi-bindgen-dart -- generate ${CDYLIB} --out-dir ${OUT_DIR}"
if ! (cd "${REPO_ROOT}" && \
      cargo run -p wxlike-ffi --features bindgen,dart --bin uniffi-bindgen-dart -- \
        generate "${CDYLIB}" --out-dir "${OUT_DIR}"); then
  cat >&2 <<'EOF'
[gen-bindings][ERROR] uniffi-bindgen-dart 生成失败。常见原因：
  1. 无法下载可选依赖 uniffi-bindgen-dart 0.2.0（检查网络/cargo 镜像）；
  2. 固定版本的 CLI 参数与脚本不一致——先运行
       cargo run -p wxlike-ffi --features bindgen,dart --bin uniffi-bindgen-dart -- --help
     按实际 help 对齐本脚本的 generate 参数（不要在 Dart 侧手写假绑定）；
  3. cdylib 内缺少 uniffi 元数据（确认 crates/ffi 启用了 scaffolding-ffi-buffer-fns）。
EOF
  exit 4
fi

# 6) 生成结果必须真有 .dart 文件，否则视为失败（不把空目录当成功）。
if ! compgen -G "${OUT_DIR}/*.dart" >/dev/null 2>&1; then
  die "生成器退出码为 0，但 ${OUT_DIR} 下没有 .dart 文件；请检查生成器输出路径/参数。" 5
fi

log "完成。生成物位于 ${OUT_DIR}（已 gitignore，勿手改）。"
log "下一步：在装有 Flutter SDK 的环境运行 flutter pub get && flutter analyze；"
log "       无 SDK 时本仓库只做 Dart 源码静态一致性检查，不声称 analyze 通过。"
